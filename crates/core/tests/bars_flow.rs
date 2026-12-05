use mpei_core::bars::*;
use std::collections::VecDeque;

const ROOT: &str = "/bars_web/";
const CODE: &str = "/bars_web/Auth/LoginCode";
const MAIN: &str = "/bars_web/ST_Study/Main/Main?studentID=synthetic-a";
const SUMMARY: &str = "/bars_web/ST_Study/Main/Summary?studentID=synthetic-a";
const MARKS: &str = include_str!("fixtures/bars/marks.html");
const REPORT: &str = include_str!("fixtures/bars/summary.html");
const LOGIN: &str = r#"<form method="post"><input name="Account"><input name="Password"><input type="hidden" name="__RequestVerificationToken" value="synthetic-login"><input type="hidden" name="RememberMe" value="false"></form>"#;
fn challenge(token: &str) -> String {
    format!(
        r#"<form action="{CODE}" method="post"><input name="AF2_Code"><input type="hidden" name="Account" value="fixture"><input type="hidden" name="__RequestVerificationToken" value="{token}"></form>"#
    )
}
struct Mock(VecDeque<(&'static str, Response)>);
impl Transport for Mock {
    async fn send(&mut self, r: Request) -> Result<Response, Failure> {
        let (expected, answer) = self.0.pop_front().expect("unexpected HTTP call");
        assert_eq!(r.url.path(), expected.split('?').next().unwrap());
        if let Some((_, query)) = expected.split_once('?') {
            assert!(r.url.query().unwrap_or_default().starts_with(query));
        }
        if r.url.path() == ROOT && !r.fields.is_empty() {
            assert_eq!(
                r.fields
                    .iter()
                    .filter(|(k, _)| k == "RememberMe")
                    .map(|(_, v)| v.as_str())
                    .collect::<Vec<_>>(),
                ["true", "false"]
            );
        }
        if r.url.path() == CODE {
            let token = if r
                .fields
                .iter()
                .any(|(key, value)| key == "AF2_Code" && value == "222222")
            {
                "retry-token"
            } else {
                "synthetic-code"
            };
            assert!(
                r.fields
                    .contains(&("__RequestVerificationToken".into(), token.into()))
            );
        }
        Ok(answer)
    }
}
fn ok(body: impl Into<String>) -> Response {
    Response {
        status: 200,
        body: body.into(),
        location: None,
        set_cookie: Vec::new(),
        retry_after: None,
    }
}
fn redirect(path: &str) -> Response {
    Response {
        status: 302,
        location: Some(path.into()),
        ..ok("")
    }
}
fn session(mut response: Response, value: &str) -> Response {
    response.set_cookie.push(format!(
        "ses_bars={value}; Secure; HttpOnly; Path=/bars_web/"
    ));
    response
}
fn flow<const N: usize>(steps: [(&'static str, Response); N]) -> Client<Mock> {
    Client::new(Mock(steps.into()))
}

#[tokio::test]
async fn password_and_max_are_separate_and_rejected_code_refreshes_the_token() {
    let mut bars = flow([
        (ROOT, ok(LOGIN)),
        (ROOT, ok(challenge("synthetic-code"))),
        (
            "/bars_web/Auth/JSON_SendAF2_Code?tid=3&",
            ok(r#"{"success":true}"#),
        ),
        (CODE, ok(challenge("retry-token"))),
        (CODE, session(redirect(MAIN), "synthetic-session")),
        (MAIN, ok(MARKS)),
        (SUMMARY, ok(REPORT)),
    ]);
    bars.open_login().await.unwrap();
    assert!(matches!(
        bars.credentials("fixture", "synthetic-password", true)
            .await
            .unwrap(),
        Auth::NeedsCode
    ));
    bars.request_code().await.unwrap();
    assert_eq!(
        bars.confirm("111111").await.err(),
        Some(Failure::CodeRejected)
    );
    let record = bars.confirm("222222").await.unwrap();
    assert_eq!(record.academics.disciplines[0].name, "Алгебра");
    assert_eq!(
        record.academics.disciplines[0].activities[0].name,
        "Лабораторная"
    );
    assert_eq!(
        record.academics.summary.attendance[1]
            .iter()
            .map(|cell| cell.text.as_str())
            .collect::<Vec<_>>(),
        ["Алгебра", "0"]
    );
    assert_eq!(
        record.academics.disciplines[0].activities[1].kind,
        ActivityKind::FinalMark
    );
    assert_eq!(record.academics.profile[0].label, "Курс");
    assert!(record.academics.summary.grades[1][1].current_week);
    assert_eq!(record.academics.summary.grades[1][1].text, "5");
}

#[tokio::test]
async fn never_follows_off_origin_login_redirects() {
    for dest in [
        "https://bars.mpei.ru.example.test/bars_web/",
        "http://bars.mpei.ru/bars_web/",
        "https://bars.mpei.ru:444/bars_web/",
        "/bars_web/ST/Group/Main",
    ] {
        let mut bars = flow([(ROOT, redirect(dest))]);
        assert_eq!(bars.open_login().await.err(), Some(Failure::UntrustedRoute));
    }
}

#[tokio::test]
async fn deputy_follows_only_a_unique_student_and_blocks_mismatched_redirect_before_get() {
    const MENU: &str = "/bars_web/Auth/Menu";
    const LIST: &str = "/bars_web/ST/Student/ListStudent";
    const STUDENT: &str = "/bars_web/ST/Student/Main?studentID=synthetic-a";
    let menu = format!("<a href='{LIST}'>Студенты</a><a href='/bars_web/ST/Group/Main'>Группы</a>");
    let links = format!("<a href='{STUDENT}'>Я</a><a href='{STUDENT}'>Карточка</a>");
    let begin = || {
        [
            (ROOT, ok(LOGIN)),
            (ROOT, session(redirect(MENU), "synthetic")),
            (MENU, ok(&menu)),
        ]
    };
    for mismatch in [false, true] {
        let mut steps = VecDeque::from(begin());
        steps.push_back((LIST, ok(&links)));
        if mismatch {
            steps.push_back((
                STUDENT,
                redirect("/bars_web/ST_Study/Main/Main?studentID=synthetic-b"),
            ));
        } else {
            steps.extend([
                (STUDENT, redirect(MAIN)),
                (MAIN, ok(MARKS)),
                (SUMMARY, ok(REPORT)),
            ]);
        }
        let mut bars = Client::new(Mock(steps));
        bars.open_login().await.unwrap();
        let result = bars.credentials("fixture", "synthetic", true).await;
        if mismatch {
            assert_eq!(result.err(), Some(Failure::StudentMismatch));
        } else {
            assert!(matches!(result.unwrap(), Auth::Complete(_)));
        }
    }
    let mut steps = VecDeque::from(begin());
    steps.push_back((
        LIST,
        ok(format!(
            "{links}<a href='/bars_web/ST/Student/Main?studentID=synthetic-b'>Другая запись</a>"
        )),
    ));
    let mut bars = Client::new(Mock(steps));
    bars.open_login().await.unwrap();
    assert_eq!(
        bars.credentials("fixture", "synthetic", true).await.err(),
        Some(Failure::AmbiguousStudent)
    );
}

#[tokio::test]
async fn expiry_is_distinct_from_access_denial_and_malformed_refresh() {
    let mut bars = flow([
        (ROOT, ok(LOGIN)),
        (ROOT, session(redirect(MAIN), "synthetic")),
        (MAIN, ok(MARKS)),
        (SUMMARY, ok(REPORT)),
        (
            MAIN,
            Response {
                status: 403,
                ..ok("")
            },
        ),
        (MAIN, ok("<div id='div-Student_SemesterSheet__Mark'></div>")),
        (MAIN, redirect(ROOT)),
        (ROOT, ok(LOGIN)),
    ]);
    bars.open_login().await.unwrap();
    let Auth::Complete(initial) = bars
        .credentials("fixture", "synthetic", true)
        .await
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(bars.refresh().await.err(), Some(Failure::AccessDenied));
    assert!(bars.has_session());
    assert_eq!(bars.refresh().await.err(), Some(Failure::MalformedRecords));
    assert!(bars.has_session());
    assert_eq!(bars.refresh().await.err(), Some(Failure::SessionExpired));
    assert!(!bars.has_session());
    assert!(initial.academics.valid());
}

#[tokio::test]
async fn renewed_cookie_survives_restoring_the_account_without_a_password() {
    struct Inspect(Mock);
    impl Transport for Inspect {
        async fn send(&mut self, r: Request) -> Result<Response, Failure> {
            if r.url.path().ends_with("/Summary") {
                assert!(r.cookies.contains("ses_bars=new-synthetic"));
            }
            if r.url.path().ends_with("/Main") {
                assert!(!r.is_post);
            }
            self.0.send(r).await
        }
    }
    let mut bars = Client::new(Inspect(Mock(
        [
            (ROOT, ok(LOGIN)),
            (ROOT, session(redirect(MAIN), "old-synthetic")),
            (MAIN, session(ok(MARKS), "new-synthetic")),
            (SUMMARY, ok(REPORT)),
        ]
        .into(),
    )));
    bars.open_login().await.unwrap();
    let Auth::Complete(verified) = bars
        .credentials("fixture", "synthetic", true)
        .await
        .unwrap()
    else {
        panic!()
    };
    let saved = serde_json::to_vec(&verified.session).unwrap();
    let mut reopened = Client::new(Inspect(Mock(
        [(MAIN, ok(MARKS)), (SUMMARY, ok(REPORT))].into(),
    )));
    reopened
        .restore(serde_json::from_slice(&saved).unwrap())
        .unwrap();
    let refreshed = reopened.refresh().await.unwrap();
    assert!(verified.session.matches(&refreshed.academics));
    let mut other = flow([
        (ROOT, ok(LOGIN)),
        (
            ROOT,
            session(
                redirect("/bars_web/ST_Study/Main/Main?studentID=synthetic-b"),
                "different-synthetic",
            ),
        ),
        (
            "/bars_web/ST_Study/Main/Main?studentID=synthetic-b",
            ok(MARKS),
        ),
        (
            "/bars_web/ST_Study/Main/Summary?studentID=synthetic-b",
            ok(REPORT),
        ),
    ]);
    other.open_login().await.unwrap();
    let Auth::Complete(other) = other
        .credentials("other-fixture", "synthetic", true)
        .await
        .unwrap()
    else {
        panic!()
    };
    assert!(!verified.session.matches(&other.academics));
    assert!(!refreshed.academics.same_student(&other.academics));
}

#[tokio::test]
async fn rate_limit_blocks_resubmission_and_post_redirects_do_not_replay_secrets() {
    let mut limited = flow([
        (ROOT, ok(LOGIN)),
        (
            ROOT,
            Response {
                status: 429,
                retry_after: Some(60),
                ..ok("")
            },
        ),
    ]);
    limited.open_login().await.unwrap();
    assert_eq!(
        limited
            .credentials("fixture", "synthetic", true)
            .await
            .err(),
        Some(Failure::RateLimited)
    );
    assert_eq!(limited.open_login().await.err(), Some(Failure::RateLimited));
    assert_eq!(
        limited
            .credentials("fixture", "synthetic", true)
            .await
            .err(),
        Some(Failure::RateLimited)
    );

    let mut redirected = flow([
        (ROOT, ok(LOGIN)),
        (
            ROOT,
            Response {
                status: 307,
                ..redirect("/bars_web/Auth/Login")
            },
        ),
    ]);
    redirected.open_login().await.unwrap();
    assert_eq!(
        redirected
            .credentials("fixture", "synthetic", true)
            .await
            .err(),
        Some(Failure::BadRedirect)
    );
}

#[tokio::test]
async fn malformed_and_cross_student_summary_never_verify_a_session() {
    for reply in [
        ok("<table id='tableMarkSummary'><tr><td>Учебная запись</td></tr></table>"),
        redirect("/bars_web/ST_Study/Main/Summary?studentID=synthetic-b"),
    ] {
        let mut bars = flow([
            (ROOT, ok(LOGIN)),
            (ROOT, session(redirect(MAIN), "synthetic")),
            (MAIN, ok(MARKS)),
            (SUMMARY, reply),
        ]);
        bars.open_login().await.unwrap();
        assert!(matches!(
            bars.credentials("fixture", "synthetic", true).await,
            Err(Failure::MalformedRecords | Failure::StudentMismatch)
        ));
        assert!(!bars.has_session());
    }
}

#[tokio::test]
async fn intermediate_account_landing_after_mfa_probes_the_own_study_route_once() {
    const LANDING: &str = "/bars_web/Account/Landing";
    let mut bars = flow([
        (ROOT, ok(LOGIN)),
        (ROOT, ok(challenge("synthetic-code"))),
        (CODE, session(redirect(LANDING), "synthetic")),
        (
            LANDING,
            ok("<main>Синтетическая промежуточная страница</main>"),
        ),
        ("/bars_web/ST_Study/Main/Main", redirect(MAIN)),
        (MAIN, ok(MARKS)),
        (SUMMARY, ok(REPORT)),
    ]);
    bars.open_login().await.unwrap();
    assert!(matches!(
        bars.credentials("fixture", "synthetic", true)
            .await
            .unwrap(),
        Auth::NeedsCode
    ));
    assert!(bars.confirm("111111").await.is_ok());
}

#[tokio::test]
async fn verified_main_can_renew_session_while_retaining_last_complete_records() {
    let mut bars = flow([
        (ROOT, ok(LOGIN)),
        (ROOT, session(redirect(MAIN), "synthetic-old")),
        (MAIN, ok(MARKS)),
        (SUMMARY, ok(REPORT)),
        (MAIN, session(ok(MARKS), "synthetic-renewed")),
        (SUMMARY, ok("<html>Сводка временно недоступна</html>")),
    ]);
    bars.open_login().await.unwrap();
    let Auth::Complete(old) = bars
        .credentials("fixture", "synthetic", true)
        .await
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(bars.refresh().await.err(), Some(Failure::MalformedRecords));
    let renewed = bars.take_renewal().unwrap();
    assert!(renewed.matches(&old.academics));
    let serialized = serde_json::to_string(&renewed).unwrap();
    assert!(serialized.contains("synthetic-renewed") && !serialized.contains("synthetic-old"));
}

#[tokio::test]
async fn group_only_role_menu_never_visits_a_group() {
    let mut bars = flow([
        (ROOT, ok(LOGIN)),
        (ROOT, session(redirect("/bars_web/Auth/Menu"), "synthetic")),
        (
            "/bars_web/Auth/Menu",
            ok("<a href='/bars_web/ST/Group/Main'>Группы</a>"),
        ),
    ]);
    bars.open_login().await.unwrap();
    assert_eq!(
        bars.credentials("fixture", "synthetic", true).await.err(),
        Some(Failure::StudentUnavailable)
    );
}

#[tokio::test]
async fn incomplete_or_unverified_reports_do_not_replace_the_last_complete_snapshot() {
    let absent = REPORT.replace(
        "<div id=\"div-Summary\"><div class=\"filter-option-inner-inner\">Осенний 2026</div></div>",
        "",
    );
    let duplicated = REPORT.replace(
        "Осенний 2026",
        "Осенний 2026</div><div class=\"filter-option-inner-inner\">Весенний 2026",
    );
    let headers_only = r#"<div id="div-Summary"><div class="filter-option-inner-inner">Осенний 2026</div></div>
      <table id="tableMarkSummary"><thead><tr><th>Отчёт</th></tr><tr><th>Дисциплина</th><th>Балл</th></tr></thead></table>
      <table id="tableSkipSummary"><tr><th>Дисциплина</th><th>Пропуски</th></tr><tr><td>Алгебра</td><td>0</td></tr></table>"#;
    let loading = REPORT.replace(
        "<td>Алгебра</td><td>0</td>",
        "<td colspan='2'>Загрузка…</td>",
    );
    let wrong = REPORT.replace("Осенний 2026", "Весенний 2026");
    let repeated_header = REPORT.replace(
        "<td>Алгебра</td><td>0</td>",
        "<td>Дисциплина</td><td>Пропуски</td>",
    );
    let mut bars = flow([
        (ROOT, ok(LOGIN)),
        (ROOT, session(redirect(MAIN), "synthetic-session")),
        (MAIN, ok(MARKS)),
        (SUMMARY, ok(REPORT)),
        (MAIN, ok(MARKS)),
        (SUMMARY, ok(headers_only)),
        (MAIN, ok(MARKS)),
        (SUMMARY, ok(absent)),
        (MAIN, ok(MARKS)),
        (SUMMARY, ok(loading)),
        (MAIN, ok(MARKS)),
        (SUMMARY, ok(duplicated)),
        (MAIN, ok(MARKS)),
        (SUMMARY, ok(wrong)),
        (MAIN, ok(MARKS)),
        (SUMMARY, ok(repeated_header)),
        (MAIN, ok(MARKS.replace("Осенний 2026", ""))),
        (MAIN, ok(MARKS.replace("Осенний 2026", "1 семестр"))),
        (MAIN, ok(MARKS)),
        (SUMMARY, ok(REPORT)),
    ]);
    bars.open_login().await.unwrap();
    let Auth::Complete(previous) = bars
        .credentials("fixture", "synthetic", true)
        .await
        .unwrap()
    else {
        panic!()
    };
    for _ in 0..8 {
        assert_eq!(bars.refresh().await.err(), Some(Failure::MalformedRecords));
        assert!(bars.has_session());
        assert!(previous.academics.valid());
    }
    assert!(bars.refresh().await.is_ok());
}

#[tokio::test]
async fn confirmed_empty_periods_and_ungraded_disciplines_are_valid() {
    let empty_marks = r#"<select id="ddl_StudyFilterSemester"><option selected>Осенний 2026</option></select>
        <div id="div-Student_SemesterSheet__Mark"><p>Нет данных</p></div>"#;
    let empty_report = r#"<div id="div-Summary"><div class="filter-option-inner-inner">Осенний 2026</div></div>
        <table id="tableMarkSummary"><thead><tr><th>Предмет</th><th>Балл</th></tr></thead>
          <tbody><tr><td colspan="2">Нет данных</td></tr></tbody></table>
        <table id="tableSkipSummary"><tr><th>Предмет</th><th>Пропуски</th></tr>
          <tr><td colspan="2">Нет данных</td></tr></table>"#;
    let no_marks = REPORT
        .replace("<span class=\"badge\">5</span>", "")
        .replace("<td>0</td>", "<td></td>");
    let mut bars = flow([
        (ROOT, ok(LOGIN)),
        (ROOT, session(redirect(MAIN), "synthetic-session")),
        (MAIN, ok(MARKS)),
        (SUMMARY, ok(no_marks)),
        (MAIN, ok(empty_marks)),
        (SUMMARY, ok(empty_report)),
    ]);
    bars.open_login().await.unwrap();
    let Auth::Complete(ungraded) = bars
        .credentials("fixture", "synthetic", true)
        .await
        .unwrap()
    else {
        panic!()
    };
    assert!(ungraded.academics.valid());
    let empty = bars.refresh().await.unwrap();
    assert!(empty.academics.valid());
    assert!(empty.academics.disciplines.is_empty());
}

#[tokio::test]
async fn unusable_local_session_is_not_confirmed_remote_expiry() {
    let mut bars = flow([
        (ROOT, ok(LOGIN)),
        (ROOT, session(redirect(MAIN), "synthetic-session")),
        (MAIN, ok(MARKS)),
        (SUMMARY, ok(REPORT)),
    ]);
    bars.open_login().await.unwrap();
    let Auth::Complete(old) = bars
        .credentials("fixture", "synthetic", true)
        .await
        .unwrap()
    else {
        panic!()
    };
    let mut stale = serde_json::to_value(&old.session).unwrap();
    stale["saved_at"] = 0.into();
    let mut fresh = flow([]);
    assert_eq!(
        fresh.restore(serde_json::from_value(stale).unwrap()).err(),
        Some(Failure::InvalidState)
    );
    assert!(!fresh.has_session());
    assert_eq!(fresh.refresh().await.err(), Some(Failure::InvalidState));
}

#[tokio::test]
async fn protected_snapshot_validation_does_not_count_repeat_headers_as_records() {
    let mut bars = flow([
        (ROOT, ok(LOGIN)),
        (ROOT, session(redirect(MAIN), "synthetic-session")),
        (MAIN, ok(MARKS)),
        (SUMMARY, ok(REPORT)),
    ]);
    bars.open_login().await.unwrap();
    let Auth::Complete(previous) = bars
        .credentials("fixture", "synthetic", true)
        .await
        .unwrap()
    else {
        panic!()
    };
    let mut protected = serde_json::to_value(&previous.academics).unwrap();
    protected["summary"]["grades"][1] = protected["summary"]["grades"][0].clone();
    let incomplete: AcademicSnapshot = serde_json::from_value(protected).unwrap();
    assert!(!incomplete.valid());
}

#[tokio::test]
async fn diagnostics_export_sanitized_http_outcomes_and_parser_failures() {
    use mpei_core::Storage;
    use std::io::Read;
    use std::sync::{Arc, Mutex};

    let scratch = tempfile::tempdir().unwrap();
    let storage = Storage::new(scratch.path().to_path_buf());
    let events = Arc::new(Mutex::new(Vec::new()));
    let output = events.clone();
    let mut bars = flow([
        (ROOT, ok(LOGIN)),
        (ROOT, ok(challenge("synthetic-code"))),
        (
            "/bars_web/Auth/JSON_SendAF2_Code?tid=3&",
            Response {
                status: 403,
                ..ok("")
            },
        ),
        (CODE, session(redirect(MAIN), "SECRET-cookie")),
        (MAIN, ok(MARKS)),
        (SUMMARY, ok("<html>SECRET-academic-html</html>")),
    ])
    .with_diagnostics(move |event| output.lock().unwrap().push(event));
    bars.open_login().await.unwrap();
    assert!(matches!(
        bars.credentials("SECRET-account", "SECRET-password", true)
            .await
            .unwrap(),
        Auth::NeedsCode
    ));
    assert_eq!(bars.request_code().await.err(), Some(Failure::AccessDenied));
    assert_eq!(
        bars.confirm("SECRET-code").await.err(),
        Some(Failure::MalformedRecords)
    );
    for event in events.lock().unwrap().drain(..) {
        storage.record_bars(event).unwrap();
    }
    // A forged nested field or a string in a typed category must not
    // survive export even if such a line is found in the on-disk input.
    use std::io::Write;
    let mut existing = std::fs::OpenOptions::new()
        .append(true)
        .open(scratch.path().join("diagnostics/runtime.jsonl"))
        .unwrap();
    for line in [
        r#"{"unix_ms":1,"elapsed_ms":1,"stage":"bars","bars":{"stage":"login_form","kind":"http","outcome":"ok","elapsed_ms":1,"raw":"SECRET-forged-header"}}"#,
        r#"{"unix_ms":2,"elapsed_ms":1,"stage":"bars","bars":{"stage":"login_form","kind":"http","outcome":"ok","elapsed_ms":1,"route":"SECRET-query-string"}}"#,
    ] {
        writeln!(existing, "{line}").unwrap();
    }
    drop(existing);
    let path = storage.export_diagnostics("fixture", "fixture").unwrap();
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut text = String::new();
    zip.by_name("runtime.jsonl")
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    for candidate in [
        "login_form",
        "credentials",
        "code_required",
        "max_delivery",
        "403",
        "access_denied",
        "code_confirmation",
        "student_route",
        "main_extraction",
        "summary_extraction",
        "malformed_records",
        "elapsed_ms",
    ] {
        assert!(
            text.contains(candidate),
            "missing {candidate} in diagnostics"
        );
    }
    for banned in [
        "SECRET-",
        "synthetic-code",
        "synthetic-a",
        "studentID",
        "bars.mpei.ru",
        "__RequestVerificationToken",
        "ses_bars",
        "Алгебра",
    ] {
        assert!(!text.contains(banned), "sensitive value leaked");
    }
}

#[tokio::test]
async fn login_form_403_is_terminal_and_exports_only_safe_transport_metadata() {
    use std::sync::{Arc, Mutex};
    struct Denied {
        calls: usize,
    }
    impl Transport for Denied {
        async fn send(&mut self, r: Request) -> Result<Response, Failure> {
            self.calls += 1;
            assert_eq!(self.calls, 1, "denied navigation was retried");
            assert_eq!(r.url.path(), ROOT);
            assert!(r.url.query().is_none() && r.referer.is_none());
            assert!(!r.is_post && !r.ajax && r.fields.is_empty() && r.cookies.is_empty());
            Ok(Response {
                status: 403,
                location: Some("https://synthetic.invalid/private?token=SYNTHETIC-SECRET".into()),
                set_cookie: Vec::new(),
                retry_after: None,
                body: "SYNTHETIC-denial-body".into(),
            })
        }
        fn last_http_context(&self) -> Option<HttpContext> {
            Some(HttpContext {
                profile: mpei_core::bars::HttpProfile::Http2,
                protocol: Some(HttpProtocol::Http11),
                https_proxy_env_present: true,
                no_proxy_env_present: false,
            })
        }
    }

    let scratch = tempfile::tempdir().unwrap();
    let storage = Arc::new(Mutex::new(mpei_core::Storage::new(
        scratch.path().to_path_buf(),
    )));
    let journal = storage.clone();
    let mut client = Client::new(Denied { calls: 0 }).with_diagnostics(move |event| {
        journal.lock().unwrap().record_bars(event).unwrap();
    });
    assert_eq!(client.open_login().await.err(), Some(Failure::AccessDenied));
    assert_eq!(
        client
            .credentials("SYNTHETIC-user", "SYNTHETIC-secret", true)
            .await
            .err(),
        Some(Failure::InvalidState)
    );
    let diagnostics = storage
        .lock()
        .unwrap()
        .export_diagnostics("fixture", "fixture")
        .unwrap();
    let mut archive = zip::ZipArchive::new(std::fs::File::open(diagnostics).unwrap()).unwrap();
    let mut log = String::new();
    std::io::Read::read_to_string(&mut archive.by_name("runtime.jsonl").unwrap(), &mut log)
        .unwrap();
    let events: Vec<serde_json::Value> = log
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let network: Vec<_> = events
        .iter()
        .filter(|event| event["bars"]["kind"] == "http")
        .collect();
    assert_eq!(network.len(), 1);
    let response = &network[0]["bars"];
    assert_eq!(response["http_status"], 403);
    assert_eq!(response["outcome"], "access_denied");
    assert_eq!(response["transport"]["protocol"], "http_1_1");
    assert_eq!(response["transport"]["profile"], "http2");
    assert_eq!(response["transport"]["https_proxy_env_present"], true);
    for marker in ["synthetic.invalid", "token=", "SYNTHETIC-"] {
        assert!(!log.contains(marker), "private response data leaked");
    }
}
