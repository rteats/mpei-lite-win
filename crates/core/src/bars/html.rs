use super::{Failure, Form, Page, now_ms, student_id, trusted};
use reqwest::Url;
use scraper::{ElementRef, Html, Selector};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Serialize, Deserialize)]
pub struct AcademicSnapshot {
    pub(crate) student: String,
    pub fetched_at_ms: u64,
    pub name: String,
    pub group: String,
    pub semester: String,
    pub profile: Vec<ProfileDetail>,
    pub disciplines: Vec<Discipline>,
    pub summary: Summary,
}

impl AcademicSnapshot {
    pub fn fetched_moscow(&self) -> String {
        time::OffsetDateTime::from_unix_timestamp((self.fetched_at_ms / 1000) as i64)
            .map(|instant| {
                let local = instant.to_offset(time::UtcOffset::from_hms(3, 0, 0).unwrap());
                format!(
                    "{} {:02}:{:02} МСК",
                    local.date(),
                    local.hour(),
                    local.minute()
                )
            })
            .unwrap_or_default()
    }

    pub fn same_student(&self, other: &Self) -> bool {
        self.student == other.student
    }

    pub fn valid(&self) -> bool {
        super::valid_id(&self.student)
            && self.fetched_at_ms > 0
            && self.fetched_at_ms <= now_ms()
            && !self.disciplines.is_empty()
            && self
                .disciplines
                .iter()
                .all(|d| !d.name.is_empty() && !d.activities.is_empty())
            && self.summary.grades.len() >= 2
            && self.summary.attendance.len() >= 2
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Discipline {
    pub name: String,
    pub instructor: String,
    pub assessment: String,
    pub activities: Vec<Activity>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ProfileDetail {
    pub label: String,
    pub value: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActivityKind {
    #[default]
    Other,
    Assessment,
    CurrentScore,
    ControlWeek,
    IntermediateMark,
    FinalMark,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Activity {
    #[serde(default)]
    pub kind: ActivityKind,
    pub name: String,
    pub weight: Option<String>,
    pub week: Option<String>,
    pub mark_and_date: Option<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Summary {
    pub grades: Vec<Vec<SummaryCell>>,
    pub attendance: Vec<Vec<SummaryCell>>,
    pub notes: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SummaryCell {
    pub text: String,
    pub colspan: u16,
    pub rowspan: u16,
    pub current_week: bool,
    pub highlighted: bool,
}

fn select(css: &str) -> Selector {
    Selector::parse(css).unwrap()
}

pub(super) fn form(page: &Page, field: &str) -> Result<Option<Form>, Failure> {
    let doc = Html::parse_document(&page.body);
    let controls = select("input[name]");
    let forms = select("form");
    let mut matching = doc.select(&forms).filter(|form| {
        form.select(&controls)
            .any(|e| e.attr("name") == Some(field))
    });
    let Some(form) = matching.next() else {
        return Ok(None);
    };
    if matching.next().is_some()
        || !form
            .attr("method")
            .is_some_and(|m| m.eq_ignore_ascii_case("post"))
    {
        return Err(Failure::UnexpectedResponse);
    }
    let raw = form.attr("action").unwrap_or_default().trim();
    let action = if raw.is_empty() {
        page.url.clone()
    } else {
        page.url.join(raw).map_err(|_| Failure::UntrustedRoute)?
    };
    if !trusted(&action)
        || !(action.path() == "/bars_web/" || action.path().starts_with("/bars_web/Auth/"))
    {
        return Err(Failure::UntrustedRoute);
    }
    let hidden = form
        .select(&controls)
        .filter(|e| {
            e.attr("type")
                .is_some_and(|t| t.eq_ignore_ascii_case("hidden"))
                && e.attr("disabled").is_none()
        })
        .filter_map(|input| {
            Some((
                input.attr("name")?.to_owned(),
                input.attr("value").unwrap_or_default().to_owned(),
            ))
        })
        .collect::<Vec<_>>();
    if hidden.len() > 128 || hidden.iter().any(|(k, v)| k.len() > 128 || v.len() > 8192) {
        return Err(Failure::Oversize);
    }
    Ok(Some(Form { action, hidden }))
}

pub(super) fn links(page: &Page) -> Vec<Url> {
    Html::parse_document(&page.body)
        .select(&select("a[href]"))
        .filter_map(|a| page.url.join(a.attr("href")?).ok())
        .collect()
}

pub(super) fn scoped_ids(page: &Page, paths: &[&str]) -> Result<BTreeSet<String>, Failure> {
    links(page)
        .iter()
        .filter(|url| trusted(url) && paths.contains(&url.path()))
        .map(student_id)
        .filter_map(Result::transpose)
        .collect()
}

fn clean(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn text(element: ElementRef<'_>) -> String {
    clean(&element.text().collect::<String>())
}
fn as_value(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_owned())
}

fn activity(columns: Vec<String>) -> Result<Activity, Failure> {
    let [name, rest @ ..] = columns.as_slice() else {
        return Err(Failure::MalformedRecords);
    };
    if name.is_empty() {
        return Err(Failure::MalformedRecords);
    }
    let (name, weight, week, mark) = match rest {
        [weight, week, mark] => {
            let suffix = "(критерии)";
            let title = if name.to_lowercase().ends_with(suffix) {
                name[..name.len() - suffix.len()].trim_end()
            } else {
                name
            };
            (title, as_value(weight), as_value(week), as_value(mark))
        }
        [week, mark] if name.starts_with("Контрольная неделя") => {
            (name.as_str(), None, as_value(week), as_value(mark))
        }
        [mark] => (name.as_str(), None, None, as_value(mark)),
        _ => return Err(Failure::MalformedRecords),
    };
    let kind = if weight.is_some() || columns.len() == 4 {
        ActivityKind::Assessment
    } else if name.starts_with("Балл текущего") {
        ActivityKind::CurrentScore
    } else if name.starts_with("Контрольная неделя") {
        ActivityKind::ControlWeek
    } else if name.starts_with("Промежуточная") {
        ActivityKind::IntermediateMark
    } else if name.starts_with("Итоговая") {
        ActivityKind::FinalMark
    } else {
        ActivityKind::Other
    };
    Ok(Activity {
        kind,
        name: name.to_owned(),
        weight,
        week,
        mark_and_date: mark,
    })
}

pub(super) fn marks(html: &str, student: String) -> Result<AcademicSnapshot, Failure> {
    let doc = Html::parse_document(html);
    let mut containers = doc
        .select(&select("#div-Student_SemesterSheet__Mark"))
        .collect::<Vec<_>>();
    if containers.len() != 1 {
        return Err(Failure::MalformedRecords);
    }
    let container = containers.pop().unwrap();
    let title_selection = select("#div-FormHeader .row .col-sm, #div-FormHeader .form-row .col-sm");
    let mut identity = doc
        .select(&title_selection)
        .next()
        .into_iter()
        .flat_map(|node| node.child_elements().map(text))
        .filter(|s| !s.is_empty());
    let first = identity.next().unwrap_or_default();
    let (name, group) = first
        .strip_suffix(')')
        .and_then(|v| v.rsplit_once('('))
        .map_or_else(
            || (first.clone(), identity.next().unwrap_or_default()),
            |(name, group)| (name.trim().to_owned(), group.trim().to_owned()),
        );
    let semester = doc
        .select(&select(
            ".filter-option-inner-inner, #ddl_StudyFilterSemester option[selected]",
        ))
        .map(text)
        .find(|s| !s.is_empty())
        .unwrap_or_default();
    let mut disciplines = Vec::new();
    let rows = select("tr:not(.collapse)");
    let cells = select("td");
    for block in container.select(&select("div.collapse[id^=s_ss_]")) {
        let heading = block
            .prev_siblings()
            .find_map(ElementRef::wrap)
            .map(text)
            .ok_or(Failure::MalformedRecords)?;
        let parts: Vec<_> = heading
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if parts.is_empty() {
            return Err(Failure::MalformedRecords);
        }
        let assessment = parts.iter().rposition(|part| {
            let part = part.to_lowercase();
            ["экзамен", "зачет", "зачёт", "аттестаци", "дифференц"]
                .iter()
                .any(|needle| part.contains(needle))
        });
        let (name, instructor, assessment) = match assessment {
            Some(i) if i > 1 => (parts[..i - 1].join(", "), parts[i - 1], parts[i]),
            Some(1) => (parts[0].to_owned(), "", parts[1]),
            _ if parts.len() >= 4 => (
                parts[..parts.len() - 3].join(", "),
                parts[parts.len() - 3],
                parts[parts.len() - 2],
            ),
            _ => (
                parts[0].to_owned(),
                parts.get(1).copied().unwrap_or(""),
                parts.get(2).copied().unwrap_or(""),
            ),
        };
        let mut activities = Vec::new();
        for row in block.select(&rows) {
            let columns: Vec<_> = row.select(&cells).map(text).collect();
            if !columns.is_empty() {
                activities.push(activity(columns)?);
            }
        }
        if activities.is_empty() {
            return Err(Failure::MalformedRecords);
        }
        disciplines.push(Discipline {
            name,
            instructor: instructor.to_owned(),
            assessment: assessment.to_owned(),
            activities,
        });
    }
    if disciplines.is_empty() {
        return Err(Failure::MalformedRecords);
    }
    let profile = profile(&doc);
    Ok(AcademicSnapshot {
        student,
        fetched_at_ms: now_ms(),
        name,
        group,
        semester,
        profile,
        disciplines,
        summary: Summary::default(),
    })
}

fn profile(doc: &Html) -> Vec<ProfileDetail> {
    let sections = select(
        "#div-FormHeader, #div-StudentInfo, #div-Student_Info, .student-info, .student-profile",
    );
    let rows = select("tr");
    let cells = select("th, td");
    let labels = select("dt, label");
    let mut details: Vec<ProfileDetail> = Vec::new();
    let mut add = |label: String, value: String| {
        let label = label.trim_end_matches(':').trim().to_owned();
        if [
            "институт",
            "факультет",
            "курс",
            "форма обучения",
            "направление",
            "специальность",
            "профиль",
            "кафедра",
            "статус",
            "уровень образования",
            "номер зачетной книжки",
            "зачетная книжка",
            "группа",
            "семестр",
        ]
        .contains(&label.to_lowercase().replace('ё', "е").as_str())
            && !value.is_empty()
            && value.chars().count() <= 140
            && details.len() < 18
            && details.iter().all(|detail| detail.label != label)
        {
            details.push(ProfileDetail { label, value });
        }
    };
    for section in doc.select(&sections) {
        for row in section.select(&rows) {
            let pair = row.select(&cells).map(text).collect::<Vec<_>>();
            if let [label, value] = pair.as_slice() {
                add(label.clone(), value.clone());
            }
        }
        for label in section.select(&labels) {
            if let Some(value) = label.next_siblings().find_map(ElementRef::wrap)
                && ((label.value().name() == "dt" && value.value().name() == "dd")
                    || (label.value().name() == "label"
                        && !matches!(value.value().name(), "input" | "select" | "textarea")))
            {
                add(text(label), text(value));
            }
        }
    }
    details
}

fn summary_cell(element: ElementRef<'_>, highlight: &Selector) -> SummaryCell {
    let span = |kind| {
        element
            .attr(kind)
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(1)
            .clamp(1, 200)
    };
    let responsive = |el: ElementRef<'_>| {
        let mut classes = el.value().classes();
        let hidden = classes.clone().any(|c| c == "d-sm-none");
        hidden && classes.any(|c| c == "d-inline")
    };
    let cell_text = element
        .descendants()
        .filter_map(|node| {
            let text = node.value().as_text()?;
            (!node
                .ancestors()
                .take_while(|ancestor| ancestor.id() != element.id())
                .filter_map(ElementRef::wrap)
                .any(responsive))
            .then_some::<&str>(text)
        })
        .collect::<String>();
    SummaryCell {
        text: clean(&cell_text),
        colspan: span("colspan"),
        rowspan: span("rowspan"),
        current_week: element
            .value()
            .classes()
            .any(|class| class == "summary-td-current-week"),
        highlighted: element.select(highlight).next().is_some(),
    }
}

pub(super) fn summary(html: &str, semester: &str) -> Result<Summary, Failure> {
    let doc = Html::parse_document(html);
    let summary_semester = doc
        .select(&select("#div-Summary .filter-option-inner-inner"))
        .map(text)
        .next();
    if summary_semester.is_some_and(|s| !s.is_empty() && !semester.is_empty() && s != semester) {
        return Err(Failure::MalformedRecords);
    }
    let read = |id: &str| {
        let selector = select(id);
        let mut tables = doc.select(&selector);
        let table = tables.next().ok_or(Failure::MalformedRecords)?;
        if tables.next().is_some() {
            return Err(Failure::MalformedRecords);
        }
        let cells = select("td, th");
        let highlight = select(".text-danger, .text-success, .badge");
        let rows: Vec<Vec<SummaryCell>> = table
            .select(&select("tr:not(.summary-header-min)"))
            .map(|r| {
                r.select(&cells)
                    .map(|cell| summary_cell(cell, &highlight))
                    .collect::<Vec<_>>()
            })
            .filter(|r| r.iter().any(|s| !s.text.is_empty()))
            .collect();
        if rows.len() < 2 {
            return Err(Failure::MalformedRecords);
        }
        Ok(rows)
    };
    Ok(Summary {
        grades: read("#tableMarkSummary")?,
        attendance: read("#tableSkipSummary")?,
        notes: doc.select(&select("#div-Student_SemesterSheet__MarkSummary .small, #div-Student_SemesterSheet__MarkSummary small, #div-AttendanceSheet_Student__SkipSummary .small"))
            .map(text).filter(|note| !note.is_empty() && note.len() < 1000).take(100).collect(),
    })
}
