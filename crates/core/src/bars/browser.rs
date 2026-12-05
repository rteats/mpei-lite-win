//! Browser documents are inputs to the existing parser, not a way to export
//! WebView cookies or submit credentials from Rust.
use super::*;
use diagnostics::{ExtractionDetail, ExtractionProblem as Issue, ExtractionShape};

pub const BROWSER_START: &str = "https://bars.mpei.ru/bars_web/Auth/Menu";

pub fn browser_origin_allowed(uri: &str) -> bool {
    Url::parse(uri).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some("bars.mpei.ru")
            && url.port_or_known_default() == Some(443)
            && url.username().is_empty()
            && url.password().is_none()
    })
}

pub fn browser_navigation_allowed(uri: &str) -> bool {
    Url::parse(uri).is_ok_and(|url| trusted(&url))
}

pub fn browser_can_capture(uri: &str) -> bool {
    Url::parse(uri).is_ok_and(|url| {
        trusted(&url) && matches!(url.path(), MENU | ACCOUNT_LANDING | LIST | MAIN | SUMMARY)
    })
}

pub enum BrowserNext {
    Navigate(String),
    Complete(Box<AcademicSnapshot>),
}

pub enum BrowserExtraction {
    Pending,
    Finished(Result<BrowserNext, Failure>),
}

// ExecuteScript returns JSON for the actual JS value, not JSON.stringify.
// Absence, null, unexpected JSON, oversize and auth documents are distinct.
#[derive(serde::Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
enum ScriptDocument {
    Ready { html: String },
    Loading,
    Authentication,
    Oversize,
}

#[derive(Default)]
enum Step {
    #[default]
    Start,
    List,
    Deputy(String),
    OwnMain,
    Summary(Box<AcademicSnapshot>),
    Finished,
}

#[derive(Default)]
pub struct BrowserCapture(Step);

impl BrowserCapture {
    /// Allow a selected same-student redirect without issuing a request to a
    /// different student's study page. Auth redirects may signal expiry.
    pub fn allows_navigation(&self, requested: &str, target: &str) -> bool {
        let Ok(url) = Url::parse(target) else {
            return false;
        };
        if !trusted(&url) {
            return false;
        }
        if Url::parse(requested).is_ok_and(|requested| requested == url) {
            return true;
        }
        if url.path() == "/bars_web/"
            || (url.path().starts_with("/bars_web/Auth/") && url.path() != MENU)
        {
            return true;
        }
        if url.path() != MAIN {
            return false;
        }
        match &self.0 {
            Step::Deputy(expected) => {
                student_id(&url).is_ok_and(|id| id.as_ref() == Some(expected))
            }
            Step::OwnMain => student_id(&url).is_ok_and(|id| id.is_some()),
            _ => false,
        }
    }

    pub fn is_entry_document(uri: &str) -> bool {
        Url::parse(uri)
            .is_ok_and(|url| trusted(&url) && matches!(url.path(), MENU | ACCOUNT_LANDING | MAIN))
    }

    pub fn is_passive_navigation(uri: &str) -> bool {
        Url::parse(uri)
            .is_ok_and(|url| trusted(&url) && !matches!(url.path(), LIST | STUDENT | SUMMARY))
    }

    pub fn accept(&mut self, uri: &str, body: String) -> Result<BrowserNext, Failure> {
        let result = self.accept_document(uri, body, &mut ExtractionDetail::default());
        if result.is_err() {
            self.0 = Step::Finished;
        }
        result
    }

    /// Check one bounded observation of the current DOM. Pending never schedules
    /// HTTP or retries credentials; the host may observe this same document again.
    pub fn accept_script(
        &mut self,
        uri: &str,
        response: Option<&str>,
        may_retry: bool,
        trace: &Trace,
    ) -> BrowserExtraction {
        let observation = trace.measure(
            DiagnosticStage::BrowserExtraction,
            DiagnosticKind::Verification,
            Some(browser_route(uri)),
        );
        let mut detail = ExtractionDetail::default();
        let problem = |detail: &mut ExtractionDetail, issue, failure| {
            detail.problem = Some(issue);
            Err(failure)
        };
        let result = match response {
            None => problem(
                &mut detail,
                Issue::ScriptFailed,
                Failure::UnexpectedResponse,
            ),
            Some(body) if body.len() > 6_000_128 => {
                problem(&mut detail, Issue::DocumentTooLarge, Failure::Oversize)
            }
            Some(body) => match serde_json::from_str::<ScriptDocument>(body) {
                Ok(ScriptDocument::Ready { html }) => self.accept_document(uri, html, &mut detail),
                Ok(ScriptDocument::Loading) => problem(
                    &mut detail,
                    Issue::DocumentLoading,
                    Failure::MalformedRecords,
                ),
                Ok(ScriptDocument::Authentication) => problem(
                    &mut detail,
                    Issue::AuthenticationDocument,
                    Failure::SessionExpired,
                ),
                Ok(ScriptDocument::Oversize) => {
                    problem(&mut detail, Issue::DocumentTooLarge, Failure::Oversize)
                }
                Err(_) => problem(
                    &mut detail,
                    Issue::UnexpectedScriptResult,
                    Failure::UnexpectedResponse,
                ),
            },
        };
        detail.retrying = may_retry && detail.problem.is_some_and(Issue::may_be_loading);
        observation.extraction(
            result
                .as_ref()
                .map_or_else(|e| (*e).into(), |_| Outcome::Verified),
            detail,
        );
        if detail.retrying {
            BrowserExtraction::Pending
        } else {
            if result.is_err() {
                self.0 = Step::Finished;
            }
            BrowserExtraction::Finished(result)
        }
    }

