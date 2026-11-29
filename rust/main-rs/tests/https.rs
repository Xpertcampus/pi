//! The slice's transport against a local TLS server and a CONNECT proxy (`slice::http`).
//! `tests/tls` holds a test CA and a leaf for `localhost` and `127.0.0.1` it signed.

use std::sync::Arc;

use main_rs::port::slice::http::{self, Error};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TLS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/tls");
const REPLY: &str = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: 18\r\n\r\ndata: {\"a\":1}\n\nx\n\n";

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

fn env(vars: Vec<(&'static str, String)>) -> impl Fn(&str) -> Option<String> {
    move |name| {
        vars.iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.clone())
    }
}

/// Reads one request head and body; returns the head.
async fn read_request(stream: &mut (impl AsyncReadExt + Unpin)) -> String {
    let mut data = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = stream.read(&mut buf).await.unwrap();
        data.extend_from_slice(&buf[..n]);
        let text = String::from_utf8_lossy(&data).to_string();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let length: usize = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length: "))
                .map_or(0, |v| v.parse().unwrap());
            if n == 0 || body.len() >= length {
                return head.to_string();
            }
        }
    }
}

/// A TLS server with the test leaf, answering one request with [`REPLY`]; yields its head.
async fn tls_server() -> (u16, tokio::task::JoinHandle<String>) {
    let certs = CertificateDer::pem_file_iter(format!("{TLS}/leaf.pem"))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let key = PrivateKeyDer::from_pem_file(format!("{TLS}/leaf.key")).unwrap();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let Ok(mut tls) = acceptor.accept(socket).await else {
            return String::new();
        };
        let head = read_request(&mut tls).await;
        tls.write_all(REPLY.as_bytes()).await.unwrap();
        tls.shutdown().await.unwrap();
        head
    });
    (port, task)
}

/// A CONNECT proxy for one tunnel; yields the CONNECT head.
async fn proxy() -> (u16, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        let (mut client, _) = listener.accept().await.unwrap();
        let head = read_request(&mut client).await;
        let target = head.split_whitespace().nth(1).unwrap().to_string();
        let mut upstream = TcpStream::connect(target).await.unwrap();
        client
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .await
            .unwrap();
        let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
        head
    });
    (port, task)
}

async fn post(route: &http::Route) -> Result<Vec<String>, Error> {
    let conn = route.connect().await?;
    let mut response = conn
        .post(
            "/chat/completions",
            &[("accept", "application/json")],
            "{}".into(),
        )
        .await?;
    assert_eq!(response.status, 200);
    let mut lines = Vec::new();
    loop {
        let read = response.lines(true).await.unwrap();
        lines.extend(read.lines);
        if read.ended {
            return Ok(lines);
        }
    }
}

#[test]
fn https_with_node_extra_ca_certs() {
    runtime().block_on(async {
        let (port, server) = tls_server().await;
        let extra = env(vec![("NODE_EXTRA_CA_CERTS", format!("{TLS}/ca.pem"))]);
        let route = http::route(&format!("https://localhost:{port}/v1/"), &extra).unwrap();
        let lines = post(&route).await.unwrap();
        assert_eq!(lines, ["data: {\"a\":1}", "", "x", ""]);
        let head = server.await.unwrap();
        assert!(
            head.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"),
            "{head}"
        );
        assert!(
            head.contains(&format!("host: localhost:{port}\r\n")),
            "{head}"
        );
    });
}

#[test]
fn untrusted_certificates_are_left_to_the_original() {
    runtime().block_on(async {
        let (port, _server) = tls_server().await;
        // Mozilla's roots only: the test CA is unknown. Node words this
        // `unable to verify the first certificate; ... (UNABLE_TO_VERIFY_LEAF_SIGNATURE)`,
        // which the port does not reproduce, so nothing is sent and a first request declines.
        let route = http::route(&format!("https://127.0.0.1:{port}/v1"), &env(vec![])).unwrap();
        match route.connect().await {
            Err(Error::Unworded(why)) => assert!(why.starts_with("TLS: "), "{why}"),
            other => panic!("{:?}", other.err()),
        }
    });
}

#[test]
fn https_through_a_connect_proxy() {
    runtime().block_on(async {
        let (port, server) = tls_server().await;
        let (proxy_port, proxy) = proxy().await;
        let vars = env(vec![
            ("NODE_EXTRA_CA_CERTS", format!("{TLS}/ca.pem")),
            ("HTTPS_PROXY", format!("http://user:pw@127.0.0.1:{proxy_port}")),
        ]);
        let route = http::route(&format!("https://127.0.0.1:{port}/v1"), &vars).unwrap();
        assert_eq!(post(&route).await.unwrap()[0], "data: {\"a\":1}");
        let connect = proxy.await.unwrap();
        // undici's CONNECT head, in its order (`proxy-authorization` from the URL's credentials).
        assert_eq!(
            connect,
            format!(
                "CONNECT 127.0.0.1:{port} HTTP/1.1\r\nhost: 127.0.0.1:{port}\r\nconnection: close\r\nproxy-authorization: Basic dXNlcjpwdw==\r\nproxy-connection: keep-alive"
            )
        );
        assert!(server.await.unwrap().starts_with("POST /v1/chat/completions "));
    });
}

#[test]
fn http_origins_are_tunneled_too() {
    runtime().block_on(async {
        // proxyTunnel: true: a plain-http origin also goes through CONNECT.
        let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = origin.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut socket, _) = origin.accept().await.unwrap();
            let head = read_request(&mut socket).await;
            socket.write_all(REPLY.as_bytes()).await.unwrap();
            head
        });
        let (proxy_port, proxy) = proxy().await;
        let vars = env(vec![(
            "HTTP_PROXY",
            format!("http://127.0.0.1:{proxy_port}"),
        )]);
        let route = http::route(&format!("http://127.0.0.1:{port}"), &vars).unwrap();
        assert_eq!(post(&route).await.unwrap()[0], "data: {\"a\":1}");
        assert!(
            proxy
                .await
                .unwrap()
                .starts_with(&format!("CONNECT 127.0.0.1:{port} HTTP/1.1\r\n"))
        );
        // The origin sees the origin-form path, not the absolute URL plain proxying would send.
        assert!(
            server
                .await
                .unwrap()
                .starts_with("POST /chat/completions HTTP/1.1\r\n")
        );
    });
}

#[test]
fn proxy_refusing_the_tunnel() {
    runtime().block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut client, _) = listener.accept().await.unwrap();
            read_request(&mut client).await;
            client
                .write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n")
                .await
                .unwrap();
        });
        let vars = env(vec![(
            "HTTP_PROXY",
            format!("http://127.0.0.1:{proxy_port}"),
        )]);
        let route = http::route("http://127.0.0.1:48998/v1", &vars).unwrap();
        assert_eq!(
            route.connect().await.err().unwrap(),
            Error::Cause(
                "Proxy response (502) !== 200 when HTTP Tunneling (UND_ERR_ABORTED)".into()
            )
        );
    });
}
