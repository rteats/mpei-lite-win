//! Native projections of the verified BARS snapshot. Report values are
//! displayed as supplied: no inferred weeks or recalculated attendance.
use super::{AcademicSnapshot, ActivityKind, Discipline, SummaryCell};
use std::cmp::Ordering;
use std::collections::BTreeMap;

const MAX_COLUMNS: usize = 120;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section {
    Disciplines,
    Weekly,
    Attendance,
    Controls,
}

impl Section {
    pub const ALL: [Self; 4] = [
        Self::Disciplines,
        Self::Weekly,
        Self::Attendance,
        Self::Controls,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            Self::Disciplines => "Дисциплины",
            Self::Weekly => "По неделям",
            Self::Attendance => "Посещаемость",
            Self::Controls => "Контрольные",
        }
    }
}

pub struct Report {
    pub columns: Vec<String>,
    pub rows: Vec<ReportRow>,
    pub weeks: Vec<ReportWeek>,
    pub selected_week: Option<u16>,
    pub notes: Vec<String>,
}

pub struct ReportRow {
    pub cells: Vec<String>,
    /// Stable across sorting, changed marks and selection of another week.
    pub key: String,
    /// Only linked if a discipline is unambiguous in the Main snapshot.
    pub discipline: Option<usize>,
    /// BARS styled the selected weekly mark; this is not change detection.
    pub emphasized: bool,
}

pub struct ReportWeek {
    pub number: u16,
    pub current: bool,
}

impl Report {
    pub fn sort_by_column(&mut self, column: usize, descending: bool) {
        if column >= self.columns.len() {
            return;
        }
        let is_week = self.columns[column] == "Неделя";
        self.rows.sort_by(|left, right| {
            let lhs = left.cells.get(column).map_or("", String::as_str);
            let rhs = right.cells.get(column).map_or("", String::as_str);
            // Empty data always follows actual values.
            let blank = lhs.trim().is_empty().cmp(&rhs.trim().is_empty());
            blank.then_with(|| {
                let order = compare_values(lhs, rhs, is_week);
                if descending { order.reverse() } else { order }
            })
        });
    }
}

fn compare_values(left: &str, right: &str, is_week: bool) -> Ordering {
    let numeric = |text: &str| {
        if is_week {
            first_unsigned(text).map(f64::from)
        } else {
            // BARS displays Russian decimal separators, percent suffixes,
            // and marks optionally followed by whitespace and a date.
            let part = text.split_whitespace().next()?.trim_end_matches('%');
            part.replace(',', ".")
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
        }
    };
    match (numeric(left), numeric(right)) {
        (Some(left), Some(right)) => left.total_cmp(&right),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => folded(left).cmp(&folded(right)),
    }
}

fn first_unsigned(text: &str) -> Option<u32> {
    text.split(|c: char| !c.is_ascii_digit())
        .find(|part| !part.is_empty())?
        .parse()
        .ok()
}

fn folded(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .replace('ё', "е")
}

fn key(parts: &[&str]) -> String {
    parts
        .iter()
        .map(|text| format!("{}:{text}", text.len()))
        .collect()
}

fn unique_keys(rows: &mut [ReportRow]) {
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for row in rows {
        let count = seen.entry(row.key.clone()).or_default();
        row.key.push_str(&format!("#{}", *count));
        *count += 1;
    }
}

fn discipline_key(discipline: &Discipline) -> String {
    key(&[
        &discipline.name,
        &discipline.assessment,
        &discipline.instructor,
    ])
}

fn discipline_index(snapshot: &AcademicSnapshot, name: &str) -> Option<usize> {
    let wanted = folded(name);
    let mut matching = snapshot
        .disciplines
        .iter()
        .enumerate()
        .filter(|(_, discipline)| folded(&discipline.name) == wanted);
    let (index, _) = matching.next()?;
    matching.next().is_none().then_some(index)
}

fn list(columns: &[&str], rows: Vec<ReportRow>) -> Report {
    Report {
        columns: columns.iter().map(|name| (*name).to_owned()).collect(),
        rows,
        weeks: Vec::new(),
        selected_week: None,
        notes: Vec::new(),
    }
}

pub fn overview(
    snapshot: &AcademicSnapshot,
    section: Section,
    selected_week: Option<u16>,
) -> Report {
    let mut result = match section {
        Section::Disciplines => disciplines(snapshot),
        Section::Weekly => summary(snapshot, true, selected_week),
        Section::Attendance => summary(snapshot, false, None),
        Section::Controls => controls(snapshot),
    };
    unique_keys(&mut result.rows);
    result
}

