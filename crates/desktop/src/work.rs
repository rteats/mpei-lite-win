use crate::bars_work::{BarsEvent, BarsWork};
use crate::schedule_work::{ScheduleEvent, ScheduleWork};
use mpei_core::{Settings, SettingsStatus, Stage, Storage, millis};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;

pub const VERSION: &str = env!("MPEI_VERSION");
pub const COMMIT: &str = env!("MPEI_COMMIT");

pub enum Command {
    LoadSettings,
    Record(Stage, u64),
    SimulateRefresh,
    ExportDiagnostics,
    SaveAndExit(Settings),
}

pub enum Event {
    Bars(BarsEvent),
    Schedule(ScheduleEvent),
    Loaded(Settings, SettingsStatus),
    ProbeFinished(bool),
    Exported(Option<PathBuf>),
    Saved(bool),
    Recorded,
}

impl Command {
    fn failure(&self) -> Event {
        match self {
            Self::LoadSettings => Event::Loaded(Settings::default(), SettingsStatus::Unavailable),
            Self::Record(..) => Event::Recorded,
            Self::SimulateRefresh => Event::ProbeFinished(false),
            Self::ExportDiagnostics => Event::Exported(None),
            Self::SaveAndExit(_) => Event::Saved(false),
        }
    }
}

pub struct Worker {
    runtime: RefCell<Option<Runtime>>,
    storage: Arc<Storage>,
    schedule_root: PathBuf,
    diagnostics: Arc<Mutex<()>>,
    send: mpsc::Sender<Event>,
    pub events: mpsc::Receiver<Event>,
}

impl Worker {
    pub fn new(path: PathBuf) -> std::io::Result<Self> {
        let (send, events) = mpsc::channel();
        Ok(Self {
            runtime: RefCell::new(Some(
                tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(1)
                    .enable_io()
                    .enable_time()
                    .build()?,
            )),
            schedule_root: path.join("schedule"),
            storage: Arc::new(Storage::new(path)),
            diagnostics: Arc::new(Mutex::new(())),
            send,
            events,
        })
    }

    pub fn schedule(&self, notify: impl Fn() + Send + Sync + 'static) -> Option<ScheduleWork> {
        let handle = self.runtime.borrow().as_ref()?.handle().clone();
        let send = self.send.clone();
        Some(ScheduleWork::new(
            handle,
            self.schedule_root.clone(),
            move |event| {
                if send.send(Event::Schedule(event)).is_ok() {
                    notify();
                }
            },
        ))
    }

    pub fn bars(&self, notify: impl Fn() + Send + Sync + 'static) -> Option<BarsWork> {
        let handle = self.runtime.borrow().as_ref()?.handle().clone();
        let send = self.send.clone();
        Some(BarsWork::new(
            &handle,
            self.schedule_root.with_file_name("bars"),
            move |event| {
                if send.send(Event::Bars(event)).is_ok() {
                    notify();
                }
            },
        ))
    }

    pub fn check_bars_close(&self, notify: impl FnOnce() + Send + 'static) {
        let vault = crate::bars_private::Vault(self.schedule_root.with_file_name("bars"));
        self.dispatch(
            Event::Bars(BarsEvent::Flushed {
                cleanup_required: true,
            }),
            Duration::ZERO,
            move || {
                Event::Bars(BarsEvent::Flushed {
                    cleanup_required: vault.cleanup_pending(),
                })
            },
            notify,
        );
    }

    pub fn submit(&self, command: Command, notify: impl FnOnce() + Send + 'static) {
        let storage = self.storage.clone();
        let diagnostics = self.diagnostics.clone();
        let simulate = matches!(command, Command::SimulateRefresh);
        let delay = if simulate {
            Duration::from_millis(1500)
        } else {
            Duration::ZERO
        };
        let started = Instant::now();
        self.dispatch(
            command.failure(),
            delay,
            move || {
                if simulate {
                    // This deliberately blocks a worker to exercise the disk-work boundary.
                    std::thread::sleep(Duration::from_millis(750));
                }
                // A blocked settings read must not hold up the diagnostics actions.
                let _guard = match command {
                    Command::LoadSettings | Command::SaveAndExit(_) => None,
                    _ => Some(
                        diagnostics
                            .lock()
                            .unwrap_or_else(|error| error.into_inner()),
                    ),
                };
                match command {
                    Command::LoadSettings => {
                        let (settings, status) = storage.load_settings();
                        Event::Loaded(settings, status)
                    }
                    Command::SaveAndExit(settings) => {
                        Event::Saved(storage.save_settings(&settings).is_ok())
                    }
                    Command::Record(stage, elapsed) => {
                        let _ = storage.record(stage, elapsed);
                        Event::Recorded
                    }
                    Command::SimulateRefresh => Event::ProbeFinished(
                        storage
                            .record(Stage::ProbeFinished, millis(started.elapsed()))
                            .is_ok(),
                    ),
                    Command::ExportDiagnostics => {
                        Event::Exported(storage.export_diagnostics(VERSION, COMMIT).ok())
                    }
                }
            },
            notify,
        );
    }

