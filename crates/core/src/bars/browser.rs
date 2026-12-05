//! Browser documents are inputs to the existing parser, not a way to export
//! WebView cookies or submit credentials from Rust.
use super::*;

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
        let step = std::mem::replace(&mut self.0, Step::Finished);
        if body.len() > 1_000_000 {
            return Err(Failure::Oversize);
        }
        let url = Url::parse(uri).map_err(|_| Failure::UntrustedRoute)?;
        if !trusted(&url) {
            return Err(Failure::UntrustedRoute);
        }
        let page = Page { url, body };
        if html::form(&page, "Password")?.is_some() || html::form(&page, "AF2_Code")?.is_some() {
            return Err(Failure::SessionExpired);
        }
        if matches!((&step, page.url.path()), (Step::Start, MENU)) {
            if !html::links(&page)
                .iter()
                .any(|url| trusted(url) && url.path() == LIST && url.query().is_none())
            {
                return Err(Failure::StudentUnavailable);
            }
            self.0 = Step::List;
            return Ok(BrowserNext::Navigate(root().join(LIST).unwrap().into()));
        }
        if matches!((&step, page.url.path()), (Step::Start, ACCOUNT_LANDING)) {
            self.0 = Step::OwnMain;
            return Ok(BrowserNext::Navigate(root().join(MAIN).unwrap().into()));
        }
        if matches!((&step, page.url.path()), (Step::List, LIST)) {
            let student = unique(html::scoped_ids(&page, &[STUDENT])?)?;
            let entry = student_url(STUDENT, &student).into();
            self.0 = Step::Deputy(student);
            return Ok(BrowserNext::Navigate(entry));
        }
        if matches!(
            (&step, page.url.path()),
            (Step::Start | Step::OwnMain | Step::Deputy(_), MAIN)
        ) {
            let mut ids = html::scoped_ids(&page, &[MAIN, SUMMARY])?;
            let located = student_id(&page.url)?;
            ids.extend(located.clone());
            if let Step::Deputy(expected) = &step
                && located.as_ref() != Some(expected)
            {
                return Err(Failure::StudentMismatch);
            }
            let student = unique(ids)?;
            let report = student_url(SUMMARY, &student).into();
            self.0 = Step::Summary(Box::new(html::marks(&page.body, student)?));
            return Ok(BrowserNext::Navigate(report));
        }
        if let Step::Summary(mut academics) = step {
            if page.url.path() != SUMMARY
                || student_id(&page.url)?.as_deref() != Some(&academics.student)
                || html::scoped_ids(&page, &[MAIN, SUMMARY])?
                    .iter()
                    .any(|id| id != &academics.student)
            {
                return Err(Failure::StudentMismatch);
            }
            academics.summary = html::summary(&page.body, &academics.semester)?;
            if !academics.valid() {
                return Err(Failure::MalformedRecords);
            }
            return Ok(BrowserNext::Complete(academics));
        }
        Err(Failure::UnexpectedResponse)
    }
}
