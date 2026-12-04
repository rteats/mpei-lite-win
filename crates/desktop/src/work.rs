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
    Visible(u64),
    SimulateRefresh,
    ExportDiagnostics,
    SaveAndExit(Settings),
}

pub enum Event {
    Loaded(Settings, SettingsStatus),
    ProbeFinished(bool),
    Exported(Option<PathBuf>),
    Saved(bool),
    Recorded,
}

pub struct Worker {
    runtime: RefCell<Option<Runtime>>,
    storage: Arc<Mutex<Storage>>,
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
                    .enable_time()
                    .build()?,
            )),
            storage: Arc::new(Mutex::new(Storage::new(path))),
            send,
            events,
        })
    }

    pub fn submit(&self, command: Command, notify: impl FnOnce() + Send + 'static) {
        let storage = self.storage.clone();
        let send = self.send.clone();
        let runtime = self.runtime.borrow();
        let Some(runtime) = runtime.as_ref() else {
            return;
        };
        runtime.spawn(async move {
            let started = Instant::now();
            if matches!(command, Command::SimulateRefresh) {
                tokio::time::sleep(Duration::from_millis(1500)).await;
            }
            let event = tokio::task::spawn_blocking(move || {
                if matches!(command, Command::SimulateRefresh) {
                    // This deliberately blocks a worker to exercise the disk-work boundary.
                    std::thread::sleep(Duration::from_millis(750));
                }
                let storage = storage.lock().unwrap_or_else(|error| error.into_inner());
                match command {
                    Command::LoadSettings => {
                        let (settings, status) = storage.load_settings();
                        let stage = match status {
                            SettingsStatus::Invalid => Some(Stage::SettingsInvalid),
                            SettingsStatus::Unavailable => Some(Stage::SettingsUnavailable),
                            _ => None,
                        };
                        if let Some(stage) = stage {
                            let _ = storage.record(stage, millis(started.elapsed()));
                        }
                        Event::Loaded(settings, status)
                    }
                    Command::Visible(elapsed) => {
                        let _ = storage.record(Stage::Started, elapsed);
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
                    Command::SaveAndExit(settings) => {
                        let saved = storage.save_settings(&settings).is_ok();
                        if !saved {
                            let _ = storage
                                .record(Stage::SettingsSaveFailed, millis(started.elapsed()));
                        }
                        Event::Saved(saved)
                    }
                }
            })
            .await;
            if let Ok(event) = event {
                let _ = send.send(event);
                notify();
            }
        });
    }

    pub fn shutdown(&self) {
        if let Some(runtime) = self.runtime.borrow_mut().take() {
            runtime.shutdown_background();
        }
    }
}