    fn accept_document(
        &mut self,
        uri: &str,
        body: String,
        detail: &mut ExtractionDetail,
    ) -> Result<BrowserNext, Failure> {
        let step = &self.0;
        if body.len() > 1_000_000 {
            detail.problem = Some(Issue::DocumentTooLarge);
            return Err(Failure::Oversize);
        }
        let url = Url::parse(uri).map_err(|_| Failure::UntrustedRoute)?;
        if !trusted(&url) {
            return Err(Failure::UntrustedRoute);
        }
        let page = Page { url, body };
        if html::form(&page, "Password")?.is_some() || html::form(&page, "AF2_Code")?.is_some() {
            detail.problem = Some(Issue::AuthenticationDocument);
            return Err(Failure::SessionExpired);
        }
        if matches!((step, page.url.path()), (Step::Start, MENU)) {
            if !html::links(&page)
                .iter()
                .any(|url| trusted(url) && url.path() == LIST && url.query().is_none())
            {
                return Err(Failure::StudentUnavailable);
            }
            self.0 = Step::List;
            return Ok(BrowserNext::Navigate(root().join(LIST).unwrap().into()));
        }
        if matches!((step, page.url.path()), (Step::Start, ACCOUNT_LANDING)) {
            self.0 = Step::OwnMain;
            return Ok(BrowserNext::Navigate(root().join(MAIN).unwrap().into()));
        }
        if matches!((step, page.url.path()), (Step::List, LIST)) {
            let student = unique(html::scoped_ids(&page, &[STUDENT])?)?;
            let entry = student_url(STUDENT, &student).into();
            self.0 = Step::Deputy(student);
            return Ok(BrowserNext::Navigate(entry));
        }
        if matches!(
            (step, page.url.path()),
            (Step::Start | Step::OwnMain | Step::Deputy(_), MAIN)
        ) {
            let mut ids = html::scoped_ids(&page, &[MAIN, SUMMARY])?;
            let located = student_id(&page.url)?;
            ids.extend(located.clone());
            if let Step::Deputy(expected) = step
                && located.as_ref() != Some(expected)
            {
                return Err(Failure::StudentMismatch);
            }
            let student = unique(ids)?;
            let report = student_url(SUMMARY, &student).into();
            let mut shape = ExtractionShape::default();
            let academics = html::marks_observed(&page.body, student, &mut shape);
            detail.structure = Some(shape);
            let academics = academics.map_err(|issue| {
                detail.problem = Some(issue);
                Failure::MalformedRecords
            })?;
            self.0 = Step::Summary(Box::new(academics));
            return Ok(BrowserNext::Navigate(report));
        }
        if let Step::Summary(academics) = step {
            if page.url.path() != SUMMARY
                || student_id(&page.url)?.as_deref() != Some(&academics.student)
                || html::scoped_ids(&page, &[MAIN, SUMMARY])?
                    .iter()
                    .any(|id| id != &academics.student)
            {
                return Err(Failure::StudentMismatch);
            }
            let mut shape = ExtractionShape::default();
            let summary = html::summary_observed(&page.body, &academics.semester, &mut shape);
            detail.structure = Some(shape);
            let summary = summary.map_err(|issue| {
                detail.problem = Some(issue);
                Failure::MalformedRecords
            })?;
            let Step::Summary(mut academics) = std::mem::replace(&mut self.0, Step::Finished)
            else {
                unreachable!()
            };
            academics.summary = summary;
            if !academics.valid() {
                detail.problem = Some(Issue::SnapshotInvalid);
                return Err(Failure::MalformedRecords);
            }
            return Ok(BrowserNext::Complete(academics));
        }
        Err(Failure::UnexpectedResponse)
    }
}
