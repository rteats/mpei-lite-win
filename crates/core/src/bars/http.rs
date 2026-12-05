use super::{Failure, ROOT, trusted};
use reqwest::{Url, header};
use std::{
    future::Future,
    time::{Duration, SystemTime},
};

pub struct Request {
    pub url: Url,
    pub referer: Option<Url>,
    pub fields: Vec<(String, String)>,
    pub is_post: bool,
    pub cookies: String,
    pub ajax: bool,
}

pub struct Response {
    pub status: u16,
    pub body: String,
    pub location: Option<String>,
    pub set_cookie: Vec<String>,
    pub retry_after: Option<u64>,
}

pub trait Transport: Send {
    fn send(&mut self, request: Request) -> impl Future<Output = Result<Response, Failure>> + Send;
}

pub struct Https(reqwest::Client);

impl Https {
    pub fn new() -> Result<Self, Failure> {
        reqwest::Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(7))
            .timeout(Duration::from_secs(25))
            .build()
            .map(Self)
            .map_err(|_| Failure::Network)
    }
}

impl Transport for Https {
    async fn send(&mut self, request: Request) -> Result<Response, Failure> {
        if !trusted(&request.url) || request.referer.as_ref().is_some_and(|url| !trusted(url)) {
            return Err(Failure::UntrustedRoute);
        }
        let mut send = if request.is_post {
            self.0
                .post(request.url)
                .form(&request.fields)
                .header(header::ORIGIN, ROOT.trim_end_matches("/bars_web/"))
        } else {
            self.0.get(request.url)
        };
        send = send.header(
            header::ACCEPT,
            if request.ajax {
                "application/json, */*; q=0.1"
            } else {
                "text/html,application/xhtml+xml"
            },
        );
        if request.ajax {
            send = send.header("X-Requested-With", "XMLHttpRequest");
        }
        if let Some(referer) = request.referer {
            send = send.header(header::REFERER, referer.as_str());
        }
        if !request.cookies.is_empty() {
            let mut value = header::HeaderValue::from_str(&request.cookies)
                .map_err(|_| Failure::UnexpectedResponse)?;
            value.set_sensitive(true);
            send = send.header(header::COOKIE, value);
        }
        let mut response = send.send().await.map_err(|_| Failure::Network)?;
        let status = response.status().as_u16();
        let headers = response.headers();
        let mut result = Response {
            status,
            body: String::new(),
            location: headers
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned),
            retry_after: headers
                .get(header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| {
                    v.parse().ok().or_else(|| {
                        let until = httpdate::parse_http_date(v).ok()?;
                        Some(
                            until
                                .duration_since(SystemTime::now())
                                .unwrap_or_default()
                                .as_secs()
                                .saturating_add(1),
                        )
                    })
                }),
            set_cookie: headers
                .get_all(header::SET_COOKIE)
                .iter()
                .take(65)
                .filter_map(|v| v.to_str().ok())
                .map(str::to_owned)
                .collect(),
        };
        if (200..300).contains(&status) {
            const MAX: usize = 1_000_000;
            if response.content_length().is_some_and(|n| n > MAX as u64) {
                return Err(Failure::Oversize);
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|_| Failure::Network)? {
                if bytes.len() + chunk.len() > MAX {
                    return Err(Failure::Oversize);
                }
                bytes.extend_from_slice(&chunk);
            }
            result.body = String::from_utf8(bytes).map_err(|_| Failure::UnexpectedResponse)?;
        }
        Ok(result)
    }
}
