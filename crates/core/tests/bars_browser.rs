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
