use super::{Failure, HttpContext, HttpProfile, HttpProtocol, NetworkFailure, ROOT, trusted};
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

    fn last_http_context(&self) -> Option<HttpContext> {
        None
    }
}

pub struct Https {
    client: reqwest::Client,
    status: Option<u16>,
    network: Option<NetworkFailure>,
    context: HttpContext,
}

impl Https {
    pub fn new() -> Result<Self, Failure> {
        let profile = selected_profile();
        builder(profile)
            .build()
            .map(|client| Self {
                client,
                status: None,
                network: None,
                context: HttpContext {
                    profile,
                    protocol: None,
                    https_proxy_env_present: env_present(&[
                        "HTTPS_PROXY",
                        "https_proxy",
                        "ALL_PROXY",
                        "all_proxy",
                    ]),
                    no_proxy_env_present: env_present(&["NO_PROXY", "no_proxy"]),
                },
            })
            .map_err(|_| Failure::Network)
    }
}

fn selected_profile() -> HttpProfile {
    #[cfg(feature = "bars-transport-diagnostics")]
    if let Ok(name) = std::env::var("MPEI_BARS_HTTP_PROFILE") {
        return match name.as_str() {
            "accept" => HttpProfile::Accept,
            "user-agent" => HttpProfile::UserAgent,
            "gzip" => HttpProfile::Gzip,
            "http2" => HttpProfile::Http2,
            "standard" => HttpProfile::Standard,
            _ => HttpProfile::Baseline,
        };
    }
    HttpProfile::Baseline
}

fn builder(profile: HttpProfile) -> reqwest::ClientBuilder {
    let builder = reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(7))
        .timeout(Duration::from_secs(25));
    let builder = if matches!(profile, HttpProfile::Http2 | HttpProfile::Standard) {
        builder
    } else {
        builder.http1_only()
    };
    let builder = if matches!(profile, HttpProfile::Gzip | HttpProfile::Standard) {
        builder
    } else {
        builder.no_gzip()
    };
    if matches!(profile, HttpProfile::UserAgent | HttpProfile::Standard) {
        builder.user_agent(concat!("MPEI-Lite-Win/", env!("CARGO_PKG_VERSION")))
    } else {
        builder
    }
}

