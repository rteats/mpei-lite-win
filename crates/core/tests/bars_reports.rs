use mpei_core::bars::{
    AcademicSnapshot, Activity, ActivityKind, Discipline, SummaryCell,
    reports::{Section, overview},
};

fn cell(text: &str, colspan: u16, rowspan: u16) -> SummaryCell {
    SummaryCell {
        text: text.into(),
        heading: false,
        colspan,
        rowspan,
        current_week: false,
        highlighted: false,
    }
}

fn snapshot() -> AcademicSnapshot {
    serde_json::from_value(serde_json::json!({
        "student": "synthetic-id", "fetched_at_ms": 1, "name": "", "group": "",
        "semester": "Осенний 2026", "profile": [], "disciplines": [],
        "summary": {"grades": [], "attendance": [], "notes": []},
    }))
    .unwrap()
}

#[test]
fn report_sections_match_android_navigation_order_and_labels() {
    assert_eq!(
        Section::ALL.map(Section::title),
        ["Дисциплины", "По неделям", "Посещаемость", "Контрольные"]
    );
}

#[test]
fn weekly_picker_reads_real_headers_and_keeps_summary_indicators_aligned() {
    // Port of BarsSummaryPortraitTest. The current week is not the first.
    let mut snapshot = snapshot();
    let mut current = cell("2", 1, 1);
    current.current_week = true;
    let mut highlighted = cell("4", 1, 1);
    highlighted.highlighted = true;
    snapshot.summary.grades = vec![
        vec![
            cell("Дисциплина", 1, 2),
            cell("Неделя обучения", 3, 1),
            cell("ТБ", 1, 2),
            cell("ПА", 1, 2),
            cell("И", 1, 2),
        ],
        vec![cell("1", 1, 1), current, cell("3", 1, 1)],
        vec![
            cell("", 1, 1),
            cell("Дублирующий мобильный заголовок", 6, 1),
        ],
        vec![
            cell("Математика", 1, 1),
            cell("5", 1, 1),
            highlighted,
            cell("", 1, 1),
            cell("4,5", 1, 1),
            cell("5", 1, 1),
            cell("", 1, 1),
        ],
        vec![
            cell("", 1, 1),
            cell("Дублирующий мобильный заголовок", 6, 1),
        ],
        vec![
            cell("Физика", 1, 1),
            cell("", 1, 1),
            cell("3", 1, 1),
            cell("5", 1, 1),
            cell("4", 1, 1),
            cell("", 1, 1),
            cell("5", 1, 1),
        ],
    ];
    snapshot.summary.notes.push("ТБ — текущий балл".into());

    let report = overview(&snapshot, Section::Weekly, Some(99));
    assert_eq!(
        report.weeks.iter().map(|w| w.number).collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert!(report.weeks[1].current);
    assert_eq!(report.selected_week, Some(2));
    assert_eq!(&report.columns[2..], ["ТБ", "ПА", "И"]);
    assert_eq!(report.rows[0].cells, ["Математика", "4", "4,5", "5", ""]);
    assert!(report.rows[0].emphasized);
    assert_eq!(report.rows[1].cells, ["Физика", "3", "4", "", "5"]);
    assert_eq!(report.notes, ["ТБ — текущий балл"]);

    let earlier = overview(&snapshot, Section::Weekly, Some(1));
    assert_eq!(earlier.selected_week, Some(1));
    assert!(earlier.rows[1].cells[1].is_empty());
    assert_eq!(earlier.rows[1].key, report.rows[1].key);
}

#[test]
fn attendance_keeps_the_two_identically_named_columns_distinct_and_sorts_numbers() {
    // Port of BarsSummaryPortraitTest with a decimal sorting regression.
    let mut snapshot = snapshot();
    snapshot.summary.attendance = vec![
        vec![
            cell("Дисциплина", 1, 2),
            cell("По журналу (внесено занятий)", 4, 1),
            cell("По учебному плану", 2, 1),
        ],
        [
            "Занятий",
            "Пропущено",
            "По уважительной причине",
            "Без уважительной причины, %",
            "Занятий",
            "Пропущено без уважительной причины, %",
        ]
        .map(|column| cell(column, 1, 1))
        .to_vec(),
        ["Физика", "8", "2", "1", "12,5", "16", "6,25"]
            .map(|value| cell(value, 1, 1))
            .to_vec(),
        ["Алгебра", "2", "2", "1", "3,5", "10", ""]
            .map(|value| cell(value, 1, 1))
            .to_vec(),
    ];

    let mut report = overview(&snapshot, Section::Attendance, None);
    assert_eq!(report.columns.len(), 7);
    assert!(report.columns[1].contains("журналу"));
    assert!(report.columns[5].contains("плану"));
    assert_eq!(
        report.rows[0].cells,
        ["Физика", "8", "2", "1", "12,5", "16", "6,25"]
    );
    report.sort_by_column(4, false);
    assert_eq!(report.rows[0].cells[0], "Алгебра");
    report.sort_by_column(4, true);
    assert_eq!(report.rows[0].cells[0], "Физика");
    report.sort_by_column(6, false);
    assert_eq!(report.rows[1].cells[0], "Алгебра");
}

#[test]
fn body_spans_do_not_slide_the_following_cell_into_the_discipline_column() {
    // Carries use every occupied column, not just the first rowspan slot.
    let mut snapshot = snapshot();
    snapshot.summary.attendance = vec![
        vec![
            cell("Дисциплина", 1, 1),
            cell("Оценка", 1, 1),
            cell("Баллы", 1, 1),
            cell("Итог", 1, 1),
        ],
        vec![cell("Физика", 1, 2), cell("2", 2, 2), cell("4", 1, 1)],
        vec![cell("5", 1, 1)],
    ];
    let report = overview(&snapshot, Section::Attendance, None);
    assert_eq!(report.rows[0].cells, ["Физика", "2", "2", "4"]);
    assert_eq!(report.rows[1].cells, ["Физика", "2", "2", "5"]);
    assert_ne!(report.rows[0].key, report.rows[1].key);
}

#[test]
fn controls_use_only_assessment_activities_with_a_source_week() {
    let mut snapshot = snapshot();
    let activity = |kind, name: &str, week: Option<&str>, grade: Option<&str>| Activity {
        kind,
        name: name.into(),
        weight: Some("25%".into()),
        week: week.map(str::to_owned),
        mark_and_date: grade.map(str::to_owned),
    };
    snapshot.disciplines.push(Discipline {
        name: "Физика".into(),
        instructor: "Преподаватель".into(),
        assessment: "Экзамен".into(),
        activities: vec![
            activity(ActivityKind::Assessment, "КМ 2", Some("10"), None),
            activity(
                ActivityKind::Assessment,
                "КМ 1",
                Some("2 неделя"),
                Some("2 · 11.09"),
            ),
            activity(ActivityKind::Assessment, "Без недели", None, None),
            activity(
                ActivityKind::ControlWeek,
                "Контрольная неделя",
                Some("7"),
                Some("5"),
            ),
            activity(ActivityKind::FinalMark, "Итоговая", None, Some("5 · 01.12")),
        ],
    });
    let report = overview(&snapshot, Section::Controls, None);
    assert_eq!(report.rows.len(), 2);
    assert_eq!(
        report.rows[0].cells,
        ["Физика", "КМ 1", "2 неделя", "25%", "2 · 11.09"]
    );
    assert_eq!(report.rows[0].discipline, Some(0));
    assert_eq!(report.rows[1].cells[1], "КМ 2");

    let subjects = overview(&snapshot, Section::Disciplines, None);
    assert_eq!(subjects.rows[0].discipline, Some(0));
    assert_eq!(
        &subjects.rows[0].cells[..3],
        ["Физика", "Экзамен", "Преподаватель"]
    );
    assert_eq!(subjects.rows[0].cells[4], "5 · 01.12");
}

#[test]
fn explicit_empty_period_is_not_a_discipline_or_a_week() {
    let mut snapshot = snapshot();
    snapshot.summary.grades = vec![
        vec![cell("Предмет", 1, 1), cell("Баллы", 1, 1)],
        vec![cell("Нет данных за выбранный семестр", 2, 1)],
    ];
    let report = overview(&snapshot, Section::Weekly, None);
    assert!(report.rows.is_empty() && report.weeks.is_empty());
}

#[test]
fn the_dashboard_week_fixture_survives_verified_browser_extraction() {
    use mpei_core::bars::{BrowserCapture, BrowserNext};
    let mut capture = BrowserCapture::default();
    let main = include_str!("fixtures/bars/rendered-main.html").replace(
        "<option selected>Выберите семестр</option><option>Весенний 2026</option>",
        "<option>Выберите семестр</option><option selected>Весенний 2026</option>",
    );
    let BrowserNext::Navigate(summary) = capture
        .accept(
            "https://bars.mpei.ru/bars_web/ST_Study/Main/Main?studentID=synth-a",
            main,
        )
        .unwrap()
    else {
        panic!("expected verified Main")
    };
    let BrowserNext::Complete(snapshot) = capture
        .accept(
            &summary,
            include_str!("fixtures/bars/rendered-dashboard-summary.html").to_owned(),
        )
        .unwrap()
    else {
        panic!("expected verified Summary")
    };
    let current = overview(&snapshot, Section::Weekly, None);
    assert_eq!(current.selected_week, Some(8));
    assert_eq!(current.rows[0].cells[1], "4");
    assert_eq!(
        overview(&snapshot, Section::Weekly, Some(7)).rows[0].cells[1],
        "3"
    );
}
