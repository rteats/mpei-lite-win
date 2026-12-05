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

use serde::{Deserialize, Serialize};
use time::{Date, Duration, OffsetDateTime, Time, UtcOffset, Weekday};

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

    fn display_name(self) -> &'static str {
        match self {
            Self::Group => "Группа",
            Self::Lecturer => "Преподаватель",
            Self::Room => "Аудитория",
            Self::Person => "Люди",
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
#[serde(try_from = "Date", into = "Date")]
pub struct WeekStart(Date);

impl From<WeekStart> for Date {
    fn from(value: WeekStart) -> Self {
        value.0
    }
}

impl TryFrom<Date> for WeekStart {
    type Error = &'static str;
    fn try_from(date: Date) -> Result<Self, Self::Error> {
        if date.weekday() == Weekday::Monday && date.checked_add(Duration::days(6)).is_some() {
            Ok(Self(date))
        } else {
            Err("invalid schedule week start")
        }
    }
}

impl WeekStart {
    /// Round a timetable date to its Monday. The supported UI dates (2000–2100)
    /// are far inside the date type's representable interval.
    pub fn containing(date: Date) -> Self {
        Self::try_from(date - Duration::days(i64::from(date.weekday().number_days_from_monday())))
            .expect("date outside representable timetable weeks")
    }

    /// The modern university timetable uses Moscow UTC+03:00, not the host timezone.
    pub fn at_moscow(instant: OffsetDateTime) -> Self {
        let moscow = UtcOffset::from_hms(3, 0, 0).expect("valid Moscow offset");
        Self::containing(instant.to_offset(moscow).date())
    }

    pub fn current_moscow() -> Self {
        Self::at_moscow(OffsetDateTime::now_utc())
    }

    pub const fn date(self) -> Date {
        self.0
    }

    pub fn offset(self, weeks: i32) -> Option<Self> {
        self.0
            .checked_add(Duration::weeks(i64::from(weeks)))?
            .try_into()
            .ok()
    }

    pub fn retains(self, candidate: Self) -> bool {
        let days = (candidate.0 - self.0).whole_days();
        (-12 * 7..=26 * 7).contains(&days)
    }

    fn dates(self) -> impl Iterator<Item = Date> {
        (0..7).map(move |d| self.0 + Duration::days(d))
    }

    pub fn sunday(self) -> Date {
        self.0 + Duration::days(6)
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
    pub date: Date,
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

fn local_time(time: &str) -> Option<Time> {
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
    Time::from_hms(hour.parse().ok()?, minute.parse().ok()?, 0).ok()
}

/// The API uses a fixed four-digit year and two-digit month/day.
fn parse_calendar_date(value: &str, separator: u8) -> Option<Date> {
    let bytes = value.as_bytes();
    if bytes.len() != 10
        || bytes.iter().enumerate().any(|(i, b)| {
            if i == 4 || i == 7 {
                *b != separator
            } else {
                !b.is_ascii_digit()
            }
        })
    {
        return None;
    }
    let month = time::Month::try_from(value[5..7].parse::<u8>().ok()?).ok()?;
    Date::from_calendar_date(value[..4].parse().ok()?, month, value[8..].parse().ok()?).ok()
}

pub fn lesson_period(start: &str) -> Option<u8> {
    let time = local_time(start)?;
    [
        (9, 20),
        (11, 10),
        (13, 45),
        (15, 35),
        (17, 20),
        (18, 55),
        (20, 30),
    ]
    .iter()
    .position(|slot| *slot == (time.hour(), time.minute()))
    .map(|index| index as u8 + 1)
}
