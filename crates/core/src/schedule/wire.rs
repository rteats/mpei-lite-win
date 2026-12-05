use super::{
    Lesson, ScheduleDay, ScheduleWeek, Target, TargetType, WeekStart, local_time,
    parse_calendar_date,
};
use serde::Deserialize;
use std::collections::BTreeMap;

pub(super) const SEARCH_LIMIT: usize = 1_000_000;
pub(super) const WEEK_LIMIT: usize = 4_000_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RemoteError {
    InvalidQuery,
    Unavailable,
    Http(u16),
    Oversized,
    InvalidPayload,
}

impl std::fmt::Display for RemoteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidQuery => f.write_str("invalid schedule request"),
            Self::Unavailable => f.write_str("schedule service unavailable"),
            Self::Http(code) => write!(f, "schedule service returned HTTP {code}"),
            Self::Oversized => f.write_str("schedule response exceeds the size limit"),
            Self::InvalidPayload => f.write_str("invalid schedule response"),
        }
    }
}

impl std::error::Error for RemoteError {}

#[derive(Deserialize)]
struct SearchItem {
    id: i64,
    label: String,
    description: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
}

pub fn parse_search(bytes: &[u8], requested: TargetType) -> Result<Vec<Target>, RemoteError> {
    if bytes.len() > SEARCH_LIMIT {
        return Err(RemoteError::Oversized);
    }
    let items: Vec<SearchItem> =
        serde_json::from_slice(bytes).map_err(|_| RemoteError::InvalidPayload)?;
    Ok(items
        .into_iter()
        .map(|item| Target {
            id: item.id,
            name: item.label.trim().into(),
            description: trimmed(item.description),
            kind: item
                .kind
                .as_deref()
                .and_then(TargetType::from_api_name)
                .unwrap_or(requested),
        })
        .filter(Target::usable)
        .collect())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Class {
    auditorium: Option<String>,
    begin_lesson: String,
    end_lesson: String,
    date: String,
    discipline: String,
    kind_of_work: Option<String>,
    lecturer: Option<String>,
    stream: Option<String>,
    group: Option<String>,
    sub_group: Option<String>,
}

fn trimmed(value: Option<String>) -> String {
    value.as_deref().unwrap_or_default().trim().into()
}

pub fn parse_week(
    bytes: &[u8],
    target: Target,
    week: WeekStart,
    fetched_at_ms: u64,
) -> Result<ScheduleWeek, RemoteError> {
    if bytes.len() > WEEK_LIMIT {
        return Err(RemoteError::Oversized);
    }
    if !target.usable() {
        return Err(RemoteError::InvalidQuery);
    }
    let classes: Vec<Class> =
        serde_json::from_slice(bytes).map_err(|_| RemoteError::InvalidPayload)?;
    let mut by_day: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for class in classes {
        let date = parse_calendar_date(&class.date, b'.').ok_or(RemoteError::InvalidPayload)?;
        if date < week.date() || date > week.sunday() {
            continue;
        }
        let start = local_time(&class.begin_lesson).ok_or(RemoteError::InvalidPayload)?;
        let end = local_time(&class.end_lesson).ok_or(RemoteError::InvalidPayload)?;
        let mut groups = Vec::new();
        for group in [class.stream, class.group, class.sub_group] {
            let group = trimmed(group);
            if !group.is_empty() && !groups.contains(&group) {
                groups.push(group);
            }
        }
        let name = class.discipline.trim().to_owned();
        if name.is_empty() {
            return Err(RemoteError::InvalidPayload);
        }
        by_day.entry(date).or_default().push(Lesson {
            name,
            kind: trimmed(class.kind_of_work),
            start: format!("{:02}:{:02}", start.hour(), start.minute()),
            end: format!("{:02}:{:02}", end.hour(), end.minute()),
            room: trimmed(class.auditorium),
            lecturer: trimmed(class.lecturer),
            groups,
        });
    }
    let days = week
        .dates()
        .map(|date| {
            let mut lessons = by_day.remove(&date).unwrap_or_default();
            lessons.sort_by(|a, b| (&a.start, &a.name).cmp(&(&b.start, &b.name)));
            ScheduleDay { date, lessons }
        })
        .collect();
    Ok(ScheduleWeek {
        target,
        week,
        days,
        fetched_at_ms,
    })
}
