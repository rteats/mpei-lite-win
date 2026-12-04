//! Portable schedule data, search, request state and persistence. Disk methods
//! are synchronous; call them on the shared runtime's blocking workers, not from Win32.
mod http;
mod search;
mod state;
mod store;
mod wire;

pub use http::{ScheduleHttp, search_urls, week_url};
pub use search::{Favorite, ScheduleProfile, rank_targets, should_query_server};
pub use state::{ScheduleState, SearchRequest, WeekRequest};
pub use store::ScheduleStore;
pub use wire::{RemoteError, parse_search, parse_week};

use chrono::{DateTime, Datelike, Days, FixedOffset, NaiveDate, NaiveTime, TimeZone};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetType {
    Group,
    Lecturer,
    Room,
    Person,
}

impl TargetType {
    pub const PRIMARY: [Self; 3] = [Self::Group, Self::Lecturer, Self::Room];

    pub const fn api_name(self) -> &'static str {
        match self {
            Self::Group => "group",
            Self::Lecturer => "lecturer",
            Self::Room => "auditorium",
            Self::Person => "person",
        }
    }

    fn from_api_name(name: &str) -> Option<Self> {
        [Self::Group, Self::Lecturer, Self::Room, Self::Person]
            .into_iter()
            .find(|ty| name.eq_ignore_ascii_case(ty.api_name()))
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct TargetKey {
    pub kind: TargetType,
    pub id: i64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Target {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub kind: TargetType,
}

impl Target {
    pub const fn key(&self) -> TargetKey {
        TargetKey {
            kind: self.kind,
            id: self.id,
        }
    }

    fn usable(&self) -> bool {
        self.id > 0 && !self.name.trim().is_empty()
    }
}

/// A Monday. Deserialization rejects any other weekday.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(try_from = "NaiveDate", into = "NaiveDate")]
pub struct WeekStart(NaiveDate);

impl From<WeekStart> for NaiveDate {
    fn from(value: WeekStart) -> Self {
        value.0
    }
}

impl TryFrom<NaiveDate> for WeekStart {
    type Error = &'static str;
    fn try_from(date: NaiveDate) -> Result<Self, Self::Error> {
        if date.weekday().num_days_from_monday() == 0
            && date.checked_add_days(Days::new(6)).is_some()
        {
            Ok(Self(date))
        } else {
            Err("invalid schedule week start")
        }
    }
}

impl WeekStart {
    /// Round a timetable date to its Monday. The supported UI dates (2000–2100)
    /// are far inside chrono's representable interval.
    pub fn containing(date: NaiveDate) -> Self {
        Self::try_from(date - Days::new(u64::from(date.weekday().num_days_from_monday())))
            .expect("date outside representable timetable weeks")
    }

    /// The modern university timetable uses Moscow UTC+03:00, not the host timezone.
    pub fn at_moscow<Tz: TimeZone>(instant: DateTime<Tz>) -> Self {
        let moscow = FixedOffset::east_opt(3 * 60 * 60).expect("valid Moscow offset");
        Self::containing(instant.with_timezone(&moscow).date_naive())
    }

    pub const fn date(self) -> NaiveDate {
        self.0
    }

    pub fn offset(self, weeks: i32) -> Option<Self> {
        self.0
            .checked_add_signed(chrono::TimeDelta::weeks(i64::from(weeks)))?
            .try_into()
            .ok()
    }

    pub fn retains(self, candidate: Self) -> bool {
        let days = (candidate.0 - self.0).num_days();
        (-12 * 7..=26 * 7).contains(&days)
    }

    fn dates(self) -> impl Iterator<Item = NaiveDate> {
        (0..7).map(move |d| self.0 + Days::new(d))
    }

    pub fn sunday(self) -> NaiveDate {
        self.0 + Days::new(6)
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct WeekKey {
    pub target: TargetKey,
    pub week: WeekStart,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Lesson {
    pub name: String,
    pub kind: String,
    /// University-local 24-hour time, normalized to HH:MM; not converted.
    pub start: String,
    pub end: String,
    pub room: String,
    pub lecturer: String,
    pub groups: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ScheduleDay {
    pub date: NaiveDate,
    pub lessons: Vec<Lesson>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ScheduleWeek {
    pub target: Target,
    pub week: WeekStart,
    pub days: Vec<ScheduleDay>,
    pub fetched_at_ms: u64,
}

impl ScheduleWeek {
    pub fn key(&self) -> WeekKey {
        WeekKey {
            target: self.target.key(),
            week: self.week,
        }
    }

    fn usable(&self) -> bool {
        self.target.usable()
            && self.days.len() == 7
            && self.days.iter().zip(self.week.dates()).all(|(day, date)| {
                day.date == date
                    && day.lessons.iter().all(|lesson| {
                        !lesson.name.is_empty()
                            && local_time(&lesson.start).is_some()
                            && local_time(&lesson.end).is_some()
                    })
            })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScheduleSource {
    Cache,
    Network,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VisibleWeek {
    pub week: ScheduleWeek,
    pub source: ScheduleSource,
}

fn local_time(time: &str) -> Option<NaiveTime> {
    let (hour, minute) = time.trim().split_once(':')?;
    if hour.is_empty()
        || hour.len() > 2
        || minute.len() != 2
        || !hour
            .bytes()
            .chain(minute.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    NaiveTime::from_hms_opt(hour.parse().ok()?, minute.parse().ok()?, 0)
}

pub fn lesson_period(start: &str) -> Option<u8> {
    let normalized = local_time(start)?.format("%H:%M").to_string();
    [
        "09:20", "11:10", "13:45", "15:35", "17:20", "18:55", "20:30",
    ]
    .iter()
    .position(|time| *time == normalized)
    .map(|index| index as u8 + 1)
}
