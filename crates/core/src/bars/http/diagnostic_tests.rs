use super::{tests::login_request, *};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::TcpListener,
};

// Loopback TLS only. The synthetic CA is trusted by this test client
// alone. Production builders never add this CA or relax trust.
async fn exchange(
    profile: HttpProfile,
    handle: impl FnOnce(native_tls::TlsStream<std::net::TcpStream>) + Send + 'static,
) -> (Result<Response, Failure>, HttpContext) {
    let loopback = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = loopback.local_addr().unwrap();
    loopback.set_nonblocking(true).unwrap();
    let identity = native_tls::Identity::from_pkcs12(
        include_bytes!("../../../tests/fixtures/bars-transport/localhost.p12"),
        "loopback-fixture",
    )
    .unwrap();
    let acceptor = native_tls::TlsAcceptor::builder(identity)
        .accept_alpn(&["h2", "http/1.1"])
        .build()
        .unwrap();
    let server = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let socket = loop {
            match loopback.accept() {
                Ok((socket, _)) => break socket,
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                    assert!(std::time::Instant::now() < deadline, "no test connection");
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(err) => panic!("test accept: {err}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        socket
            .set_write_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let stream = acceptor.accept(socket).unwrap();
        handle(stream);
    });
    let root = reqwest::Certificate::from_pem(include_bytes!(
        "../../../tests/fixtures/bars-transport/root.pem"
    ))
    .unwrap();
    let mut transport = Https {
        client: builder(profile)
            .add_root_certificate(root)
            .no_proxy()
            .resolve("localhost", addr)
            .build()
            .unwrap(),
        status: None,
        network: None,
        context: HttpContext {
            profile,
            protocol: None,
            https_proxy_env_present: false,
            no_proxy_env_present: false,
        },
    };
    let mut request = login_request();
    request.url = Url::parse(&format!("https://localhost:{}/bars_web/", addr.port())).unwrap();
    // The public send path's production origin allowlist is unchanged.
    let response = transport.send_trusted(request).await;
    server.join().unwrap();
    (response, transport.context)
}

fn headers(stream: &mut impl Read) -> String {
    let mut request = String::new();
    let mut reader = BufReader::new(stream);
    loop {
        let n = reader.read_line(&mut request).unwrap();
        assert!(n > 0 && request.len() <= 8192);
        if n == 2 && request.ends_with("\r\n\r\n") {
            break;
        }
    }
    assert!(request.starts_with("GET /bars_web/ HTTP/1.1\r\n"));
    request.to_ascii_lowercase()
}

#[tokio::test]
async fn accept_and_user_agent_are_independent_on_the_wire() {
    for profile in [
        HttpProfile::Baseline,
        HttpProfile::Accept,
        HttpProfile::UserAgent,
    ] {
        let (result, context) = exchange(profile, move |mut stream| {
            let headers = headers(&mut stream);
            let html_types =
                "accept: text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";
            assert_eq!(headers.contains(html_types), profile == HttpProfile::Accept);
            assert_eq!(
                headers.contains(concat!(
                    "user-agent: mpei-lite-win/",
                    env!("CARGO_PKG_VERSION"),
                    "\r\n"
                )),
                profile == HttpProfile::UserAgent
            );
            assert!(!headers.contains("accept-encoding:") && !headers.contains("cookie:"));
            stream
                .write_all(
                    b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .unwrap();
        })
        .await;
        assert_eq!(result.unwrap().status, 403);
        assert_eq!(context.profile, profile);
        assert_eq!(context.protocol, Some(HttpProtocol::Http11));
    }
}

#[tokio::test]
async fn gzip_is_decoded_with_the_same_body_limit() {
    for (fixture, expected) in [
        (
            include_bytes!("../../../tests/fixtures/bars-transport/body.gz").as_slice(),
            Ok("synthetic HTML"),
        ),
        (
            include_bytes!("../../../tests/fixtures/bars-transport/oversize.gz").as_slice(),
            Err(Failure::Oversize),
        ),
    ] {
        let (result, context) = exchange(HttpProfile::Gzip, move |mut stream| {
            let headers = headers(&mut stream);
            assert!(headers.contains("accept-encoding: gzip\r\n"));
            assert!(!headers.contains("application/xml") && !headers.contains("user-agent:"));
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", fixture.len()).unwrap();
            stream.write_all(fixture).unwrap();
        }).await;
        assert_eq!(
            result.as_ref().map(|r| r.body.as_str()).map_err(|e| *e),
            expected
        );
        assert_eq!(context.protocol, Some(HttpProtocol::Http11));
    }
}

#[tokio::test]
async fn http2_is_negotiated_by_native_tls_and_a_denial_is_reported() {
    for profile in [HttpProfile::Http2, HttpProfile::Standard] {
        let (result, context) = exchange(profile, |mut stream| {
            assert_eq!(
                stream.negotiated_alpn().unwrap().as_deref(),
                Some(b"h2".as_slice())
            );
            let mut preface = [0; 24];
            stream.read_exact(&mut preface).unwrap();
            assert_eq!(&preface, b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n");
            // Empty server SETTINGS, then :status 403 on the first
            // request stream (HPACK literal using indexed name :status).
            stream.write_all(&[0, 0, 0, 4, 0, 0, 0, 0, 0]).unwrap();
            loop {
                let mut frame = [0; 9];
                stream.read_exact(&mut frame).unwrap();
                let len = (usize::from(frame[0]) << 16)
                    | (usize::from(frame[1]) << 8)
                    | usize::from(frame[2]);
                assert!(len <= 16_384);
                stream.read_exact(&mut vec![0; len]).unwrap();
                if frame[3] == 1 {
                    assert_eq!(&frame[5..], &[0, 0, 0, 1]);
                    stream
                        .write_all(&[0, 0, 5, 1, 5, 0, 0, 0, 1, 8, 3, b'4', b'0', b'3'])
                        .unwrap();
                    break;
                }
            }
        })
        .await;
        assert_eq!(result.unwrap().status, 403);
        assert_eq!(context.profile, profile);
        assert_eq!(context.protocol, Some(HttpProtocol::Http2));
    }
}
