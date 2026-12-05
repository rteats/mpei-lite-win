//! Direct BARS login and validated academic extraction. Sensitive types deliberately lack Debug.
mod html;
mod http;

pub use html::{
    AcademicSnapshot, Activity, ActivityKind, Discipline, ProfileDetail, Summary, SummaryCell,
};
pub use http::{Https, Request, Response, Transport};

use cookie_store::{Cookie, CookieStore};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const ROOT: &str = "https://bars.mpei.ru/bars_web/";
const ACCOUNT_LANDING: &str = "/bars_web/Account/Landing";
const MENU: &str = "/bars_web/Auth/Menu";
const LIST: &str = "/bars_web/ST/Student/ListStudent";
const STUDENT: &str = "/bars_web/ST/Student/Main";
const MAIN: &str = "/bars_web/ST_Study/Main/Main";
const SUMMARY: &str = "/bars_web/ST_Study/Main/Summary";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    Cancelled,
    Network,
    AccessDenied,
    Http(u16),
    RateLimited,
    UntrustedRoute,
    BadRedirect,
    UnexpectedResponse,
    Oversize,
    CredentialsRejected,
    CodeRejected,
    DeliveryRejected,
    SessionExpired,
    StudentUnavailable,
    StudentMismatch,
    AmbiguousStudent,
    MalformedRecords,
    InvalidState,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Session {
    student: String,
    saved_at: u64,
    cookies: Vec<Cookie<'static>>,
}

impl Session {
    pub fn matches(&self, snapshot: &AcademicSnapshot) -> bool {
        self.student == snapshot.student
    }
}

pub struct Verified {
    pub academics: AcademicSnapshot,
    pub session: Session,
}

pub enum Auth {
    NeedsCode,
    Complete(Box<Verified>),
}

struct Form {
    action: Url,
    hidden: Vec<(String, String)>,
}

struct Page {
    url: Url,
    body: String,
}

pub struct Client<T> {
    transport: T,
    jar: CookieStore,
    login: Option<Form>,
    challenge: Option<Form>,
    student: Option<String>,
    blocked_until: Option<Instant>,
    renewal: Option<Session>,
}

