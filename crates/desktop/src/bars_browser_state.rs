//! Small DPAPI payload for an isolated WebView2 session. Never handed to the
//! native HTTPS client. These types intentionally do not implement Debug.
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroize;

pub(crate) const MAX_COOKIES: usize = 64;
const MAX_PAYLOAD: usize = 32_000;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BrowserCookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    pub expires: Option<f64>,
    pub http_only: bool,
    pub same_site: SameSite,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub(crate) enum SameSite {
    Lax,
    Strict,
}

impl Drop for BrowserCookie {
    fn drop(&mut self) {
        self.value.zeroize();
    }
}

impl BrowserCookie {
    pub fn valid(&self) -> bool {
        matches!(self.domain.as_str(), "bars.mpei.ru" | ".bars.mpei.ru")
            && !self.name.is_empty()
            && self
                .name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
            && self.path.starts_with('/')
            && self.path.bytes().all(|b| b.is_ascii_graphic() && b != b';')
            && self
                .value
                .bytes()
                .all(|b| matches!(b, b'!' | b'#'..=b'+' | b'-'..=b':' | b'<'..=b'[' | b']'..=b'~'))
            && self.name.len() + self.value.len() <= 4096
            && self.path.len() <= 1024
            && self
                .expires
                .is_none_or(|value| value.is_finite() && value > 0.0)
    }

    pub fn live(&self) -> bool {
        self.expires.is_none_or(|expires| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .is_ok_and(|now| now.as_secs_f64() < expires)
        })
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BrowserCookies(pub Vec<BrowserCookie>);

impl BrowserCookies {
    pub fn valid(&self) -> bool {
        let mut keys = std::collections::BTreeSet::new();
        !self.0.is_empty()
            && self.0.len() <= MAX_COOKIES
            && self
                .0
                .iter()
                .all(|c| c.valid() && keys.insert((&c.name, &c.domain, &c.path)))
            && self
                .0
                .iter()
                .map(|c| c.name.len() + c.value.len() + c.domain.len() + c.path.len() + 128)
                .sum::<usize>()
                <= MAX_PAYLOAD
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct BrowserState {
    pub cookies: Option<BrowserCookies>,
}

impl BrowserState {
    pub fn refresh_cookies(&self) -> Option<BrowserCookies> {
        self.cookies.as_ref().and_then(|saved| {
            let live = BrowserCookies(
                saved
                    .0
                    .iter()
                    .filter(|cookie| cookie.live())
                    .cloned()
                    .collect(),
            );
            live.valid().then_some(live)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_never_widens_origin_or_revives_past_expiration() {
        let session = BrowserCookie {
            name: "test".into(),
            value: "synthetic".into(),
            domain: "bars.mpei.ru".into(),
            path: "/bars_web/".into(),
            expires: None,
            http_only: true,
            same_site: SameSite::Strict,
        };
        let mut expired = session.clone();
        expired.name = "expired".into();
        expired.expires = Some(1.0);
        let saved = BrowserState {
            cookies: Some(BrowserCookies(vec![expired, session.clone()])),
        };
        let live = saved.refresh_cookies().unwrap();
        assert_eq!(live.0.len(), 1);
        assert_eq!(live.0[0].name, "test");
        assert!(live.0[0].http_only && matches!(live.0[0].same_site, SameSite::Strict));
        let mut foreign = session;
        foreign.domain = ".mpei.ru".into();
        assert!(!BrowserCookies(vec![foreign]).valid());
    }
}
