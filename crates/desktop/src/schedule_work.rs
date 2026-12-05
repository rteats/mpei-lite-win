//! Schedule worker boundary. No window handles or view state cross it.
use mpei_core::schedule::{
    RemoteError, ScheduleHttp, ScheduleProfile, ScheduleStore, ScheduleWeek, SearchRequest, Target,
    WeekRequest, WeekStart,
};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::sync::{OnceCell, mpsc};
use tokio::task::JoinHandle;

pub enum ScheduleEvent {
    Profile(io::Result<ScheduleProfile>),
    Cache(WeekRequest, io::Result<Option<ScheduleWeek>>),
    Search(SearchRequest, Result<Vec<Target>, RemoteError>),
    Week(WeekRequest, Result<ScheduleWeek, RemoteError>),
    PreferencesSaved(bool),
    Flushed { preferences_saved: bool },
}

enum Disk {
    Profile,
    Cache(WeekRequest),
    SavePreferences(ScheduleProfile),
    SaveIndex(ScheduleProfile),
    SaveWeek(ScheduleWeek),
    Prune(WeekStart),
    Finish,
}

impl Disk {
    fn failure(&self) -> Option<ScheduleEvent> {
        match self {
            Self::Profile => Some(ScheduleEvent::Profile(Err(io::Error::other(
                "schedule worker",
            )))),
            Self::Cache(request) => Some(ScheduleEvent::Cache(
                *request,
                Err(io::Error::other("schedule worker")),
            )),
            Self::SavePreferences(_) => Some(ScheduleEvent::PreferencesSaved(false)),
            Self::Finish => Some(ScheduleEvent::Flushed {
                preferences_saved: false,
            }),
            _ => None,
        }
    }

    fn perform(self, store: &ScheduleStore) -> Option<ScheduleEvent> {
        match self {
            Self::Profile => Some(ScheduleEvent::Profile(store.read_profile())),
            Self::Cache(request) => {
                Some(ScheduleEvent::Cache(request, store.read_week(request.key)))
            }
            Self::SavePreferences(profile) => Some(ScheduleEvent::PreferencesSaved(
                store.write_profile(&profile).is_ok(),
            )),
            Self::SaveIndex(profile) => {
                let _ = store.write_search_index(&profile);
                None
            }
            Self::SaveWeek(week) => {
                let _ = store.write_week(&week);
                None
            }
            Self::Prune(week) => {
                let _ = store.prune_weeks(week);
                None
            }
            Self::Finish => None, // The queue answers the barrier, not a blocking job.
        }
    }
}

#[derive(Default)]
struct RequestSlot(RefCell<Option<JoinHandle<()>>>);

impl RequestSlot {
    fn start(&self, runtime: &Handle, work: impl Future<Output = ()> + Send + 'static) {
        self.cancel();
        *self.0.borrow_mut() = Some(runtime.spawn(work));
    }
    fn cancel(&self) {
        if let Some(task) = self.0.borrow_mut().take() {
            task.abort();
        }
    }
}

type Sink = Arc<dyn Fn(ScheduleEvent) + Send + Sync>;

pub struct ScheduleWork {
    handle: Handle,
    http: Arc<OnceCell<ScheduleHttp>>,
    disk: mpsc::UnboundedSender<Disk>,
    sink: Sink,
    search: RequestSlot,
    week: RequestSlot,
    wrote: Cell<bool>,
    preference_revision: Cell<u64>,
}

impl ScheduleWork {
    pub fn new(
        handle: Handle,
        path: PathBuf,
        sink: impl Fn(ScheduleEvent) + Send + Sync + 'static,
    ) -> Self {
        let (disk, mut queue) = mpsc::unbounded_channel::<Disk>();
        let store = Arc::new(ScheduleStore::new(path));
        let sink: Sink = Arc::new(sink);
        let publish = sink.clone();
        handle.spawn(async move {
            // Await each blocking operation before accepting the next one.
            // FIFO ordering includes the shutdown barrier and all snapshot writes.
            let mut preferences_saved = true;
            while let Some(command) = queue.recv().await {
                if matches!(command, Disk::Finish) {
                    publish(ScheduleEvent::Flushed { preferences_saved });
                    continue;
                }
                let fallback = command.failure();
                let store = store.clone();
                let result = tokio::task::spawn_blocking(move || command.perform(&store)).await;
                if let Some(event) = result.unwrap_or(fallback) {
                    // A later successful write is a complete newer snapshot.
                    if let ScheduleEvent::PreferencesSaved(ok) = event {
                        preferences_saved = ok;
                    }
                    publish(event);
                }
            }
        });
        Self {
            handle,
            http: Arc::new(OnceCell::new()),
            disk,
            sink,
            search: RequestSlot::default(),
            week: RequestSlot::default(),
            wrote: Cell::new(false),
            preference_revision: Cell::new(0),
        }
    }

    fn enqueue(&self, command: Disk) {
        if let Err(error) = self.disk.send(command)
            && let Some(event) = error.0.failure()
        {
            (self.sink)(event);
        }
    }