fn disciplines(snapshot: &AcademicSnapshot) -> Report {
    let rows = snapshot
        .disciplines
        .iter()
        .enumerate()
        .map(|(index, discipline)| {
            let latest = |kind| {
                discipline
                    .activities
                    .iter()
                    .rev()
                    .filter(|activity| activity.kind == kind)
                    .filter_map(|activity| activity.mark_and_date.as_deref())
                    .find(|value| !value.trim().is_empty())
                    .unwrap_or_default()
                    .to_owned()
            };
            ReportRow {
                cells: vec![
                    discipline.name.clone(),
                    discipline.assessment.clone(),
                    discipline.instructor.clone(),
                    latest(ActivityKind::CurrentScore),
                    latest(ActivityKind::FinalMark),
                ],
                key: discipline_key(discipline),
                discipline: Some(index),
                emphasized: false,
            }
        })
        .collect();
    list(
        &[
            "Дисциплина",
            "Аттестация",
            "Преподаватель",
            "Текущий балл",
            "Итог",
        ],
        rows,
    )
}

fn controls(snapshot: &AcademicSnapshot) -> Report {
    let mut rows = Vec::new();
    for (index, discipline) in snapshot.disciplines.iter().enumerate() {
        for activity in &discipline.activities {
            let Some(week) = activity
                .week
                .as_deref()
                .filter(|week| !week.trim().is_empty())
            else {
                continue;
            };
            // Android's CONTROL_ACTIVITY is a weighted assessment, not
            // the aggregate CONTROL_WEEK metric shown in discipline details.
            if activity.kind != ActivityKind::Assessment {
                continue;
            }
            rows.push(ReportRow {
                cells: vec![
                    discipline.name.clone(),
                    activity.name.clone(),
                    week.to_owned(),
                    activity.weight.clone().unwrap_or_default(),
                    activity.mark_and_date.clone().unwrap_or_default(),
                ],
                key: key(&[&discipline_key(discipline), &activity.name, week]),
                discipline: Some(index),
                emphasized: false,
            });
        }
    }
    rows.sort_by(|lhs, rhs| {
        first_unsigned(&lhs.cells[2])
            .unwrap_or(u32::MAX)
            .cmp(&first_unsigned(&rhs.cells[2]).unwrap_or(u32::MAX))
            .then_with(|| folded(&lhs.cells[0]).cmp(&folded(&rhs.cells[0])))
    });
    list(
        &[
            "Дисциплина",
            "Мероприятие",
            "Неделя",
            "Вес",
            "Оценка и дата",
        ],
        rows,
    )
}

#[derive(Clone, Copy)]
struct Placed<'a> {
    cell: &'a SummaryCell,
    through: usize,
}

type Aligned<'a> = Vec<Option<&'a SummaryCell>>;

fn responsive_heading(row: &[SummaryCell]) -> bool {
    (2..=3).contains(&row.len())
        && row[0].text.trim().is_empty()
        && row[1..].iter().any(|cell| cell.colspan >= 5)
}

fn align(source: &[Vec<SummaryCell>]) -> Vec<(&[SummaryCell], Aligned<'_>)> {
    let mut active = [None::<Placed<'_>>; MAX_COLUMNS];
    source
        .iter()
        .filter(|row| !responsive_heading(row))
        .enumerate()
        .map(|(index, row)| {
            for slot in &mut active {
                if slot.is_some_and(|placed| placed.through < index) {
                    *slot = None;
                }
            }
            let mut cursor = 0;
            for cell in row {
                let span = usize::from(cell.colspan.clamp(1, 64));
                while cursor + span <= MAX_COLUMNS
                    && active[cursor..cursor + span].iter().any(Option::is_some)
                {
                    cursor += 1;
                }
                if cursor + span > MAX_COLUMNS {
                    break;
                }
                let through = index.saturating_add(usize::from(cell.rowspan.clamp(1, 64)) - 1);
                active[cursor..cursor + span].fill(Some(Placed { cell, through }));
                cursor += span;
            }
            let width = active
                .iter()
                .rposition(Option::is_some)
                .map_or(0, |col| col + 1);
            let aligned = active[..width]
                .iter()
                .map(|slot| slot.map(|placed| placed.cell))
                .collect();
            (row.as_slice(), aligned)
        })
        .collect()
}

fn text<'a>(row: &Aligned<'a>, col: usize) -> &'a str {
    row.get(col)
        .and_then(|cell| *cell)
        .map_or("", |cell| cell.text.trim())
}

fn current(row: &Aligned<'_>, col: usize) -> bool {
    row.get(col)
        .and_then(|cell| *cell)
        .is_some_and(|cell| cell.current_week)
}

