use super::{
    ScheduleProfile, ScheduleWeek, Target, TargetType, WeekKey, WeekStart, parse_calendar_date,
};
use crate::read_bounded;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const VERSION: u32 = 1;
const PROFILE_LIMIT: u64 = 1_000_000;
const SEARCH_INDEX_LIMIT: usize = 1_000_000;
const SNAPSHOT_LIMIT: u64 = 4_000_000;

#[derive(Deserialize, Serialize)]
struct Envelope<T> {
    version: u32,
    data: T,
}

/// Use a user-local directory disjoint from account records and diagnostics.
pub struct ScheduleStore {
    root: PathBuf,
}

impl ScheduleStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// Missing, oversized, invalid, and unsupported snapshots are cache misses.
    /// A valid later download atomically replaces a corrupt entry.
    pub fn read_week(&self, key: WeekKey) -> io::Result<Option<ScheduleWeek>> {
        Ok(read::<ScheduleWeek>(&self.week_path(key), SNAPSHOT_LIMIT)?
            .filter(|value| value.key() == key && value.usable()))
    }

    pub fn write_week(&self, week: &ScheduleWeek) -> io::Result<()> {
        if !week.usable() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        write(&self.week_path(week.key()), week, SNAPSHOT_LIMIT)
    }

    pub fn read_profile(&self) -> io::Result<ScheduleProfile> {
        let mut profile = read::<ScheduleProfile>(&self.root.join("profile.json"), PROFILE_LIMIT)?
            .unwrap_or_default();
        // A missing separate index may be an old profile's embedded index.
        // Cache I/O must never prevent restoration of user preferences.
        if let Ok(Some(index)) =
            read::<Vec<Target>>(&self.search_index_path(), SEARCH_INDEX_LIMIT as u64)
        {
            profile.index = index;
        }
        profile.sanitize();
        Ok(profile)
    }

    pub fn write_profile(&self, profile: &ScheduleProfile) -> io::Result<()> {
        write(&self.root.join("profile.json"), profile, PROFILE_LIMIT)
    }

    /// Persist disposable discovery separately from essential preferences.
    /// Keep a byte-bounded, newest-first set; a single large record cannot
    /// crowd out all smaller entries.
    pub fn write_search_index(&self, profile: &ScheduleProfile) -> io::Result<()> {
        let overhead = serde_json::to_vec(&Envelope {
            version: VERSION,
            data: [(); 0],
        })?
        .len();
        let mut bytes_remaining = SEARCH_INDEX_LIMIT - overhead;
        let mut entries = Vec::new();
        for entry in &profile.index {
            let bytes = serde_json::to_vec(entry)?.len() + usize::from(!entries.is_empty());
            if bytes <= bytes_remaining {
                entries.push(entry);
                bytes_remaining -= bytes;
            }
        }
        write(
            &self.search_index_path(),
            &entries,
            SEARCH_INDEX_LIMIT as u64,
        )
    }

    fn search_index_path(&self) -> PathBuf {
        self.root.join("search-index.json")
    }

    /// Run on the blocking worker at startup/date rollover, not on every read.
    /// Only known schedule filenames are eligible for pruning.
    pub fn prune_weeks(&self, current: WeekStart) -> io::Result<usize> {
        let files = match fs::read_dir(self.root.join("weeks")) {
            Ok(files) => files,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(error),
        };
        let mut removed = 0;
        for entry in files {
            let entry = entry?;
            if !entry.file_type()?.is_file() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if obsolete(name, current) {
                match fs::remove_file(entry.path()) {
                    Ok(()) => removed += 1,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => (),
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(removed)
    }

    fn week_path(&self, key: WeekKey) -> PathBuf {
        self.root.join("weeks").join(format!(
            "{}-{}-{}.json",
            key.target.kind.api_name(),
            key.target.id,
            key.week.date()
        ))
    }
}

fn obsolete(name: &str, current: WeekStart) -> bool {
    let Some(stem) = name.strip_suffix(".json") else {
        return false;
    };
    let Some((kind, rest)) = stem.split_once('-') else {
        return false;
    };
    let Some((id, date)) = rest.split_once('-') else {
        return false;
    };
    if TargetType::from_api_name(kind).is_none() || !id.parse::<i64>().is_ok_and(|id| id > 0) {
        return false;
    }
    let bytes = date.as_bytes();
    if bytes.len() != 10
        || bytes.iter().enumerate().any(|(i, b)| {
            if i == 4 || i == 7 {
                *b != b'-'
            } else {
                !b.is_ascii_digit()
            }
        })
    {
        return false;
    }
    parse_calendar_date(date, b'-')
        .and_then(|date| date.try_into().ok())
        .is_none_or(|week| !current.retains(week))
}

fn read<T: DeserializeOwned>(path: &Path, limit: u64) -> io::Result<Option<T>> {
    match read_bounded(path, limit) {
        Ok(bytes) => Ok(serde_json::from_slice::<Envelope<T>>(&bytes)
            .ok()
            .filter(|value| value.version == VERSION)
            .map(|value| value.data)),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::InvalidData
            ) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

fn write<T: Serialize>(path: &Path, value: &T, limit: u64) -> io::Result<()> {
    use std::io::Write;
    let bytes = serde_json::to_vec(&Envelope {
        version: VERSION,
        data: value,
    })?;
    if bytes.len() as u64 > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let directory = path.parent().expect("schedule paths have a parent");
    fs::create_dir_all(directory)?;
    let mut temp = tempfile::NamedTempFile::new_in(directory)?;
    temp.write_all(&bytes)?;
    temp.as_file().sync_all()?;
    temp.into_temp_path()
        .persist(path)
        .map_err(|error| error.error)
}