    fn dispatch(
        &self,
        failure: Event,
        delay: Duration,
        job: impl FnOnce() -> Event + Send + 'static,
        notify: impl FnOnce() + Send + 'static,
    ) {
        let send = self.send.clone();
        let complete = move |event| {
            if send.send(event).is_ok() {
                notify();
            }
        };
        let runtime = self.runtime.borrow();
        let Some(runtime) = runtime.as_ref() else {
            complete(failure);
            return;
        };
        runtime.spawn(async move {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            complete(tokio::task::spawn_blocking(job).await.unwrap_or(failure));
        });
    }

    pub fn shutdown(&self) {
        if let Some(runtime) = self.runtime.borrow_mut().take() {
            runtime.shutdown_background();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cold_close_checks_the_durable_bars_marker_without_opening_a_service() {
        let scratch = tempfile::tempdir().unwrap();
        let marker = scratch.path().join("bars.cleanup-pending");
        std::fs::File::create(&marker).unwrap();
        let worker = Worker::new(scratch.path().to_path_buf()).unwrap();
        worker.check_bars_close(|| {});
        assert!(matches!(
            worker.events.recv_timeout(Duration::from_secs(3)),
            Ok(Event::Bars(BarsEvent::Flushed {
                cleanup_required: true
            }))
        ));
        assert!(!scratch.path().join("bars").exists());
        std::fs::remove_file(marker).unwrap();
        worker.check_bars_close(|| {});
        assert!(matches!(
            worker.events.recv_timeout(Duration::from_secs(3)),
            Ok(Event::Bars(BarsEvent::Flushed {
                cleanup_required: false
            }))
        ));
        worker.shutdown();
    }

    #[test]
    fn shared_runtime_drives_schedule_network_io() {
        let worker = Worker::new(std::env::temp_dir()).unwrap();
        let (send, received) = mpsc::channel();
        worker.runtime.borrow().as_ref().unwrap().spawn(async move {
            let ready = tokio::net::TcpListener::bind(("127.0.0.1", 0))
                .await
                .is_ok();
            send.send(ready).unwrap();
        });
        assert_eq!(received.recv_timeout(Duration::from_secs(2)), Ok(true));
        worker.shutdown();
    }

    #[test]
    fn rejected_work_still_notifies_the_ui() {
        let worker = Worker::new(std::env::temp_dir()).unwrap();
        worker.shutdown();
        let (notify, notified) = mpsc::channel();
        worker.submit(Command::ExportDiagnostics, move || notify.send(()).unwrap());
        assert!(matches!(
            worker.events.recv_timeout(Duration::from_secs(2)),
            Ok(Event::Exported(None))
        ));
        assert_eq!(notified.recv_timeout(Duration::from_secs(2)), Ok(()));
    }

    #[test]
    fn panicking_work_sends_the_actions_failure_completion() {
        let worker = Worker::new(std::env::temp_dir()).unwrap();
        for (command, expected) in [
            (
                Command::LoadSettings,
                Event::Loaded(Settings::default(), SettingsStatus::Unavailable),
            ),
            (Command::SimulateRefresh, Event::ProbeFinished(false)),
            (Command::ExportDiagnostics, Event::Exported(None)),
            (
                Command::SaveAndExit(Settings::default()),
                Event::Saved(false),
            ),
        ] {
            let (notify, notified) = mpsc::channel();
            worker.dispatch(
                command.failure(),
                Duration::ZERO,
                || panic!("test worker failure"),
                move || notify.send(()).unwrap(),
            );
            let actual = worker.events.recv_timeout(Duration::from_secs(2)).unwrap();
            assert_eq!(
                std::mem::discriminant(&actual),
                std::mem::discriminant(&expected)
            );
            assert!(matches!(
                actual,
                Event::Loaded(_, SettingsStatus::Unavailable)
                    | Event::ProbeFinished(false)
                    | Event::Exported(None)
                    | Event::Saved(false)
            ));
            assert_eq!(notified.recv_timeout(Duration::from_secs(2)), Ok(()));
        }
    }
}