fn heading(row: &[SummaryCell]) -> bool {
    !row.is_empty()
        && (row.iter().all(|cell| cell.heading)
            || matches!(
                folded(&row[0].text).trim_end_matches(':'),
                "предмет"
                    | "дисциплина"
                    | "название"
                    | "название дисциплины"
                    | "наименование дисциплины"
                    | "наименование"
                    | "№"
            ))
}

fn explicit_empty(row: &[SummaryCell]) -> bool {
    matches!(row, [cell] if matches!(folded(&cell.text).trim_end_matches('.'),
        "нет данных" | "нет записей" | "нет данных за выбранный семестр"
            | "нет дисциплин в выбранном семестре"))
}

fn week_number(label: &str) -> Option<u16> {
    label
        .parse::<u16>()
        .ok()
        .filter(|week| (1..=54).contains(week))
}

fn summary(snapshot: &AcademicSnapshot, grades: bool, selected_week: Option<u16>) -> Report {
    let rows = align(if grades {
        &snapshot.summary.grades
    } else {
        &snapshot.summary.attendance
    });
    let missing = Vec::new();
    let top = rows.first().map_or(&missing, |(_, cells)| cells);
    let leaf = rows.get(1).map_or(&missing, |(_, cells)| cells);
    let contains = |row: &Aligned<'_>, labels: &str| {
        row.iter()
            .flatten()
            .any(|cell| folded(&cell.text).contains(labels))
    };
    // Match Android's formal two-level header shape without manufacturing
    // weeks in legacy/short summary tables. Use explicit HTML headings for
    // generic single- and multi-level reports as a conservative fallback.
    let formal_grade = grades
        && contains(top, "недел")
        && (1..leaf.len()).any(|col| week_number(text(leaf, col)).is_some());
    let formal_attendance = !grades
        && !leaf.is_empty()
        && contains(top, "по журналу")
        && contains(top, "по учебному плану");
    let header_count = if formal_grade || formal_attendance {
        2
    } else {
        rows.iter()
            .take_while(|(source, _)| heading(source))
            .count()
    };
    let top = if header_count >= 1 { top } else { &missing };
    let leaf = if header_count >= 2 { leaf } else { &missing };
    let width = rows.iter().map(|(_, cells)| cells.len()).max().unwrap_or(0);

    let week_columns: Vec<_> = (1..width)
        .filter_map(|index| {
            if !formal_grade || !folded(text(top, index)).contains("недел") {
                return None;
            }
            let number = week_number(text(leaf, index))?;
            Some((
                index,
                ReportWeek {
                    number,
                    current: current(top, index) || current(leaf, index),
                },
            ))
        })
        .collect();
    let active_week = week_columns
        .iter()
        .find(|(_, w)| Some(w.number) == selected_week)
        .or_else(|| week_columns.iter().find(|(_, w)| w.current))
        .or_else(|| week_columns.first());

    let columns: Vec<_> = (1..width)
        .filter(|index| !week_columns.iter().any(|(week, _)| week == index))
        .collect();
    let mut labels = vec!["Дисциплина".to_owned()];
    if let Some((_, week)) = active_week {
        labels.push(format!("Неделя {}", week.number));
    }
    for &index in &columns {
        let group = text(top, index);
        let lower = text(leaf, index);
        let label = match (group, lower) {
            ("", "") => format!("Столбец {index}"),
            ("", label) | (label, "") => label.to_owned(),
            (group, label) if !grades && group != label => format!("{group} · {label}"),
            (_, label) => label.to_owned(),
        };
        labels.push(label);
    }
    let report_rows = rows
        .iter()
        .skip(header_count)
        .filter_map(|(source, row)| {
            if heading(source) || explicit_empty(source) {
                return None;
            }
            let name = text(row, 0);
            if name.is_empty() {
                return None;
            }
            let mut cells = vec![name.to_owned()];
            let emphasized = active_week.is_some_and(|(index, _)| {
                cells.push(text(row, *index).to_owned());
                row.get(*index)
                    .and_then(|cell| *cell)
                    .is_some_and(|cell| cell.highlighted)
            });
            cells.extend(columns.iter().map(|&index| text(row, index).to_owned()));
            Some(ReportRow {
                cells,
                key: key(&[name]),
                discipline: discipline_index(snapshot, name),
                emphasized,
            })
        })
        .collect();
    Report {
        columns: labels,
        rows: report_rows,
        selected_week: active_week.map(|(_, week)| week.number),
        weeks: week_columns.into_iter().map(|(_, week)| week).collect(),
        notes: snapshot.summary.notes.clone(),
    }
}