fn prepare(
    client: &reqwest::Client,
    profile: HttpProfile,
    request: Request,
) -> Result<reqwest::RequestBuilder, Failure> {
    let mut send = if request.is_post {
        client
            .post(request.url)
            .form(&request.fields)
            .header(header::ORIGIN, ROOT.trim_end_matches("/bars_web/"))
    } else {
        client.get(request.url)
    };
    send = send.header(
        header::ACCEPT,
        if request.ajax {
            "application/json, */*; q=0.1"
        } else if matches!(profile, HttpProfile::Accept | HttpProfile::Standard) {
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"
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
    Ok(send)
}

impl Transport for Https {
    async fn send(&mut self, request: Request) -> Result<Response, Failure> {
        self.status = None;
        self.network = None;
        self.context.protocol = None;
        if !trusted(&request.url) || request.referer.as_ref().is_some_and(|url| !trusted(url)) {
            return Err(Failure::UntrustedRoute);
        }
        self.send_trusted(request).await
    }

    fn last_response_status(&self) -> Option<u16> {
        self.status
    }

    fn last_network_failure(&self) -> Option<NetworkFailure> {
        self.network
    }

    fn last_http_context(&self) -> Option<HttpContext> {
        Some(self.context)
    }
}

impl Https {
    async fn send_trusted(&mut self, request: Request) -> Result<Response, Failure> {
        let send = prepare(&self.client, self.context.profile, request)?;
        let mut response = send
            .send()
            .await
            .map_err(|error| self.network_error(error))?;
        let status = response.status().as_u16();
        self.status = Some(status);
        self.context.protocol = Some(match response.version() {
            reqwest::Version::HTTP_10 => HttpProtocol::Http10,
            reqwest::Version::HTTP_11 => HttpProtocol::Http11,
            reqwest::Version::HTTP_2 => HttpProtocol::Http2,
            reqwest::Version::HTTP_3 => HttpProtocol::Http3,
            _ => HttpProtocol::Other,
        });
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

    fn network_error(&mut self, error: reqwest::Error) -> Failure {
        use std::error::Error as _;
        self.network = Some(classify(
            error.is_timeout(),
            error.is_dns(),
            error.is_connect(),
            error.source(),
        ));
        Failure::Network
    }
}

fn env_present(names: &[&str]) -> bool {
    names
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
}

fn classify(
    timeout: bool,
    dns: bool,
    connecting: bool,
    mut source: Option<&(dyn std::error::Error + 'static)>,
) -> NetworkFailure {
    if timeout {
        return NetworkFailure::Timeout;
    }
    if dns {
        return NetworkFailure::Dns;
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
        source = cause.source();
    }
    if connecting {
        NetworkFailure::Connection
    } else {
        NetworkFailure::Other
    }
}

#[cfg(all(test, feature = "bars-transport-diagnostics"))]
mod diagnostic_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    #[test]
    fn diagnostic_html_accept_matches_the_pinned_android_client() {
        let profile = HttpProfile::Accept;
        let request = prepare(&builder(profile).build().unwrap(), profile, login_request())
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(
            request.headers()[header::ACCEPT],
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"
        );
    }

    pub(super) fn login_request() -> Request {
        Request {
            url: Url::parse(ROOT).unwrap(),
            referer: None,
            fields: Vec::new(),
            is_post: false,
            cookies: String::new(),
            ajax: false,
        }
    }

    #[tokio::test]
    async fn proxy_connect_403_is_not_reported_as_a_login_page_response() {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
        };
        let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = proxy.local_addr().unwrap();
        let listener = std::thread::spawn(move || {
            let (mut socket, _) = proxy.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&mut socket);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.starts_with("CONNECT bars.mpei.ru:443 "));
            loop {
                line.clear();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
            }
            socket
                .write_all(
                    b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .unwrap();
        });
        // The proxy is a synthetic loopback listener that never opens an
        // upstream connection. This test does not change application settings.
        let mut transport = Https {
            client: builder(HttpProfile::Baseline)
                .proxy(reqwest::Proxy::https(format!("http://{address}")).unwrap())
                .build()
                .unwrap(),
            status: None,
            network: None,
            context: HttpContext {
                profile: HttpProfile::Baseline,
                protocol: None,
                https_proxy_env_present: false,
                no_proxy_env_present: false,
            },
        };
        let returned = transport
            .send(Request {
                url: Url::parse(ROOT).unwrap(),
                referer: None,
                fields: Vec::new(),
                is_post: false,
                cookies: String::new(),
                ajax: false,
            })
            .await;
        assert_eq!(returned.err(), Some(Failure::Network));
        assert_eq!(transport.last_response_status(), None);
        assert_eq!(transport.context.protocol, None);
        assert_eq!(
            transport.last_network_failure(),
            Some(NetworkFailure::Connection)
        );
        listener.join().unwrap();
    }

    #[test]
    fn network_categories_use_fixed_metadata_not_raw_error_text() {
        let connection = io::Error::other("sensitive connection fixture");
        assert_eq!(classify(false, true, true, None), NetworkFailure::Dns);
        assert_eq!(
            classify(
                false,
                false,
                true,
                Some(&io::Error::from_raw_os_error(11001))
            ),
            NetworkFailure::Dns
        );
        assert_eq!(classify(true, true, true, None), NetworkFailure::Timeout);
        assert_eq!(
            classify(false, false, true, Some(&connection)),
            NetworkFailure::Connection
        );
        assert_eq!(
            classify(false, false, false, Some(&connection)),
            NetworkFailure::Other
        );

        // A completely in-memory stream ends during the TLS handshake; no DNS,
        // TCP, certificate trust overrides or real BARS access are required.
        let connector = native_tls::TlsConnector::new().unwrap();
        let tls = match connector.connect("synthetic.invalid", io::Cursor::new(Vec::<u8>::new())) {
            Err(native_tls::HandshakeError::Failure(failure)) => failure,
            _ => panic!("expected an in-memory TLS handshake failure"),
        };
        assert_eq!(
            classify(false, false, true, Some(&tls)),
            NetworkFailure::Tls
        );
    }
}
