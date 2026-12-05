use super::diagnostics::{ExtractionProblem as Issue, ExtractionShape, SemesterCheck};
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

    pub fn same_semester(&self, other: &Self) -> bool {
        semester_key(&self.semester).is_some_and(|key| semester_key(&other.semester) == Some(key))
    }

    pub fn valid(&self) -> bool {
        super::valid_id(&self.student)
            && self.fetched_at_ms > 0
            && self.fetched_at_ms <= now_ms()
            && semester_key(&self.semester).is_some()
            && self
                .summary
                .semester
                .as_ref()
                .is_none_or(|semester| semester_key(semester) == semester_key(&self.semester))
            && (!self.disciplines.is_empty()
                || (confirmed_empty_rows(&self.summary.grades)
                    && confirmed_empty_rows(&self.summary.attendance)))
            && self
                .disciplines
                .iter()
                .all(|d| !d.name.is_empty() && !d.activities.is_empty())
            && complete_report_rows(&self.summary.grades)
            && complete_report_rows(&self.summary.attendance)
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
    // Older, protected draft snapshots did not carry the separate selector.
    #[serde(default)]
    pub semester: Option<String>,
    pub grades: Vec<Vec<SummaryCell>>,
    pub attendance: Vec<Vec<SummaryCell>>,
    pub notes: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SummaryCell {
    pub text: String,
    #[serde(default)]
    pub heading: bool,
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

pub(super) fn semester_key(value: &str) -> Option<String> {
    let value = clean(value).to_lowercase().replace(['–', '—'], "-");
    let concrete = !value.is_empty()
        && value.len() <= 160
        && value.split(|c: char| !c.is_ascii_digit()).any(|part| {
            part.len() == 4
                && part
                    .parse::<u16>()
                    .is_ok_and(|year| (1900..=2199).contains(&year))
        })
        && !["выберите", "загрузка", "не выбран", "все семестры"]
            .iter()
            .any(|placeholder| value.contains(placeholder));
    concrete.then(|| {
        value
            .replace(" /", "/")
            .replace("/ ", "/")
            .replace(" -", "-")
            .replace("- ", "-")
    })
}

fn count(value: usize) -> u8 {
    u8::try_from(value).unwrap_or(u8::MAX)
}

fn semester(doc: &Html, summary: bool, shape: &mut ExtractionShape) -> Result<String, Issue> {
    let selector = if summary {
        "#div-Summary #ddl_StudyFilterSemester"
    } else {
        "#ddl_StudyFilterSemester"
    };
    let selectors: Vec<_> = doc.select(&select(selector)).collect();
    let options: Vec<_> = selectors
        .iter()
        .flat_map(|node| {
            node.select(&select("option[selected]:not([disabled])"))
                .map(text)
                .collect::<Vec<_>>()
        })
        .collect();
    let widgets = if summary {
        "#div-Summary [data-id='ddl_StudyFilterSemester'] .filter-option-inner-inner"
    } else {
        "[data-id='ddl_StudyFilterSemester'] .filter-option-inner-inner"
    };
    let label = select(".filter-option-inner-inner");
    let mut labels: Vec<_> = doc.select(&select(widgets)).map(text).collect();
    if labels.is_empty()
        && let [owner] = selectors.as_slice()
        && let Some(wrapper) = owner
            .ancestors()
            .filter_map(ElementRef::wrap)
            .find(|el| el.value().classes().any(|c| c == "bootstrap-select"))
    {
        labels = wrapper.select(&label).map(text).collect();
    }
    if labels.is_empty() {
        let fallback: Vec<_> = doc
            .select(&select(if summary {
                "#div-Summary .filter-option-inner-inner"
            } else {
                ".filter-option-inner-inner"
            }))
            .map(text)
            .collect();
        // An unscoped label is only credible if no other widget competes.
        if summary || fallback.len() == 1 || selectors.is_empty() {
            labels = fallback;
        }
    }
    shape.semester_selectors = count(selectors.len());
    shape.selected_options = count(options.len());
    shape.semester_labels = count(labels.len());
    let keys: BTreeSet<_> = options
        .iter()
        .chain(&labels)
        .filter_map(|value| semester_key(value))
        .collect();
    let observed = match (selectors.len(), options.len(), keys.len()) {
        (a, b, _) if a > 1 || b > 1 => SemesterCheck::Conflict,
        (_, _, 0) if labels.is_empty() && options.is_empty() => SemesterCheck::Missing,
        (_, _, 0) => SemesterCheck::NotConcrete,
        (_, _, 1) => match (
            labels.iter().any(|v| semester_key(v).is_some()),
            options.iter().any(|v| semester_key(v).is_some()),
        ) {
            (true, true) => SemesterCheck::Agree,
            (true, false) => SemesterCheck::Label,
            (false, true) => SemesterCheck::SelectedOption,
            _ => unreachable!(),
        },
        _ => SemesterCheck::Conflict,
    };
    shape.semester = observed;
    match observed {
        SemesterCheck::Missing => Err(Issue::SemesterMissing),
        SemesterCheck::NotConcrete => Err(Issue::SemesterNotConcrete),
        SemesterCheck::Conflict => Err(Issue::SemesterConflict),
        _ => Ok(labels
            .into_iter()
            .chain(options)
            .find(|v| semester_key(v).is_some())
            .unwrap()),
    }
}

fn explicit_empty(value: &str) -> bool {
    matches!(
        clean(value).to_lowercase().trim_end_matches('.'),
        "нет данных"
            | "нет записей"
            | "нет данных за выбранный семестр"
            | "нет дисциплин в выбранном семестре"
    )
}

fn empty_report_row(row: &[SummaryCell]) -> bool {
    matches!(row, [cell] if !cell.heading && cell.colspan >= 2 && explicit_empty(&cell.text))
}

fn confirmed_empty_rows(rows: &[Vec<SummaryCell>]) -> bool {
    rows.last().is_some_and(|last| empty_report_row(last))
}

fn heading_label(value: &str) -> bool {
    matches!(
        value.to_lowercase().trim_end_matches(':'),
        "предмет"
            | "дисциплина"
            | "название"
            | "название дисциплины"
            | "наименование дисциплины"
            | "наименование"
            | "№"
    )
}

fn plausible_report_row(row: &[SummaryCell]) -> bool {
    row.len() >= 2
        && !row[0].text.trim().is_empty()
        && !heading_label(&row[0].text)
        && row.iter().any(|cell| !cell.heading)
}

fn complete_report_rows(rows: &[Vec<SummaryCell>]) -> bool {
    let Some((header, body)) = rows.split_first() else {
        return false;
    };
    if header.iter().all(|cell| cell.text.trim().is_empty()) {
        return false;
    }
    match body.last() {
        Some(last) if empty_report_row(last) => body[..body.len() - 1]
            .iter()
            .all(|row| !empty_report_row(row) && !plausible_report_row(row)),
        _ => {
            body.iter().any(|row| plausible_report_row(row))
                && !body.iter().any(|row| empty_report_row(row))
        }
    }
}

fn activity(columns: Vec<String>, span: bool) -> Option<Activity> {
    let name = columns.first()?.trim();
    if name.is_empty() {
        return None;
    }
    let semantic = if name.starts_with("Балл текущего") {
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
    // A one-cell banner or a loading row is not a named activity. A known
    // score row can legitimately exist before a grade is posted.
    if semantic == ActivityKind::Other
        && (columns.len() == 1
            || heading_label(name)
            || (span && columns[1..].iter().all(String::is_empty)))
    {
        return None;
    }
    let col = |i| columns.get(i).and_then(|v: &String| as_value(v));
    let (kind, title, weight, week, mark) = if semantic == ActivityKind::Other && columns.len() == 4
    {
        let suffix = "(критерии)";
        let title = if name.to_lowercase().ends_with(suffix) {
            name[..name.len() - suffix.len()].trim_end()
        } else {
            name
        };
        (ActivityKind::Assessment, title, col(1), col(2), col(3))
    } else if semantic == ActivityKind::ControlWeek {
        (semantic, name, None, col(1), col(2))
    } else {
        (semantic, name, None, None, col(1))
    };
    (!title.is_empty()).then(|| Activity {
        kind,
        name: title.to_owned(),
        weight,
        week,
        mark_and_date: mark,
    })
}

fn direct_text(element: ElementRef<'_>) -> String {
    clean(
        &element
            .descendants()
            .filter_map(|node| {
                let value = node.value().as_text()?;
                (!node
                    .ancestors()
                    .take_while(|ancestor| ancestor.id() != element.id())
                    .filter_map(ElementRef::wrap)
                    .any(|ancestor| {
                        matches!(
                            ancestor.value().name(),
                            "table" | "script" | "style" | "template"
                        ) || ancestor
                            .value()
                            .classes()
                            .any(|class| class == "collapse" || class == "d-none")
                    }))
                .then_some::<&str>(value)
            })
            .collect::<String>(),
    )
}

fn cells(row: ElementRef<'_>) -> impl Iterator<Item = ElementRef<'_>> {
    row.child_elements()
        .filter(|el| matches!(el.value().name(), "td" | "th"))
}

fn discipline_blocks(container: ElementRef<'_>) -> Vec<ElementRef<'_>> {
    // The pinned native parser knows s_ss_*; the rendered Android extractor
    // also accepts direct collapsed blocks (not every nested collapse is a subject).
    let exact = select("div.collapse[id^=s_ss_]");
    let table = select("table");
    let collapse = select(".collapse");
    container
        .select(&collapse)
        .filter(|block| {
            !block
                .ancestors()
                .skip(1)
                .take_while(|a| a.id() != container.id())
                .filter_map(ElementRef::wrap)
                .any(|a| a.value().classes().any(|class| class == "collapse"))
                && (exact.matches(block)
                    || (block
                        .parent()
                        .is_some_and(|parent| parent.id() == container.id())
                        && block.select(&table).next().is_some()))
        })
        .collect()
}

fn activities(block: ElementRef<'_>, shape: &mut ExtractionShape) -> Vec<Activity> {
    let collapse = select(".collapse");
    let has_table = select("table");
    let mut found = Vec::new();
    for row in block.select(&select("tr")) {
        let raw: Vec<_> = cells(row).collect();
        let ancestors: Vec<_> = row
            .ancestors()
            .take_while(|a| a.id() != block.id())
            .filter_map(ElementRef::wrap)
            .collect();
        if ancestors.iter().any(|a| a.value().name() == "tr") {
            shape.nested_rows = shape.nested_rows.saturating_add(1);
        }
        let non_data = collapse.matches(&row)
            || ancestors.iter().any(|a| {
                collapse.matches(a)
                    || a.value().name() == "thead"
                    || (a.value().name() == "tr" && {
                        let mut outer = cells(*a);
                        outer.next().is_some_and(|first| {
                            !direct_text(first).is_empty() || outer.next().is_some()
                        })
                    })
            });
        let data: Vec<_> = raw
            .iter()
            .copied()
            .filter(|c| c.value().name() == "td")
            .collect();
        if non_data || data.is_empty() {
            shape.ignored_rows = shape.ignored_rows.saturating_add(1);
            continue;
        }
        let width = data.len().min(5) - 1;
        shape.activity_widths[width] = shape.activity_widths[width].saturating_add(1);
        let span = raw.iter().any(|cell| {
            cell.attr("colspan")
                .and_then(|v| v.parse::<u16>().ok())
                .is_some_and(|v| v > 1)
        });
        if span {
            shape.spanned_rows = shape.spanned_rows.saturating_add(1);
        }
        if data.len() == 1
            && data[0].select(&has_table).next().is_some()
            && direct_text(data[0]).is_empty()
        {
            shape.ignored_rows = shape.ignored_rows.saturating_add(1);
            continue;
        }
        if let Some(activity) = activity(data.into_iter().map(direct_text).collect(), span) {
            found.push(activity);
        } else {
            shape.ignored_rows = shape.ignored_rows.saturating_add(1);
        }
    }
    found
}

pub(super) fn marks(html: &str, student: String) -> Result<AcademicSnapshot, Failure> {
    marks_observed(html, student, &mut ExtractionShape::default())
        .map_err(|_| Failure::MalformedRecords)
}

pub(super) fn marks_observed(
    html: &str,
    student: String,
    shape: &mut ExtractionShape,
) -> Result<AcademicSnapshot, Issue> {
    let doc = Html::parse_document(html);
    let containers: Vec<_> = doc
        .select(&select("#div-Student_SemesterSheet__Mark"))
        .collect();
    shape.marks_containers = count(containers.len());
    let semester = semester(&doc, false, shape);
    let container = match containers.as_slice() {
        [] => return Err(Issue::MarksContainerMissing),
        [yes] => *yes,
        _ => return Err(Issue::MarksContainerAmbiguous),
    };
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
    let mut disciplines = Vec::new();
    let blocks = discipline_blocks(container);
    shape.discipline_blocks = count(blocks.len());
    let mut issue = None;
    for block in blocks {
        let heading = block
            .prev_siblings()
            .find_map(ElementRef::wrap)
            .map(text)
            .unwrap_or_default();
        let parts: Vec<_> = heading
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        let activities = activities(block, shape);
        if parts.is_empty() {
            issue.get_or_insert(Issue::DisciplineHeadingMissing);
            continue;
        }
        shape.discipline_headings = shape.discipline_headings.saturating_add(1);
        if activities.is_empty() {
            issue.get_or_insert(Issue::ActivitiesMissing);
            continue;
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
        disciplines.push(Discipline {
            name,
            instructor: instructor.to_owned(),
            assessment: assessment.to_owned(),
            activities,
        });
    }
    if let Some(issue) = issue {
        return Err(issue);
    }
    if disciplines.is_empty() && !explicit_empty(&text(container)) {
        return Err(Issue::DisciplineBlocksMissing);
    }
    let semester = semester?;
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
        heading: element.value().name() == "th",
        colspan: span("colspan"),
        rowspan: span("rowspan"),
        current_week: element
            .value()
            .classes()
            .any(|class| class == "summary-td-current-week"),
        highlighted: element.select(highlight).next().is_some(),
    }
}

pub(super) fn summary(html: &str, main_semester: &str) -> Result<Summary, Failure> {
    summary_observed(html, main_semester, &mut ExtractionShape::default())
        .map_err(|_| Failure::MalformedRecords)
}

pub(super) fn summary_observed(
    html: &str,
    main_semester: &str,
    shape: &mut ExtractionShape,
) -> Result<Summary, Issue> {
    let doc = Html::parse_document(html);
    let grades: Vec<_> = doc.select(&select("table#tableMarkSummary")).collect();
    let attendance: Vec<_> = doc.select(&select("table#tableSkipSummary")).collect();
    let row_sel = select("tr:not(.summary-header-min)");
    let row_count = |table: ElementRef<'_>| {
        table
            .select(&row_sel)
            .filter(|r| {
                r.ancestors()
                    .filter_map(ElementRef::wrap)
                    .find(|el| el.value().name() == "table")
                    .is_some_and(|owner| owner.id() == table.id())
            })
            .count()
    };
    shape.grades_tables = count(grades.len());
    shape.attendance_tables = count(attendance.len());
    shape.grades_rows = count(grades.iter().map(|&table| row_count(table)).sum());
    shape.attendance_rows = count(attendance.iter().map(|&table| row_count(table)).sum());
    let summary_semester = semester(&doc, true, shape)?;
    if semester_key(&summary_semester) != semester_key(main_semester) {
        shape.semester = SemesterCheck::ReportMismatch;
        return Err(Issue::ReportSemesterMismatch);
    }
    let read = |tables: &[ElementRef<'_>], missing, incomplete| {
        let table = match tables {
            [] => return Err(missing),
            [yes] => *yes,
            _ => return Err(Issue::ReportTableAmbiguous),
        };
        let highlight = select(".text-danger, .text-success, .badge");
        let mut rows = Vec::new();
        let mut has_data = false;
        let mut has_empty = false;
        for row in table.select(&select("tr:not(.summary-header-min)")) {
            let ancestors = || row.ancestors().filter_map(ElementRef::wrap);
            if !ancestors()
                .find(|ancestor| ancestor.value().name() == "table")
                .is_some_and(|owner| owner.id() == table.id())
            {
                continue;
            }
            let native_cells: Vec<_> = row
                .child_elements()
                .filter(|cell| matches!(cell.value().name(), "th" | "td"))
                .collect();
            let mut cells: Vec<_> = native_cells
                .iter()
                .map(|&cell| summary_cell(cell, &highlight))
                .collect();
            if cells.iter().all(|c| c.text.is_empty()) {
                continue;
            }
            let in_header = ancestors()
                .take_while(|ancestor| ancestor.id() != table.id())
                .any(|ancestor| ancestor.value().name() == "thead");
            let total_width: u32 = cells.iter().map(|cell| u32::from(cell.colspan)).sum();
            let column_label = heading_label(&cells[0].text);
            if let [cell] = cells.as_slice()
                && explicit_empty(&cell.text)
                && !in_header
                && native_cells[0].value().name() == "td"
            {
                if rows.is_empty() || has_empty || has_data || cell.colspan < 2 {
                    return Err(Issue::ReportRowInvalid);
                }
                has_empty = true;
            } else if in_header
                || native_cells.iter().all(|cell| cell.value().name() == "th")
                || column_label
                || (rows.is_empty() && cells.len() > 1)
            {
                // Older BARS pages may use td for the first header row.
                // Headers repeated in the body are not academic records.
                if has_empty {
                    return Err(Issue::ReportRowInvalid);
                }
                for cell in &mut cells {
                    cell.heading = true;
                }
            } else {
                if rows.is_empty() || has_empty || total_width < 2 || !plausible_report_row(&cells)
                {
                    return Err(Issue::ReportRowInvalid);
                }
                // A named discipline with empty marks is a legitimate row.
                has_data = true;
            }
            rows.push(cells);
        }
        if !has_data && !has_empty {
            return Err(incomplete);
        }
        Ok(rows)
    };
    Ok(Summary {
        semester: Some(summary_semester),
        grades: read(&grades, Issue::GradesTableMissing, Issue::GradesTableIncomplete)?,
        attendance: read(&attendance, Issue::AttendanceTableMissing, Issue::AttendanceTableIncomplete)?,
        notes: doc.select(&select("#div-Student_SemesterSheet__MarkSummary .small, #div-Student_SemesterSheet__MarkSummary small, #div-AttendanceSheet_Student__SkipSummary .small"))
            .map(text).filter(|note| !note.is_empty() && note.len() < 1000).take(100).collect(),
    })
}
