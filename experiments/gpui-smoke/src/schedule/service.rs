use mpei_core::schedule::{
    RemoteError, ScheduleHttp, ScheduleWeek, SearchRequest, Target, WeekStart,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::{runtime::Runtime, sync::OnceCell};

#[derive(Clone)]
pub enum ScheduleService {
    Public {
        runtime: Option<Arc<Runtime>>,
        client: Arc<OnceCell<ScheduleHttp>>,
    },
    WireReplay(Option<Arc<AtomicBool>>),
}

impl ScheduleService {
    pub fn from_launch(wire_replay: bool) -> Option<Self> {
        if wire_replay
            && (!cfg!(feature = "public-schedule") || cfg!(feature = "schedule-update-test"))
        {
            let offline_once = (std::env::var("MPEI_GPUI_WIRE_CACHE_TEST").as_deref()
                == Ok("offline"))
            .then(|| Arc::new(AtomicBool::new(true)));
            return Some(Self::WireReplay(offline_once));
        }
        if cfg!(feature = "public-schedule") {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("mpei-schedule-http")
                .enable_all()
                .build()
                .ok()
                .map(Arc::new);
            Some(Self::Public {
                runtime,
                client: Arc::new(OnceCell::new()),
            })
        } else {
            None
        }
    }

    pub fn now(&self) -> time::OffsetDateTime {
        match self {
            Self::Public { .. } => time::OffsetDateTime::now_utc(),
            Self::WireReplay(_) => std::env::var_os("MPEI_GPUI_WIRE_PROGRESS_CLOCK")
                .and_then(|path| std::fs::read_to_string(path).ok())
                .and_then(|contents| contents.trim().parse().ok())
                .and_then(|seconds| time::OffsetDateTime::from_unix_timestamp(seconds).ok())
                .unwrap_or_else(|| {
                    time::OffsetDateTime::from_unix_timestamp(1_791_153_000)
                        .expect("fixed fixture instant")
                }),
        }
    }

    pub async fn search(&self, request: &SearchRequest) -> Result<Vec<Target>, RemoteError> {
        match self {
            Self::Public { runtime, client } => {
                let runtime = runtime.as_ref().ok_or(RemoteError::Unavailable)?;
                let client = client.clone();
                let request = request.clone();
                runtime
                    .spawn(async move {
                        client
                            .get_or_try_init(|| async { ScheduleHttp::new() })
                            .await?
                            .search(&request.query, request.kind)
                            .await
                    })
                    .await
                    .map_err(|_| RemoteError::Unavailable)?
            }
            Self::WireReplay(_) => {
                use mpei_core::schedule::TargetType;
                let kind = request.kind.unwrap_or(TargetType::Group);
                let payload = match kind {
                    TargetType::Group => {
                        r#"[{"id":701,"label":"УЧЕБНАЯ-01","type":"group"},
                            {"id":702,"label":"УЧЕБНАЯ-02","type":"group"}]"#
                    }
                    TargetType::Room if request.query == "Т-206" => {
                        r#"[{"id":703,"label":"Т-206","type":"auditorium"}]"#
                    }
                    TargetType::Lecturer if request.query == "Учебный преподаватель 96" => {
                        r#"[{"id":704,"label":"Учебный преподаватель 96","type":"lecturer"}]"#
                    }
                    _ => "[]",
                };
                mpei_core::schedule::parse_search(payload.as_bytes(), kind)
                    .map(|hits| hits.into_iter().filter(|hit| hit.kind == kind).collect())
            }
        }
    }

    pub async fn week(&self, target: Target, week: WeekStart) -> Result<ScheduleWeek, RemoteError> {
        match self {
            Self::Public { runtime, client } => {
                let runtime = runtime.as_ref().ok_or(RemoteError::Unavailable)?;
                let client = client.clone();
                runtime
                    .spawn(async move {
                        client
                            .get_or_try_init(|| async { ScheduleHttp::new() })
                            .await?
                            .load_week(target, week)
                            .await
                    })
                    .await
                    .map_err(|_| RemoteError::Unavailable)?
            }
            Self::WireReplay(offline_once) => {
                if offline_once.as_ref().is_some_and(|first| {
                    matches!(
                        (week.date().month(), week.date().day()),
                        (time::Month::September, _) | (time::Month::October, 12)
                    ) || first.swap(false, Ordering::Relaxed)
                }) {
                    return Err(RemoteError::Unavailable);
                }
                let payload = if offline_once.is_some() && target.id == 701 {
                    r#"[{"date":"2026.10.05","beginLesson":"09:20","endLesson":"10:55","discipline":"Учебная алгебра"}]"#
                } else if target.kind == mpei_core::schedule::TargetType::Room && target.id == 703 {
                    r#"[{"date":"2026.10.12","beginLesson":"13:45","endLesson":"15:20",
                        "discipline":"Учебные измерения","auditorium":"Т-206"}]"#
                } else if target.kind == mpei_core::schedule::TargetType::Lecturer
                    && target.id == 704
                {
                    r#"[{"date":"2026.10.12","beginLesson":"15:35","endLesson":"17:10",
                        "discipline":"Учебная оптика","lecturer":"Учебный преподаватель 96"}]"#
                } else if target.id == 701 && self.now().unix_timestamp() == 1_791_187_800 {
                    // The clock-controlled replay inserts a row before the selected class.
                    r#"[{"date":"2026.10.05","beginLesson":"08:35","endLesson":"09:10","discipline":"Учебная консультация"},
                        {"date":"2026.10.05","beginLesson":"09:20","endLesson":"10:55","discipline":"Учебная математика"}]"#
                } else if target.id == 701 {
                    r#"[{"date":"2026.10.05","beginLesson":"09:20","endLesson":"10:55","discipline":"Учебная математика"},
                        {"date":"2026.10.12","beginLesson":"11:10","endLesson":"12:45","discipline":"Учебная физика","auditorium":"Т-206","lecturer":"Учебный преподаватель 96"},
                        {"date":"2026.09.28","beginLesson":"09:20","endLesson":"10:55","discipline":"Учебная история"}]"#
                } else {
                    r#"[{"date":"2026.10.05","beginLesson":"13:45","endLesson":"15:20","discipline":"Учебная химия"}]"#
                };
                mpei_core::schedule::parse_week(
                    payload.as_bytes(),
                    target,
                    week,
                    self.now().unix_timestamp() as u64 * 1000,
                )
            }
        }
    }
}
