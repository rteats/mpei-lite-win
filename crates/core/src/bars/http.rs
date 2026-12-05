use super::{Failure, NetworkFailure, ROOT, trusted};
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

    fn last_response_status(&self) -> Option<u16> {
        None
    }

    fn last_network_failure(&self) -> Option<NetworkFailure> {
        None
    }
}

pub struct Https {
    client: reqwest::Client,
    status: Option<u16>,
    network: Option<NetworkFailure>,
}

impl Https {
    pub fn new() -> Result<Self, Failure> {
        reqwest::Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(7))
            .timeout(Duration::from_secs(25))
            .build()
            .map(|client| Self {
                client,
                status: None,
                network: None,
            })
            .map_err(|_| Failure::Network)
    }
}

impl Transport for Https {
    async fn send(&mut self, request: Request) -> Result<Response, Failure> {
        self.status = None;
        self.network = None;
        if !trusted(&request.url) || request.referer.as_ref().is_some_and(|url| !trusted(url)) {
            return Err(Failure::UntrustedRoute);
        }
        let mut send = if request.is_post {
            self.client
                .post(request.url)
                .form(&request.fields)
                .header(header::ORIGIN, ROOT.trim_end_matches("/bars_web/"))
        } else {
            self.client.get(request.url)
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
        let mut response = send
            .send()
            .await
            .map_err(|error| self.network_error(error))?;
        let status = response.status().as_u16();
        self.status = Some(status);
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
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|error| self.network_error(error))?
            {
                if bytes.len() + chunk.len() > MAX {
                    return Err(Failure::Oversize);
                }
                bytes.extend_from_slice(&chunk);
            }
            result.body = String::from_utf8(bytes).map_err(|_| Failure::UnexpectedResponse)?;
        }
        Ok(result)
    }

    fn last_response_status(&self) -> Option<u16> {
        self.status
    }

    fn last_network_failure(&self) -> Option<NetworkFailure> {
        self.network
    }
}

impl Https {
    fn network_error(&mut self, error: reqwest::Error) -> Failure {
        use std::error::Error as _;
        self.network = Some(classify(
            error.is_timeout(),
            error.is_connect(),
            error.source(),
        ));
        Failure::Network
    }
}

fn classify(
    timeout: bool,
    connecting: bool,
    mut source: Option<&(dyn std::error::Error + 'static)>,
) -> NetworkFailure {
    if timeout {
        return NetworkFailure::Timeout;
    }
    while let Some(cause) = source {
        if cause.is::<native_tls::Error>() {
            return NetworkFailure::Tls;
        }
        if let Some(io) = cause.downcast_ref::<std::io::Error>() {
            if io.kind() == std::io::ErrorKind::TimedOut {
                return NetworkFailure::Timeout;
            }
            if matches!(io.raw_os_error(), Some(11001..=11004)) {
                return NetworkFailure::Dns;
            }
        }
        // hyper-util's pinned GAI connector wraps resolver errors with this
        // fixed label. The source text is only compared, never recorded.
        if connecting && cause.to_string() == "dns error" {
            return NetworkFailure::Dns;
        }
        source = cause.source();
    }
    if connecting {
        NetworkFailure::Connection
    } else {
        NetworkFailure::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fmt, io};

    #[derive(Debug)]
    struct ResolverError;
    impl fmt::Display for ResolverError {
        fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
            out.write_str("dns error")
        }
    }
    impl std::error::Error for ResolverError {}

    #[test]
    fn network_categories_use_fixed_metadata_not_raw_error_text() {
        let connection = io::Error::other("sensitive connection fixture");
        assert_eq!(
            classify(false, true, Some(&ResolverError)),
            NetworkFailure::Dns
        );
        assert_eq!(
            classify(false, true, Some(&io::Error::from_raw_os_error(11001))),
            NetworkFailure::Dns
        );
        assert_eq!(
            classify(true, true, Some(&ResolverError)),
            NetworkFailure::Timeout
        );
        assert_eq!(
            classify(false, true, Some(&connection)),
            NetworkFailure::Connection
        );
        assert_eq!(
            classify(false, false, Some(&connection)),
            NetworkFailure::Other
        );

        // A completely in-memory stream ends during the TLS handshake; no DNS,
        // TCP, certificate trust overrides or real BARS access are required.
        let connector = native_tls::TlsConnector::new().unwrap();
        let tls = match connector.connect("synthetic.invalid", io::Cursor::new(Vec::<u8>::new())) {
            Err(native_tls::HandshakeError::Failure(failure)) => failure,
            _ => panic!("expected an in-memory TLS handshake failure"),
        };
        assert_eq!(classify(false, true, Some(&tls)), NetworkFailure::Tls);
    }
}