fn root() -> Url {
    Url::parse(ROOT).unwrap()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn student_id(url: &Url) -> Result<Option<String>, Failure> {
    let mut ids = url
        .query_pairs()
        .filter(|(k, _)| k.eq_ignore_ascii_case("studentID"));
    let Some((key, id)) = ids.next() else {
        return Ok(None);
    };
    if key != "studentID" || !valid_id(&id) || ids.next().is_some() {
        return Err(Failure::AmbiguousStudent);
    }
    Ok(Some(id.into_owned()))
}

fn trusted(url: &Url) -> bool {
    let path = url.path();
    url.scheme() == "https"
        && url.host_str() == Some("bars.mpei.ru")
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && !path.contains('%')
        && (path == "/bars_web/"
            || path.starts_with("/bars_web/Auth/")
            || matches!(path, MAIN | SUMMARY | STUDENT | LIST | ACCOUNT_LANDING))
}

fn student_url(path: &str, student: &str) -> Url {
    let mut url = root().join(path).unwrap();
    url.query_pairs_mut().append_pair("studentID", student);
    url
}

impl<T: Transport> Client<T> {
    pub fn new(transport: T) -> Self {
        Self {
            transport,
            jar: CookieStore::default(),
            login: None,
            challenge: None,
            student: None,
            blocked_until: None,
            renewal: None,
        }
    }

    pub fn reset(&mut self) {
        self.login = None;
        self.challenge = None;
        self.student = None;
        self.jar.clear();
        self.renewal = None;
        // Keep the rate-limit deadline across cancel, logout and account switches.
    }

    pub fn has_session(&self) -> bool {
        self.student
            .as_deref()
            .is_some_and(|student| self.has_cookie(student))
    }

    pub fn has_challenge(&self) -> bool {
        self.challenge.is_some()
    }

    pub async fn open_login(&mut self) -> Result<(), Failure> {
        self.reset();
        let page = self.exchange(root(), None, None, false, None).await?;
        self.login = Some(html::form(&page, "Password")?.ok_or(Failure::UnexpectedResponse)?);
        Ok(())
    }

    pub async fn credentials(
        &mut self,
        account: &str,
        password: &str,
        remember: bool,
    ) -> Result<Auth, Failure> {
        self.ensure_ready()?;
        let form = self.login.take().ok_or(Failure::InvalidState)?;
        let mut fields = vec![("Account", account), ("Password", password)];
        if remember {
            fields.push(("RememberMe", "true"));
        }
        let page = self.post(&form, &fields).await?;
        if let Some(challenge) = html::form(&page, "AF2_Code")? {
            self.challenge = Some(challenge);
            return Ok(Auth::NeedsCode);
        }
        if let Some(login) = html::form(&page, "Password")? {
            self.login = Some(login);
            return Err(Failure::CredentialsRejected);
        }
        Ok(Auth::Complete(Box::new(self.accept(page, false).await?)))
    }

    pub async fn request_code(&mut self) -> Result<(), Failure> {
        if self.challenge.is_none() {
            return Err(Failure::InvalidState);
        }
        let mut url = root().join("Auth/JSON_SendAF2_Code").unwrap();
        url.query_pairs_mut()
            .append_pair("tid", "3")
            .append_pair("_", &now_ms().to_string());
        let reply = self.exchange(url, None, Some(root()), true, None).await?;
        if html::form(&reply, "Password")?.is_some() {
            self.reset();
            return Err(Failure::SessionExpired);
        }
        #[derive(Deserialize)]
        struct Delivery {
            success: bool,
        }
        if serde_json::from_str::<Delivery>(&reply.body)
            .map_err(|_| Failure::UnexpectedResponse)?
            .success
        {
            Ok(())
        } else {
            Err(Failure::DeliveryRejected)
        }
    }

    pub async fn confirm(&mut self, code: &str) -> Result<Verified, Failure> {
        self.ensure_ready()?;
        let form = self.challenge.take().ok_or(Failure::InvalidState)?;
        let page = self.post(&form, &[("AF2_Code", code)]).await?;
        if let Some(challenge) = html::form(&page, "AF2_Code")? {
            self.challenge = Some(challenge);
            return Err(Failure::CodeRejected);
        }
        if html::form(&page, "Password")?.is_some() {
            return Err(Failure::SessionExpired);
        }
        self.accept(page, true).await
    }

    pub fn restore(&mut self, session: Session) -> Result<(), Failure> {
        self.reset();
        if !valid_id(&session.student)
            || session.cookies.len() > 64
            || now_ms()
                .checked_sub(session.saved_at)
                .is_none_or(|age| age > 30 * 24 * 60 * 60 * 1000)
        {
            return Err(Failure::InvalidState);
        }
        self.jar =
            CookieStore::from_cookies(session.cookies.into_iter().map(Ok::<_, Failure>), false)?;
        if !self.has_cookie(&session.student) {
            self.reset();
            return Err(Failure::InvalidState);
        }
        self.student = Some(session.student);
        Ok(())
    }

    pub fn take_renewal(&mut self) -> Option<Session> {
        self.renewal.take()
    }

    pub async fn refresh(&mut self) -> Result<Verified, Failure> {
        self.renewal = None;
        let student = self
            .student
            .clone()
            .filter(|student| self.has_cookie(student))
            .ok_or(Failure::InvalidState)?;
        let result = async {
            let main = self
                .get(student_url(MAIN, &student), None, Some(&student))
                .await?;
            self.require_study(&main, MAIN, &student)?;
            let result = self.extract(main, student).await;
            if result.is_ok()
                || matches!(
                    result,
                    Err(Failure::StudentMismatch
                        | Failure::AmbiguousStudent
                        | Failure::UntrustedRoute)
                )
            {
                self.renewal = None;
            }
            result
        }
        .await;
        if matches!(result, Err(Failure::SessionExpired)) {
            self.reset();
        }
        result
    }

    async fn accept(&mut self, mut page: Page, after_code: bool) -> Result<Verified, Failure> {
        let mut expected = None;
        if page.url.path() == MENU {
            if !html::links(&page)
                .iter()
                .any(|url| trusted(url) && url.path() == LIST)
            {
                return Err(Failure::StudentUnavailable);
            }
            let listing = self
                .get(root().join(LIST).unwrap(), Some(page.url), None)
                .await?;
            if listing.url.path() != LIST {
                return Err(Failure::StudentUnavailable);
            }
            let ids = html::scoped_ids(&listing, &[STUDENT])?;
            let student = unique(ids)?;
            page = self
                .get(
                    student_url(STUDENT, &student),
                    Some(listing.url),
                    Some(&student),
                )
                .await?;
            expected = Some(student);
        } else if after_code
            && page.url.path() != MAIN
            && (page.url.path() == ACCOUNT_LANDING
                || page.url.path().starts_with("/bars_web/Auth/"))
        {
            page = self
                .get(root().join(MAIN).unwrap(), Some(root()), None)
                .await?;
        }
        if page.url.path() != MAIN {
            return Err(Failure::UnexpectedResponse);
        }
        let mut observed = html::scoped_ids(&page, &[MAIN, SUMMARY])?;
        observed.extend(student_id(&page.url)?);
        if let Some(student) = &expected
            && student_id(&page.url)?.as_ref() != Some(student)
        {
            return Err(Failure::StudentMismatch);
        }
        self.extract(page, unique(observed)?).await
    }

    fn require_study(&self, page: &Page, path: &str, student: &str) -> Result<(), Failure> {
        if html::form(page, "Password")?.is_some() || html::form(page, "AF2_Code")?.is_some() {
            return Err(Failure::SessionExpired);
        }
        if page.url.path() != path
            || student_id(&page.url)?.as_deref() != Some(student)
            || html::scoped_ids(page, &[MAIN, SUMMARY])?
                .iter()
                .any(|id| id != student)
        {
            return Err(Failure::StudentMismatch);
        }
        Ok(())
    }

    async fn extract(&mut self, main: Page, student: String) -> Result<Verified, Failure> {
        if !self.has_cookie(&student) {
            return Err(Failure::SessionExpired);
        }
        let mut academics = html::marks(&main.body, student.clone())?;
        // A verified, previously authenticated Main can renew cookies even
        // when Summary is temporarily unavailable. Never publish partial grades.
        if self.student.as_deref() == Some(&student) {
            self.renewal = Some(self.session(&student));
        }
        let report = self
            .get(
                student_url(SUMMARY, &student),
                Some(main.url),
                Some(&student),
            )
            .await?;
        self.require_study(&report, SUMMARY, &student)?;
        academics.summary = html::summary(&report.body, &academics.semester)?;
        if !academics.valid() {
            return Err(Failure::MalformedRecords);
        }
        if !self.has_cookie(&student) {
            return Err(Failure::SessionExpired);
        }
        let session = self.session(&student);
        self.student = Some(student);
        Ok(Verified { academics, session })
    }

    fn session(&self, student: &str) -> Session {
        Session {
            student: student.to_owned(),
            saved_at: now_ms(),
            cookies: self.jar.iter_unexpired().cloned().collect(),
        }
    }

    fn has_cookie(&self, student: &str) -> bool {
        self.jar
            .get_request_values(&student_url(MAIN, student))
            .any(|(name, value)| name == "ses_bars" && !value.is_empty())
    }

    async fn get(
        &mut self,
        url: Url,
        referer: Option<Url>,
        student: Option<&str>,
    ) -> Result<Page, Failure> {
        self.exchange(url, None, referer, false, student).await
    }

    async fn post(&mut self, form: &Form, values: &[(&str, &str)]) -> Result<Page, Failure> {
        let mut fields = Vec::new();
        let set_remember = values.iter().any(|(name, _)| *name == "RememberMe");
        fields.extend(
            form.hidden
                .iter()
                .filter(|(name, _)| !values.iter().any(|(k, _)| *k == name))
                .cloned(),
        );
        fields.extend(values.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        if set_remember {
            fields.extend(
                form.hidden
                    .iter()
                    .filter(|(k, _)| k == "RememberMe")
                    .cloned(),
            );
        }
        self.exchange(form.action.clone(), Some(fields), Some(root()), false, None)
            .await
    }

    fn ensure_ready(&self) -> Result<(), Failure> {
        if self
            .blocked_until
            .is_some_and(|deadline| Instant::now() < deadline)
        {
            return Err(Failure::RateLimited);
        }
        Ok(())
    }

    async fn exchange(
        &mut self,
        mut url: Url,
        mut fields: Option<Vec<(String, String)>>,
        referer: Option<Url>,
        ajax: bool,
        expected: Option<&str>,
    ) -> Result<Page, Failure> {
        self.ensure_ready()?;
        for _ in 0..6 {
            if !trusted(&url) {
                return Err(Failure::UntrustedRoute);
            }
            if matches!(url.path(), MAIN | SUMMARY | STUDENT) {
                let found = student_id(&url)?;
                if expected.is_some() && found.as_deref() != expected {
                    return Err(Failure::StudentMismatch);
                }
            }
            let mut matching = self.jar.matches(&url);
            matching.sort_by_key(|cookie| std::cmp::Reverse(cookie.path.as_ref().len()));
            let cookies = matching
                .iter()
                .map(|cookie| format!("{}={}", cookie.name(), cookie.value()))
                .collect::<Vec<_>>()
                .join("; ");
            let is_post = fields.is_some();
            let response = self
                .transport
                .send(Request {
                    url: url.clone(),
                    referer: referer.clone(),
                    fields: fields.take().unwrap_or_default(),
                    is_post,
                    cookies,
                    ajax,
                })
                .await?;
            if response.set_cookie.len() > 64 {
                return Err(Failure::Oversize);
            }
            for cookie in response.set_cookie {
                if cookie.len() > 8192 {
                    return Err(Failure::Oversize);
                }
                // Only this application's fixed origin can ever receive cookies.
                let _ = self.jar.parse(&cookie, &url);
            }
            if self.jar.iter_any().count() > 64 {
                return Err(Failure::Oversize);
            }
            match response.status {
                301..=303 => {
                    let location = response.location.ok_or(Failure::BadRedirect)?;
                    url = url.join(&location).map_err(|_| Failure::BadRedirect)?;
                }
                // Never replay a credential/code POST even on a method-preserving redirect.
                307 | 308 if !is_post => {
                    let location = response.location.ok_or(Failure::BadRedirect)?;
                    url = url.join(&location).map_err(|_| Failure::BadRedirect)?;
                }
                429 => {
                    self.blocked_until = Some(
                        Instant::now()
                            + Duration::from_secs(
                                response.retry_after.unwrap_or(60).clamp(1, 2_592_000),
                            ),
                    );
                    return Err(Failure::RateLimited);
                }
                401 | 403 => return Err(Failure::AccessDenied),
                200..=299 if !response.body.is_empty() => {
                    return Ok(Page {
                        url,
                        body: response.body,
                    });
                }
                200..=299 => return Err(Failure::UnexpectedResponse),
                300..=399 => return Err(Failure::BadRedirect),
                code => return Err(Failure::Http(code)),
            }
        }
        Err(Failure::BadRedirect)
    }
}

fn unique(mut ids: BTreeSet<String>) -> Result<String, Failure> {
    if ids.len() > 1 {
        return Err(Failure::AmbiguousStudent);
    }
    ids.pop_first().ok_or(Failure::StudentUnavailable)
}
