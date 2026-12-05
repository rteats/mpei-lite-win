//! Grade changes are scoped to one verified student and semester. The last
//! accepted academic snapshot doubles as the comparison baseline.
use super::{AcademicSnapshot, Activity, ActivityKind, Discipline, html::semester_key};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// A change remains pending until its exact observation is acknowledged.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GradeChange {
    pub discipline_name: String,
    pub activity_name: String,
    pub activity_kind: ActivityKind,
    pub before: Option<String>,
    pub after: String,
    pub week: Option<String>,
    // A delayed acknowledgement must not match another student's observation
    // or a newer correction to the same activity.
    student: String,
    semester: String,
    revision: u64,
}

impl GradeChange {
    pub fn is_new(&self) -> bool {
        self.before.is_none()
    }
}

/// Persisted with the snapshot, in the same protected atomic replacement.
/// A missing tracker in an older record establishes a baseline without alerts.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct GradeChangeTracker {
    initialized: bool,
    revision: u64,
    pending: Vec<GradeChange>,
}

impl GradeChangeTracker {
    pub fn pending(&self) -> &[GradeChange] {
        &self.pending
    }

    pub fn observe(&mut self, previous: Option<&AcademicSnapshot>, current: &AcademicSnapshot) {
        let semester = semester_key(&current.semester);
        let baseline = previous.filter(|old| {
            current.same_student(old)
                && semester.is_some()
                && semester == semester_key(&old.semester)
        });
        let Some((old, semester)) = baseline.zip(semester).filter(|_| self.initialized) else {
            self.initialized = true;
            self.pending.clear();
            return;
        };
        let prior: BTreeMap<_, _> = old.disciplines.iter().map(|d| (d.name.trim(), d)).collect();
        for next in &current.disciplines {
            let Some(before) = prior.get(next.name.trim()) else {
                continue;
            };
            for (activity, was, grade) in discipline_changes(before, next) {
                self.revision = self.revision.saturating_add(1);
                self.pending.push(GradeChange {
                    discipline_name: next.name.clone(),
                    activity_name: if activity.name.trim().is_empty() {
                        if activity.kind == ActivityKind::FinalMark {
                            "Итог".into()
                        } else {
                            "Контрольное мероприятие".into()
                        }
                    } else {
                        activity.name.clone()
                    },
                    activity_kind: activity.kind,
                    before: was,
                    after: grade,
                    week: activity.week.clone(),
                    student: current.student.clone(),
                    semester: semester.clone(),
                    revision: self.revision,
                });
            }
        }
    }

    pub fn acknowledge(&mut self, reviewed: &[GradeChange]) -> bool {
        let reviewed: BTreeMap<_, _> = reviewed.iter().map(|c| (c.revision, c)).collect();
        let before = self.pending.len();
        self.pending
            .retain(|c| reviewed.get(&c.revision).is_none_or(|old| *old != c));
        before != self.pending.len()
    }

    pub fn valid_for(&self, snapshot: &AcademicSnapshot) -> bool {
        if self.pending.is_empty() {
            return true;
        }
        let semester = semester_key(&snapshot.semester);
        let mut revisions = BTreeSet::new();
        self.initialized
            && semester.is_some()
            && self.pending.iter().all(|change| {
                change.student == snapshot.student
                    && Some(change.semester.as_str()) == semester.as_deref()
                    && change.revision > 0
                    && change.revision <= self.revision
                    && revisions.insert(change.revision)
                    && kind_key(change.activity_kind).is_some()
                    && !change.after.trim().is_empty()
            })
    }
}

pub fn grade_changes_caption(changes: &[GradeChange]) -> String {
    let created = changes.iter().filter(|change| change.is_new()).count();
    match (created, changes.len() - created) {
        (0, 0) => String::new(),
        (1, 0) => "Новая оценка".into(),
        (0, 1) => "Оценка изменена".into(),
        (0, corrected) => format!("Изменено оценок: {corrected}"),
        (created, 0) => format!("Новых оценок: {created}"),
        (created, corrected) => format!("Новых: {created} · исправлено: {corrected}"),
    }
}

