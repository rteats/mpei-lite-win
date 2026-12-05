use mpei_core::bars::{BrowserCapture, BrowserNext, Failure, browser_navigation_allowed};
const ROOT: &str = "https://bars.mpei.ru";
const MARKS: &str = include_str!("fixtures/bars/marks.html");
const SUMMARY: &str = include_str!("fixtures/bars/summary.html");

fn page(path: &str) -> String {
    format!("{ROOT}/bars_web/{path}")
}

#[test]
fn browser_navigation_does_not_allow_external_or_group_documents() {
    assert!(browser_navigation_allowed(&page("Auth/Menu")));
    assert!(browser_navigation_allowed(&page(
        "?ReturnURL=%2Fbars_web%2FAuth%2FMenu"
    )));
    assert!(!browser_navigation_allowed(
        "http://bars.mpei.ru/bars_web/Auth/Menu"
    ));
    assert!(!browser_navigation_allowed(
        "https://bars.mpei.ru:444/bars_web/Auth/Menu"
    ));
    assert!(!browser_navigation_allowed(
        "https://bars.mpei.ru.example/bars_web/Auth/Menu"
    ));
    assert!(!browser_navigation_allowed(&page("ST/Group/Manage")));
}

#[test]
fn browser_capture_only_commits_matching_verified_main_and_summary() {
    let mut capture = BrowserCapture::default();
    let main = page("ST_Study/Main/Main?studentID=synth-a");
    let summary = page("ST_Study/Main/Summary?studentID=synth-a");
    assert!(
        matches!(capture.accept(&main, MARKS.into()), Ok(BrowserNext::Navigate(url)) if url == summary)
    );
    assert!(matches!(
        capture.accept(
            &page("ST_Study/Main/Summary?studentID=synth-b"),
            SUMMARY.into()
        ),
        Err(Failure::StudentMismatch)
    ));
    let mut capture = BrowserCapture::default();
    assert!(matches!(
        capture.accept(&main, MARKS.into()),
        Ok(BrowserNext::Navigate(_))
    ));
    assert!(matches!(
        capture.accept(&summary, SUMMARY.into()),
        Ok(BrowserNext::Complete(_))
    ));
}

