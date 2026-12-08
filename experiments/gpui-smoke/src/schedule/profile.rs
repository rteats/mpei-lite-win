//! Keep timetable preferences separate from the existing Win32 profile.
use mpei_core::schedule::{ScheduleProfile, ScheduleStore, ScheduleWeek, WeekStart};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel, sync_channel};
use std::thread::{JoinHandle, spawn};
use std::time::Duration;

pub enum Save {
    Profile(ScheduleProfile),
    Week(ScheduleWeek, WeekStart),
}

type Loaded = (
    ScheduleProfile,
    Option<Sender<Save>>,
    Option<JoinHandle<()>>,
);

pub(super) fn fixture_store(path: &Path) -> io::Result<ScheduleStore> {
    let root = path.canonicalize()?;
    let temp = std::env::temp_dir().canonicalize()?;
    if root.parent() != Some(temp.as_path())
        || !root
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("mpei-gpui-profile."))
        || !std::fs::symlink_metadata(path)?.is_dir()
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    for name in ["profile.json", "search-index.json"] {
        match std::fs::symlink_metadata(root.join(name)) {
            Ok(meta) if !meta.file_type().is_file() => {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(ScheduleStore::new(root))
}

pub fn start(path: Option<PathBuf>) -> Loaded {
    start_with(path, fixture_store)
}

pub fn public_path(replay: Option<&Path>) -> Option<PathBuf> {
    if let Some(replay) = replay {
        Some(replay.join("schedule-test-profile"))
    } else if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .filter(|root| root.is_absolute())
            .map(|root| root.join("MPEI Lite GPUI").join("schedule"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|root| root.is_absolute())
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .filter(|root| root.is_absolute())
                    .map(|home| home.join(".local").join("share"))
            })
            .map(|root| root.join("mpei-lite-gpui").join("schedule"))
    }
}

pub fn start_public(path: Option<PathBuf>) -> Loaded {
    start_with(path, |path| Ok(ScheduleStore::new(path.to_path_buf())))
}

fn start_with(path: Option<PathBuf>, store_for: fn(&Path) -> io::Result<ScheduleStore>) -> Loaded {
    let Some(path) = path else {
        return (ScheduleProfile::default(), None, None);
    };
    let (ready, loaded) = sync_channel(0);
    let (save, pending) = channel();
    let worker = spawn(move || {
        let store = match store_for(&path) {
            Ok(store) => store,
            Err(error) => {
                eprintln!("Schedule profile disabled: {}", error.kind());
                return;
            }
        };
        let profile = match store.read_profile() {
            Ok(profile) => profile,
            Err(error) => {
                eprintln!("Schedule profile read failed: {}", error.kind());
                ScheduleProfile::default()
            }
        };
        if ready.send(profile).is_err() {
            return;
        }
        let mut pruned_for = None;
        while let Ok(operation) = pending.recv() {
            // One worker receives accepted updates in UI order.
            let result = match operation {
                Save::Profile(profile) => store
                    .write_profile(&profile)
                    .and_then(|()| store.write_search_index(&profile)),
                Save::Week(week, current) => store.write_week(&week).and_then(|()| {
                    if pruned_for != Some(current) {
                        store.prune_weeks(current)?;
                        pruned_for = Some(current);
                    }
                    Ok(())
                }),
            };
            if let Err(error) = result {
                eprintln!("Schedule cache write failed: {}", error.kind());
            }
        }
    });
    if let Ok(profile) = loaded.recv_timeout(Duration::from_millis(250)) {
        (profile, Some(save), Some(worker))
    } else {
        // A slow/unavailable directory must not hold or reopen the UI.
        (ScheduleProfile::default(), None, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::{Search, targets};

    #[test]
    fn most_recent_save_restores_names_and_target_identity_after_restart() {
        let path = std::env::temp_dir().join(format!(
            "mpei-gpui-profile.{}-ordered-test",
            std::process::id()
        ));
        std::fs::create_dir(&path).unwrap();
        let (loaded, save, worker) = start(Some(path.clone()));
        let mut profile = Search::with_profile(loaded).profile;
        assert!(profile.selected().is_none());
        let [group, _, room, _] = targets();
        profile.select(group.clone());
        profile.toggle_favorite(group.clone());
        let save = save.expect("test profile writer available");
        save.send(Save::Profile(profile.clone())).unwrap();
        profile.rename_favorite(group.key(), "Synthetic name");
        profile.select(room.clone());
        profile.select(group.clone());
        profile.select(room.clone());
        save.send(Save::Profile(profile)).unwrap();
        drop(save);
        worker.unwrap().join().unwrap();

        let (loaded, save, worker) = start(Some(path.clone()));
        let mut profile = Search::with_profile(loaded).profile;
        assert_eq!(profile.selected(), Some(&room));
        assert_eq!(profile.recent(), &[room, group.clone()]);
        assert_eq!(profile.favorites()[0].name(), "Synthetic name");
        profile.rename_favorite(group.key(), "");
        assert_eq!(profile.favorites()[0].name(), group.name);
        drop(save);
        worker.unwrap().join().unwrap();

        std::fs::write(path.join("profile.json"), b"invalid").unwrap();
        let (loaded, save, worker) = start(Some(path.clone()));
        assert!(loaded.selected().is_none());
        assert!(loaded.favorites().is_empty());
        drop(save);
        worker.unwrap().join().unwrap();
        std::fs::remove_dir_all(path).unwrap();
    }
}
