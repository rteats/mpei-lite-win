use super::{Lesson, MOSCOW_OFFSET, ScheduleWeek, WeekStart, local_time};
use icu_normalizer::ComposingNormalizer;
use std::collections::BTreeMap;
use time::{OffsetDateTime, Time};

const PERIOD_STARTS: [(u8, u8); 7] = [
    (9, 20),
    (11, 10),
    (13, 45),
    (15, 35),
    (17, 20),
    (18, 55),
    (20, 30),
];

pub(super) fn subject_key(name: &str) -> String {
    ComposingNormalizer::new_nfkc()
        .normalize(name)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .replace('ё', "е")
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
}

pub(super) fn abbreviate_subject(official_name: &str) -> String {
    const CONNECTING_WORDS: [&str; 11] =
        ["в", "во", "для", "и", "из", "к", "на", "о", "по", "с", "со"];
    let name = official_name
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if name.encode_utf16().count() <= 14 {
        return name;
    }
    let terms: Vec<_> = words(&name)
        .filter(|term| !CONNECTING_WORDS.contains(&term.to_lowercase().as_str()))
        .take(8)
        .collect();
    match terms.as_slice() {
        [] => format!("{}…", name.chars().take(11).collect::<String>()),
        [term] => format!("{}.", term.chars().take(10).collect::<String>()),
        [first, second] => {
            let shorten = |term: &str| {
                if term.encode_utf16().count() > 6 {
                    format!("{}.", term.chars().take(3).collect::<String>())
                } else {
                    term.to_owned()
                }
            };
            format!("{} {}", shorten(first), shorten(second))
        }
        _ => terms
            .iter()
            .filter_map(|term| term.chars().next())
            .flat_map(char::to_uppercase)
            .collect(),
    }
}

/// A row keyed by actual start time, with lessons in Monday-to-Sunday order.
pub struct TimetableRow<'a> {
    pub start: Option<String>,
    pub period: Option<u8>,
    pub lessons: [Vec<&'a Lesson>; 7],
}

pub fn lesson_period(start: &str) -> Option<u8> {
    period_number(local_time(start)?)
}

fn period_number(start: Time) -> Option<u8> {
    PERIOD_STARTS
        .iter()
        .position(|slot| *slot == (start.hour(), start.minute()))
        .map(|index| index as u8 + 1)
}

/// Keep all standard periods, insert other start times in order and place
/// lessons without a parseable start last.
pub fn timetable_rows(week: &ScheduleWeek) -> Vec<TimetableRow<'_>> {
    let mut by_start: BTreeMap<Option<Time>, [Vec<&Lesson>; 7]> = BTreeMap::new();
    for (hour, minute) in PERIOD_STARTS {
        by_start.insert(
            Some(Time::from_hms(hour, minute, 0).unwrap()),
            Default::default(),
        );
    }
    for day in &week.days {
        let column = (day.date - week.week.date()).whole_days();
        if (0..7).contains(&column) {
            for lesson in &day.lessons {
                by_start.entry(local_time(&lesson.start)).or_default()[column as usize]
                    .push(lesson);
            }
        }
    }
    let unspecified = by_start.remove(&None);
    let mut rows: Vec<_> = by_start
        .into_iter()
        .map(|(start, lessons)| TimetableRow {
            start: start.map(|time| format!("{:02}:{:02}", time.hour(), time.minute())),
            period: start.and_then(period_number),
            lessons,
        })
        .collect();
    if let Some(lessons) = unspecified {
        rows.push(TimetableRow {
            start: None,
            period: None,
            lessons,
        });
    }
    rows
}

/// Clock for modern MPEI schedules; the host time zone never affects the grid.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MoscowScheduleTime(OffsetDateTime);

impl MoscowScheduleTime {
    pub fn from_instant(instant: OffsetDateTime) -> Self {
        Self(instant.to_offset(MOSCOW_OFFSET))
    }

    pub fn now() -> Self {
        Self::from_instant(OffsetDateTime::now_utc())
    }

    pub fn day_in(self, week: WeekStart) -> Option<usize> {
        let day = (self.0.date() - week.date()).whole_days();
        (0..7).contains(&day).then_some(day as usize)
    }

    /// The start is inclusive; the end is exclusive, including for off-slot lessons.
    pub fn lesson_progress(self, week: WeekStart, day: usize, lesson: &Lesson) -> Option<f32> {
        if self.day_in(week) != Some(day) {
            return None;
        }
        let start = local_time(&lesson.start)?;
        let end = local_time(&lesson.end)?;
        let now = self.0.time();
        (start <= now && now < end)
            .then(|| ((now - start).as_seconds_f64() / (end - start).as_seconds_f64()) as f32)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum TimetableDirection {
    Left,
    Right,
    Up,
    Down,
}

/// Coordinates are (period row, day column), excluding the period gutter.
/// Prefer another slot on the same axis, then scan cyclically along the
/// requested axis. On fallback, ties go to the earlier orthogonal coordinate.
pub fn next_timetable_slot(
    current: (usize, usize),
    direction: TimetableDirection,
    occupied: impl IntoIterator<Item = (usize, usize)>,
) -> Option<(usize, usize)> {
    let axes = |(row, day)| match direction {
        TimetableDirection::Left | TimetableDirection::Right => (day, row),
        TimetableDirection::Up | TimetableDirection::Down => (row, day),
    };
    let (from, across) = axes(current);
    let forward = matches!(
        direction,
        TimetableDirection::Right | TimetableDirection::Down
    );
    occupied.into_iter().min_by_key(|&slot| {
        let (axis, orthogonal) = axes(slot);
        let cyclic = if forward {
            (axis <= from, axis)
        } else {
            (axis >= from, usize::MAX - axis)
        };
        (
            slot == current,
            orthogonal != across,
            cyclic,
            orthogonal.abs_diff(across),
            orthogonal,
        )
    })
}