fn kind_key(kind: ActivityKind) -> Option<u8> {
    match kind {
        ActivityKind::Assessment => Some(1),
        ActivityKind::FinalMark => Some(2),
        ActivityKind::IntermediateMark => Some(3),
        _ => None,
    }
}

type Key<'a> = (u8, &'a str, &'a str);
type Marks<'a> = BTreeMap<Key<'a>, Vec<(usize, &'a Activity, Option<String>)>>;

fn grades(discipline: &Discipline) -> Marks<'_> {
    let mut groups = Marks::new();
    for (index, row) in discipline.activities.iter().enumerate() {
        let Some(kind) = kind_key(row.kind) else {
            continue;
        };
        let key = (
            kind,
            row.name.trim(),
            row.week.as_deref().unwrap_or("").trim(),
        );
        let fingerprint = row.mark_and_date.as_deref().and_then(grade_fingerprint);
        groups
            .entry(key)
            .or_default()
            .push((index, row, fingerprint));
    }
    groups
}

fn grade_fingerprint(value: &str) -> Option<String> {
    let value = value.trim();
    let value = value
        .strip_suffix(')')
        .and_then(|v| v.rsplit_once('('))
        .filter(|(_, suffix)| is_date(suffix))
        .map_or(value, |(mark, _)| mark.trim_end());
    let value = value
        .rsplit_once(char::is_whitespace)
        .or_else(|| value.rsplit_once('/'))
        .filter(|(mark, suffix)| !mark.trim().is_empty() && is_date(suffix))
        .map_or(value, |(mark, _)| mark.trim_end_matches([' ', '\t', '/']));
    if value.is_empty()
        || value
            .chars()
            .all(|c| matches!(c, '-' | '–' | '—') || c.is_whitespace())
    {
        return None;
    }
    Some(
        value
            .replace(',', ".")
            .split(|c: char| c.is_whitespace() || c == '(' || c == '/')
            .filter_map(|token| token.parse::<f32>().ok())
            .find(|value| value.is_finite())
            .map_or_else(|| value.to_owned(), |value| value.to_string()),
    )
}

fn is_date(value: &str) -> bool {
    let mut parts = value.trim().split(['.', '/']);
    let within = |part: Option<&str>, max| {
        part.is_some_and(|p| p.len() <= 2 && p.parse::<u8>().is_ok_and(|n| (1..=max).contains(&n)))
    };
    within(parts.next(), 31)
        && within(parts.next(), 12)
        && parts.next().is_none_or(|year| {
            matches!(year.len(), 2 | 4) && year.bytes().all(|b| b.is_ascii_digit())
        })
        && parts.next().is_none()
}

fn discipline_changes<'a>(
    previous: &Discipline,
    current: &'a Discipline,
) -> Vec<(&'a Activity, Option<String>, String)> {
    let mut old = grades(previous);
    let mut changes = Vec::new();
    for (key, rows) in grades(current) {
        let mut previous_counts = BTreeMap::<Option<String>, usize>::new();
        for (_, _, mark) in old.remove(&key).unwrap_or_default() {
            *previous_counts.entry(mark).or_default() += 1;
        }
        let mut unmatched = Vec::new();
        // Cancel equal marks before pairing the remainder. Identical name,
        // kind and week give no stable identifier, so occurrence order alone
        // would falsely report changes if such rows are reordered.
        for (index, activity, mark) in rows {
            if let Some(count) = previous_counts.get_mut(&mark).filter(|count| **count > 0) {
                *count -= 1;
            } else if let Some(mark) = mark {
                unmatched.push((index, activity, mark));
            }
        }
        unmatched.sort_by(|left, right| left.2.cmp(&right.2).then(left.0.cmp(&right.0)));
        let mut was = previous_counts
            .into_iter()
            .rev()
            .flat_map(|(mark, count)| std::iter::repeat_n(mark, count)); // known marks before empty slots
        for (index, activity, mark) in unmatched {
            changes.push((index, activity, was.next().flatten(), mark));
        }
    }
    changes.sort_by_key(|(index, ..)| *index);
    changes
        .into_iter()
        .map(|(_, activity, old, mark)| (activity, old, mark))
        .collect()
}
