//! Test-only fixture cache and delayed refresh adapter. No endpoint or account.
use super::{model::FixtureSchedule, profile, search};
use mpei_core::schedule::{
    RemoteError, ScheduleProfile, ScheduleSource, ScheduleState, ScheduleStore, ScheduleWeek,
    WeekKey, WeekRequest,
};
use std::{
    fs, io,
    path::Path,
    sync::mpsc::{Sender, channel},
    thread::{JoinHandle, spawn},
};

pub struct Refresh {
    key: WeekKey,
    current: WeekKey,
    state: ScheduleState,
    last_good: ScheduleWeek,
    fresh: ScheduleWeek,
    fail_once: bool,
    writer: Sender<ScheduleWeek>,
}

pub enum Completion {
    Stale,
    Failed,
    Applied(ScheduleWeek),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Checking,
    Failed,
    Synchronized,
    Cached,
}

impl Status {
    pub fn trace(self) -> &'static str {
        match self {
            Self::Checking => "cache pending",
            Self::Failed => "cache error",
            Self::Synchronized => "network ready",
            Self::Cached => "cache ready",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Checking => "Кеш · обновляем расписание…",
            Self::Failed => "Кеш · не удалось обновить",
            Self::Synchronized => "Расписание синхронизировано",
            Self::Cached => "Кеш · сохранённое расписание",
        }
    }
}

fn store(root: &Path) -> io::Result<ScheduleStore> {
    let store = profile::fixture_store(root)?;
    let dir = root.join("weeks");
    match fs::symlink_metadata(&dir) {
        Ok(meta) if meta.is_dir() => {
            for entry in fs::read_dir(dir)? {
                if !entry?.file_type()?.is_file() {
                    return Err(io::ErrorKind::InvalidInput.into());
                }
            }
        }
        Ok(_) => return Err(io::ErrorKind::InvalidInput.into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => (),
        Err(error) => return Err(error),
    }
    Ok(store)
}

fn rename_first(snapshot: &mut ScheduleWeek, name: &str, timestamp: u64) {
    if let Some(lesson) = snapshot
        .days
        .iter_mut()
        .flat_map(|d| d.lessons.iter_mut())
        .next()
    {
        lesson.name = name.to_owned();
    }
    snapshot.fetched_at_ms = timestamp;
}

pub fn seed(root: &Path) -> io::Result<()> {
    let store = store(root)?;
    let target = search::targets()[0].clone();
    let fixture = FixtureSchedule::for_target(target.clone(), super::model::FIXTURE);
    let mut snapshot = fixture.week().snapshot.clone();
    rename_first(&mut snapshot, "Кешированное занятие", 1);
    let mut profile = ScheduleProfile::default();
    profile.select(target);
    store.write_profile(&profile)?;
    store.write_week(&snapshot)
}

impl Refresh {
    pub fn load(
        root: &Path,
        fixture: &mut FixtureSchedule,
        fail_once: bool,
    ) -> io::Result<Option<(Self, JoinHandle<()>)>> {
        let store = store(root)?;
        let key = fixture.week().snapshot.key();
        let Some(cached) = store.read_week(key)? else {
            return Ok(None);
        };
        let mut fresh = fixture.week().snapshot.clone();
        rename_first(&mut fresh, "Свежее занятие", 2);
        let mut state = ScheduleState::default();
        state.begin_week(key, Some(cached.clone()), false);
        fixture.replace_current(cached.clone());
        let (writer, pending) = channel();
        let worker = spawn(move || {
            for snapshot in pending {
                if let Err(error) = store.write_week(&snapshot) {
                    eprintln!("Synthetic weekday cache write failed: {}", error.kind());
                }
            }
        });
        Ok(Some((
            Self {
                key,
                current: key,
                state,
                last_good: cached,
                fresh,
                fail_once,
                writer,
            },
            worker,
        )))
    }

    pub fn select(&mut self, key: WeekKey) {
        if self.current != key {
            self.current = key;
            // Keep the generation monotonic so leaving and returning cannot
            // make a previously dispatched completion valid again.
            let cached = (key == self.key).then(|| self.last_good.clone());
            self.state.begin_week(key, cached, false);
        }
    }

    pub fn begin(&mut self) -> Option<(WeekRequest, Result<ScheduleWeek, RemoteError>)> {
        if self.current != self.key || self.state.week_pending() {
            return None;
        }
        let request = self
            .state
            .begin_week(self.key, Some(self.last_good.clone()), true)?;
        let fixture = if std::mem::take(&mut self.fail_once) {
            Err(RemoteError::Unavailable)
        } else {
            Ok(self.fresh.clone())
        };
        Some((request, fixture))
    }

    pub fn finish(
        &mut self,
        request: WeekRequest,
        result: Result<ScheduleWeek, RemoteError>,
    ) -> Completion {
        if !self.state.finish_week(request, result) {
            return Completion::Stale;
        }
        if self.state.week_error().is_some() {
            return Completion::Failed;
        }
        let Some(week) = self.state.visible_week() else {
            return Completion::Failed;
        };
        self.last_good = week.week.clone();
        let _ = self.writer.send(self.last_good.clone());
        Completion::Applied(self.last_good.clone())
    }

    pub fn status(&self) -> Option<Status> {
        if self.current != self.key {
            return None;
        }
        let source = self.state.visible_week()?.source;
        Some(if self.state.week_pending() {
            Status::Checking
        } else if self.state.week_error().is_some() {
            Status::Failed
        } else if source == ScheduleSource::Network {
            Status::Synchronized
        } else {
            Status::Cached
        })
    }
}