#[test]
fn deputy_capture_requires_one_own_student_and_matching_redirect() {
    let menu = page("Auth/Menu");
    let list = page("ST/Student/ListStudent");
    let mut capture = BrowserCapture::default();
    assert!(
        matches!(capture.accept(&menu, r#"<a href="/bars_web/ST/Student/ListStudent">Students</a>"#.into()), Ok(BrowserNext::Navigate(url)) if url == list)
    );
    assert!(matches!(
        capture.accept(
            &list,
            r#"<a href="Main?studentID=synth-a">A</a><a href="Main?studentID=synth-b">B</a>"#
                .into()
        ),
        Err(Failure::AmbiguousStudent)
    ));
    let mut capture = BrowserCapture::default();
    let _ = capture
        .accept(
            &menu,
            r#"<a href="/bars_web/ST/Student/ListStudent">Students</a>"#.into(),
        )
        .unwrap();
    assert!(matches!(
        capture.accept(&list, r#"<a href="Main?studentID=synth-a">A</a>"#.into()),
        Ok(BrowserNext::Navigate(_))
    ));
    assert!(matches!(
        capture.accept(&page("ST_Study/Main/Main?studentID=synth-b"), MARKS.into()),
        Err(Failure::StudentMismatch)
    ));
}

#[test]
fn from_the_deputy_list_only_the_resolved_student_navigation_is_allowed() {
    let capture = &mut BrowserCapture::default();
    let _ = capture
        .accept(
            &page("Auth/Menu"),
            r#"<a href="/bars_web/ST/Student/ListStudent">Students</a>"#.into(),
        )
        .unwrap();
    let BrowserNext::Navigate(entry) = capture
        .accept(
            &page("ST/Student/ListStudent"),
            r#"<a href="Main?studentID=synth-a">A</a>"#.into(),
        )
        .unwrap()
    else {
        panic!("expected own entry")
    };
    assert!(capture.allows_navigation(&entry, &page("ST_Study/Main/Main?studentID=synth-a")));
    assert!(!capture.allows_navigation(&entry, &page("ST_Study/Main/Main?studentID=synth-b")));
    assert!(!capture.allows_navigation(&entry, &page("ST/Student/Main?studentID=synth-b")));
}

#[test]
fn signed_in_browser_does_not_publish_a_header_only_summary() {
    let mut capture = BrowserCapture::default();
    let _ = capture
        .accept(&page("ST_Study/Main/Main?studentID=synth-a"), MARKS.into())
        .unwrap();
    let header_only = r#"<div id="div-Summary"><div class="filter-option-inner-inner">Осенний 2026</div></div><table id="tableMarkSummary"><tr><th>Предмет</th></tr></table><table id="tableSkipSummary"><tr><th>Предмет</th></tr></table>"#;
    assert!(matches!(
        capture.accept(
            &page("ST_Study/Main/Summary?studentID=synth-a"),
            header_only.into()
        ),
        Err(Failure::MalformedRecords)
    ));
}

const RENDERED: &str = include_str!("fixtures/bars/rendered-main.html");
const RENDERED_REPORT: &str = include_str!("fixtures/bars/rendered-summary.html");

#[test]
fn browser_extracts_android_style_rendered_grade_tables() {
    use mpei_core::bars::ActivityKind;
    let mut capture = BrowserCapture::default();
    let main = page("ST_Study/Main/Main?studentID=synth-a");
    let summary = page("ST_Study/Main/Summary?studentID=synth-a");
    assert!(
        matches!(capture.accept(&main, RENDERED.into()), Ok(BrowserNext::Navigate(url)) if url == summary)
    );
    let BrowserNext::Complete(records) = capture.accept(&summary, RENDERED_REPORT.into()).unwrap()
    else {
        panic!("expected verified records");
    };
    assert_eq!(records.semester, "Весенний 2026");
    assert_eq!(records.disciplines.len(), 2);
    let subject = &records.disciplines[0];
    assert_eq!(subject.name, "Моделирование, часть A");
    assert_eq!(subject.activities.len(), 5);
    assert_eq!(subject.activities[0].name, "Макет \"А\"");
    assert_eq!(subject.activities[0].mark_and_date.as_deref(), Some("88"));
    assert_eq!(subject.activities[1].kind, ActivityKind::ControlWeek);
    assert_eq!(subject.activities[1].week.as_deref(), Some("8"));
    assert_eq!(subject.activities[2].mark_and_date, None);
    assert_eq!(subject.activities[4].kind, ActivityKind::FinalMark);
    assert_eq!(records.summary.grades[0][1].colspan, 2);
    assert_eq!(records.summary.grades[2][0].text, "Моделирование, часть A");
    assert_eq!(records.summary.grades[3][0].text, "Практика");
}

#[test]
fn conflicting_concrete_widget_and_selected_semesters_cannot_commit() {
    let mut capture = BrowserCapture::default();
    let conflicting = RENDERED.replace("Выберите семестр", "Осенний 2025");
    assert!(matches!(
        capture.accept(&page("ST_Study/Main/Main?studentID=synth-a"), conflicting),
        Err(Failure::MalformedRecords)
    ));
}

fn script_value(html: &str) -> String {
    serde_json::json!({"state": "ready", "html": html}).to_string()
}

#[test]
fn webview_script_observes_late_main_and_summary_without_advancing_the_route_early() {
    use mpei_core::bars::{BrowserExtraction, Trace};
    let mut capture = BrowserCapture::default();
    let main = page("ST_Study/Main/Main?studentID=synth-a");
    let summary = page("ST_Study/Main/Summary?studentID=synth-a");
    let trace = Trace::default();
    assert!(matches!(
        capture.accept_script(&main, Some(r#"{"state":"loading"}"#), true, &trace),
        BrowserExtraction::Pending
    ));
    assert!(matches!(
        capture.accept_script(&main, Some(&script_value("<main></main>")), true, &trace),
        BrowserExtraction::Pending
    ));
    assert!(
        matches!(capture.accept_script(&main, Some(&script_value(RENDERED)), true, &trace),
        BrowserExtraction::Finished(Ok(BrowserNext::Navigate(url))) if url == summary)
    );
    let header_only = RENDERED_REPORT.replace(
        r#"<tbody><tr><td>Моделирование, часть A</td><td>0</td></tr></tbody>"#,
        "",
    );
    assert!(matches!(
        capture.accept_script(&summary, Some(&script_value(&header_only)), true, &trace),
        BrowserExtraction::Pending
    ));
    assert!(matches!(
        capture.accept_script(&summary, Some(&script_value(RENDERED_REPORT)), true, &trace),
        BrowserExtraction::Finished(Ok(BrowserNext::Complete(_)))
    ));
}

#[test]
fn exhausted_observation_and_cross_semester_reports_fail_closed() {
    use mpei_core::bars::{BrowserExtraction, Trace};
    let main = page("ST_Study/Main/Main?studentID=synth-a");
    let summary = page("ST_Study/Main/Summary?studentID=synth-a");
    let trace = Trace::default();
    let mut capture = BrowserCapture::default();
    assert!(matches!(
        capture.accept_script(&main, Some(r#"{"state":"loading"}"#), false, &trace),
        BrowserExtraction::Finished(Err(Failure::MalformedRecords))
    ));
    assert!(matches!(
        capture.accept_script(&main, Some(&script_value(RENDERED)), true, &trace),
        BrowserExtraction::Finished(Err(Failure::UnexpectedResponse))
    ));
    let mut capture = BrowserCapture::default();
    let _ = capture.accept(&main, RENDERED.to_owned()).unwrap();
    let wrong = RENDERED_REPORT.replace("Весенний 2026", "Осенний 2026");
    assert!(matches!(
        capture.accept_script(&summary, Some(&script_value(&wrong)), true, &trace),
        BrowserExtraction::Finished(Err(Failure::MalformedRecords))
    ));
}

#[test]
fn export_contains_only_structures_and_fixed_protocol_outcomes_not_document_values() {
    use mpei_core::{Storage, bars::Trace};
    use std::{fs::File, io::Read, sync::Arc};
    let dir = tempfile::tempdir().unwrap();
    let storage = Arc::new(Storage::new(dir.path().into()));
    let record = storage.clone();
    let trace = Trace::new(move |event| record.record_bars(event).unwrap());
    let main = page("ST_Study/Main/Main?studentID=synthetic-secret-id");
    let summary = page("ST_Study/Main/Summary?studentID=synthetic-secret-id");
    for value in [
        None,
        Some("null"),
        Some(r#"{"state":"oversize"}"#),
        Some(r#"{"state":"authentication"}"#),
        Some(r#"{"state":"loading"}"#),
        Some(r#"{"state":"loading","unexpected":"untrusted-fake-secret"}"#),
    ] {
        let _ = BrowserCapture::default().accept_script(&main, value, false, &trace);
    }
    let mut capture = BrowserCapture::default();
    let _ = capture.accept_script(&main, Some(&script_value(RENDERED)), false, &trace);
    let wrong = RENDERED_REPORT.replace("Весенний 2026", "Осенний 2026");
    let _ = capture.accept_script(&summary, Some(&script_value(&wrong)), false, &trace);
    let file = storage
        .export_diagnostics("synthetic", "synthetic")
        .unwrap();
    let mut archive = zip::ZipArchive::new(File::open(file).unwrap()).unwrap();
    let mut journal = String::new();
    archive
        .by_name("runtime.jsonl")
        .unwrap()
        .read_to_string(&mut journal)
        .unwrap();
    for enum_or_field in [
        "script_failed",
        "unexpected_script_result",
        "document_too_large",
        "authentication_document",
        "document_loading",
        "report_semester_mismatch",
        "report_mismatch",
        "discipline_blocks",
        "activity_widths",
        "spanned_rows",
        "nested_rows",
        "grades_rows",
    ] {
        assert!(
            journal.contains(enum_or_field),
            "missing safe field {enum_or_field}"
        );
    }
    for private in [
        "Синтетическое Имя",
        "Весенний 2026",
        "Осенний 2026",
        "Моделирование",
        "synthetic-secret-id",
        "untrusted-fake-secret",
        "studentID",
        "<table",
        r#""html""#,
    ] {
        assert!(
            !journal.contains(private),
            "unexpected fixture value in archive"
        );
    }
}