    pub fn load_profile(&self) {
        self.enqueue(Disk::Profile);
    }
    pub fn read_cache(&self, request: WeekRequest) {
        self.enqueue(Disk::Cache(request));
    }
    pub fn prune(&self, current: WeekStart) {
        self.enqueue(Disk::Prune(current));
    }

    pub fn preference_revision(&self) -> u64 {
        self.preference_revision.get()
    }

    pub fn save_profile(&self, profile: ScheduleProfile) {
        self.preference_revision
            .set(self.preference_revision.get().wrapping_add(1));
        self.wrote.set(true);
        self.enqueue(Disk::SavePreferences(profile));
    }
    pub fn save_index(&self, profile: ScheduleProfile) {
        self.wrote.set(true);
        self.enqueue(Disk::SaveIndex(profile));
    }
    pub fn save_week(&self, week: ScheduleWeek) {
        self.wrote.set(true);
        self.enqueue(Disk::SaveWeek(week));
    }

    pub fn cancel_search(&self) {
        self.search.cancel();
    }
    pub fn cancel_week(&self) {
        self.week.cancel();
    }

    pub fn search(&self, request: SearchRequest, delay: Duration) {
        let (http, publish) = (self.http.clone(), self.sink.clone());
        self.search.start(&self.handle, async move {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            let result = match http.get_or_try_init(|| async { ScheduleHttp::new() }).await {
                Ok(http) => http.search(&request.query, request.kind).await,
                Err(error) => Err(error),
            };
            publish(ScheduleEvent::Search(request, result));
        });
    }

    pub fn refresh(&self, request: WeekRequest, target: Target) {
        let (http, publish) = (self.http.clone(), self.sink.clone());
        self.week.start(&self.handle, async move {
            let result = match http.get_or_try_init(|| async { ScheduleHttp::new() }).await {
                Ok(http) => http.load_week(target, request.key.week).await,
                Err(error) => Err(error),
            };
            publish(ScheduleEvent::Week(request, result));
        });
    }

    /// Whether closing must wait for previously accepted writes.
    pub fn close(&self) -> bool {
        self.cancel_week();
        self.cancel_search();
        if self.wrote.get() {
            self.enqueue(Disk::Finish);
        }
        self.wrote.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mpei_core::schedule::TargetType;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc as events,
    };

    #[test]
    fn closing_flushes_preferences_in_submission_order() {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "mpei-schedule-worker-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .build()
            .unwrap();
        let (send, received) = events::channel();
        let work = ScheduleWork::new(runtime.handle().clone(), path.clone(), move |event| {
            send.send(event).unwrap()
        });
        for id in [21, 22] {
            let mut profile = ScheduleProfile::default();
            profile.select(Target {
                id,
                kind: TargetType::Group,
                name: format!("Synthetic {id}"),
                description: String::new(),
            });
            work.save_profile(profile);
        }
        assert!(work.close());
        for _ in 0..2 {
            assert!(matches!(
                received.recv_timeout(Duration::from_secs(5)),
                Ok(ScheduleEvent::PreferencesSaved(true))
            ));
        }
        assert!(matches!(
            received.recv_timeout(Duration::from_secs(5)),
            Ok(ScheduleEvent::Flushed {
                preferences_saved: true
            })
        ));
        assert_eq!(
            ScheduleStore::new(path.clone())
                .read_profile()
                .unwrap()
                .selected()
                .unwrap()
                .id,
            22
        );
        drop(work);
        drop(runtime);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn closing_reports_an_unrecovered_preference_write_failure() {
        let path =
            std::env::temp_dir().join(format!("mpei-schedule-failed-close-{}", std::process::id()));
        let blocked = path.join("profile.json");
        std::fs::create_dir_all(&blocked).unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .build()
            .unwrap();
        let (send, received) = events::channel();
        let work = ScheduleWork::new(runtime.handle().clone(), path.clone(), move |event| {
            send.send(event).unwrap()
        });
        work.save_profile(ScheduleProfile::default());
        assert!(work.close());
        assert!(matches!(
            received.recv_timeout(Duration::from_secs(5)),
            Ok(ScheduleEvent::PreferencesSaved(false))
        ));
        assert!(matches!(
            received.recv_timeout(Duration::from_secs(5)),
            Ok(ScheduleEvent::Flushed {
                preferences_saved: false
            })
        ));
        drop(work);
        drop(runtime);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn replacing_a_request_aborts_the_old_future() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_time()
            .build()
            .unwrap();
        let slot = RequestSlot::default();
        let (send, result) = events::channel();
        let old = send.clone();
        slot.start(runtime.handle(), async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            old.send(1).unwrap();
        });
        slot.start(runtime.handle(), async move {
            send.send(2).unwrap();
        });
        assert_eq!(result.recv_timeout(Duration::from_secs(2)), Ok(2));
        assert_eq!(
            result.recv_timeout(Duration::from_millis(250)),
            Err(events::RecvTimeoutError::Disconnected)
        );
    }
}
