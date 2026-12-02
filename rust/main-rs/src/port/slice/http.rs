//! The transport of provider requests: `fetch` on the dispatcher that
//! `packages/coding-agent/src/core/http-dispatcher.ts` installs (undici's `EnvHttpProxyAgent`
//! with `proxyTunnel: true` and `allowH2: false`, from `undici/lib/dispatcher/env-http-proxy-agent.js`
//! and `proxy-agent.js`), Node's TLS trust store, and the connection failures as the SDKs report
//! them after `Connection error.`.
//!
//! API (provider-neutral: a POST with headers whose response is read as lines):
//! - [`proxy_env_ok`]`(env)`: whether the proxy variables are ones this port reads as undici
//!   does. The original builds its proxy agents at startup and crashes on a proxy URL `new URL`
//!   rejects, whatever the command, so the caller runs the original otherwise.
//! - [`route`]`(base_url, env) -> Result<Route, String>`: what is decided before any request:
//!   the origin, the proxy (`http_proxy ?? HTTP_PROXY`, `https_proxy ?? HTTPS_PROXY` falling back
//!   to the http one, `no_proxy ?? NO_PROXY`) and for https the trust store: the webpki roots
//!   (Mozilla's list, as Node bundles it) plus `NODE_EXTRA_CA_CERTS`. `Err` names what the port
//!   does not do.
//! - [`Route::connect`]`() -> Result<Conn, Error>`: fetch's bad-port check, TCP, the CONNECT
//!   tunnel through the proxy (for http origins too), TLS (ALPN `http/1.1`); undici's 10s connect
//!   timeout.
//! - [`Conn::post`]`(suffix, headers, body) -> Result<Response, Error>`: the request to the base
//!   path plus `suffix`.
//! - [`Response::text`] (the whole body) and [`Response::lines`]`(wait)`: the lines of one
//!   network read at a time (`wait` false: only what came with the head), which is when the
//!   original's stream consumer catches up (it serializes events after the read that produced
//!   them, see `ai::Progress`).
//!
//! - [`Abort`]: the request's `AbortSignal`, set from another thread (Escape in interactive mode). Once set,
//!   a pending or later connect, send or read on the route fails at once with `aborted`, as fetch rejects with
//!   an `AbortError`; the caller turns its message into an aborted one.
//!
//! Not ported ([`route`] declines): proxies other than `http://` ones, `NODE_USE_SYSTEM_CA`,
//! `NODE_TLS_REJECT_UNAUTHORIZED`, `OPENSSL_CONF`, an extra CA file that does not load (Node
//! warns), base URLs with credentials, queries, or characters `new URL` would rewrite. The
//! settings `httpProxy` (`applyHttpProxySettings`) never reaches here: `config` declines
//! settings keys it does not port. Header values go out as fetch sends them (trimmed, latin1);
//! ones fetch would reject are `Unworded`. Failures whose Node wording the port does not know (TLS, timeouts, unusual
//! socket errors) are [`Error::Unworded`]: nothing was sent, so a first request can still hand
//! the run to the original. Also not ported: keep-alive across requests and undici's 300s
//! header and body timeouts.

use std::future::{Future, poll_fn};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use hyper::body::{Body, Incoming};
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;

/// `AbortController` for the requests of a [`Route`]: set from any thread, it wakes the waiting request.
#[derive(Default, Debug)]
pub struct Abort {
    aborted: std::sync::atomic::AtomicBool,
    notify: tokio::sync::Notify,
}

impl Abort {
    /// `controller.abort()`.
    pub fn abort(&self) {
        self.aborted
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.notify.notify_one();
    }

    /// A new controller for the next run (a stale wake-up only makes [`Abort::wait`] check again).
    pub fn reset(&self) {
        self.aborted
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }

    /// `signal.aborted`.
    pub fn is_aborted(&self) -> bool {
        self.aborted.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Resolves once aborted.
    async fn wait(&self) {
        while !self.is_aborted() {
            self.notify.notified().await;
        }
    }
}

/// `fut`, or `None` as soon as `abort` is set (checked first, so an aborted signal never starts it).
async fn unless_aborted<T>(abort: Option<&Abort>, fut: impl Future<Output = T>) -> Option<T> {
    let Some(abort) = abort else {
        return Some(fut.await);
    };
    let mut fut = std::pin::pin!(fut);
    let mut aborted = std::pin::pin!(abort.wait());
    poll_fn(|cx| {
        if aborted.as_mut().poll(cx).is_ready() {
            return Poll::Ready(None);
        }
        fut.as_mut().poll(cx).map(Some)
    })
    .await
}

const ABORTED: &str = "aborted";

/// A connection failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The deepest cause as the original shows it after `Connection error.:`
    /// (`connect ECONNREFUSED 127.0.0.1:9`, `bad port`, ...).
    Cause(String),
    /// A failure the port cannot word as Node does; the text says what happened.
    Unworded(String),
}

/// An origin as `new URL` gives it: `host` keeps a non-default port, `hostname` has no brackets.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Origin {
    https: bool,
    host: String,
    hostname: String,
    port: u16,
}

/// What [`route`] decided for one base URL.
#[derive(Clone)]
pub struct Route {
    origin: Origin,
    /// The base URL's path without trailing slashes.
    path: String,
    proxy: Option<Proxy>,
    tls: Option<Arc<rustls::ClientConfig>>,
    /// The signal of the requests on this route (none in print mode).
    pub abort: Option<Arc<Abort>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Proxy {
    origin: Origin,
    /// `proxy-authorization` from the URL's credentials.
    authorization: Option<String>,
}

/// Fetch's "bad port" list (undici `requestBadPort`): refused before connecting.
fn is_bad_port(port: u16) -> bool {
    const BAD_PORTS: [u16; 81] = [
        1, 7, 9, 11, 13, 15, 17, 19, 20, 21, 22, 23, 25, 37, 42, 43, 53, 69, 77, 79, 87, 95, 101,
        102, 103, 104, 109, 110, 111, 113, 115, 117, 119, 123, 135, 137, 139, 143, 161, 179, 389,
        427, 465, 512, 513, 514, 515, 526, 530, 531, 532, 540, 548, 554, 556, 563, 587, 601, 636,
        989, 990, 993, 995, 1719, 1720, 1723, 2049, 3659, 4045, 4190, 5060, 5061, 6000, 6566, 6665,
        6666, 6667, 6668, 6669, 6679, 6697,
    ];
    port == 10080 || BAD_PORTS.contains(&port)
}

/// `http(s)://host[:port]` followed by the rest, for URLs that `new URL` leaves as they are
/// (apart from lowercasing the host and dropping a default port); `None` otherwise.
fn parse_url(url: &str) -> Option<(Origin, &str)> {
    let (https, rest) = match url.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") => (true, rest),
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("http") => (false, rest),
        _ => return None,
    };
    let end = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let (hostname, port) = match authority.strip_prefix('[') {
        Some(v6) => {
            let (ip, after) = v6.split_once(']')?;
            let ip: Ipv6Addr = ip.parse().ok()?;
            (
                ip.to_string(),
                after.strip_prefix(':').or(after.is_empty().then_some(""))?,
            )
        }
        None => {
            let (name, port) = authority.split_once(':').unwrap_or((authority, ""));
            let name = name.to_ascii_lowercase();
            let label_ok = |l: &str| {
                !l.is_empty() && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            };
            if !name.split('.').all(label_ok) {
                return None;
            }
            // A numeric last label makes `new URL` read the host as IPv4 (`127.1`, `0x7f.1`).
            let last = name.rsplit('.').next().unwrap_or("");
            let numeric = last.bytes().all(|b| b.is_ascii_digit()) || last.starts_with("0x");
            if numeric && name.parse::<Ipv4Addr>().ok()?.to_string() != name {
                return None;
            }
            (name, port)
        }
    };
    let default = if https { 443 } else { 80 };
    let port = match port {
        "" => default,
        p if p.bytes().all(|b| b.is_ascii_digit()) && p.len() <= 5 => p.parse().ok()?,
        _ => return None,
    };
    let bracketed = if hostname.contains(':') {
        format!("[{hostname}]")
    } else {
        hostname.clone()
    };
    let host = if port == default {
        bracketed
    } else {
        format!("{bracketed}:{port}")
    };
    Some((
        Origin {
            https,
            host,
            hostname,
            port,
        },
        tail,
    ))
}

/// `decodeURIComponent` for the URL's credentials (`None` where it would throw).
fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// A proxy URL as `new ProxyAgent({ uri })` reads it, for `http://` proxies whose URL needs no
/// rewriting; `None` for anything else.
fn parse_proxy(url: &str) -> Option<Proxy> {
    let (scheme, rest) = url.split_once("://")?;
    let (userinfo, rest) = match rest.split_once('@') {
        Some((userinfo, rest)) if !userinfo.contains(['/', '?', '#']) => (Some(userinfo), rest),
        _ => (None, rest),
    };
    let (origin, tail) = parse_url(&format!("{scheme}://{rest}"))
        .filter(|(o, _)| !o.https)
        .map(|(o, tail)| (o, tail.to_string()))?;
    let safe = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=%".contains(&b))
    };
    if !(tail.is_empty() || tail.starts_with('/') && safe(&tail.replace('/', ""))) {
        return None;
    }
    let authorization = match userinfo {
        None => None,
        Some(info) => {
            let (user, pass) = info.split_once(':').unwrap_or((info, ""));
            if !safe(user) || !safe(pass) {
                return None;
            }
            let (user, pass) = (percent_decode(user)?, percent_decode(pass)?);
            if user.is_empty() {
                // `new URL` keeps a password without a user, but undici sends no credentials then.
                None
            } else {
                use base64::Engine;
                let token =
                    base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}"));
                Some(format!("Basic {token}"))
            }
        }
    };
    Some(Proxy {
        origin,
        authorization,
    })
}

/// `EnvHttpProxyAgent`'s proxy variables: `(http, https)`, `Err` when one would not parse here.
fn proxies(env: &dyn Fn(&str) -> Option<String>) -> Result<(Option<Proxy>, Option<Proxy>), String> {
    let read = |lower: &str, upper: &str| -> Result<Option<Proxy>, String> {
        match env(lower).or_else(|| env(upper)).filter(|v| !v.is_empty()) {
            None => Ok(None),
            Some(url) => parse_proxy(&url)
                .map(Some)
                .ok_or_else(|| format!("proxy URL {url}")),
        }
    };
    let http = read("http_proxy", "HTTP_PROXY")?;
    let https = read("https_proxy", "HTTPS_PROXY")?;
    Ok((http.clone(), https.or(http)))
}

/// See the module docs.
pub fn proxy_env_ok(env: &dyn Fn(&str) -> Option<String>) -> bool {
    proxies(env).is_ok()
}

/// `#shouldProxy(hostname, port)` over `no_proxy ?? NO_PROXY`.
fn should_proxy(origin: &Origin, no_proxy: &str) -> bool {
    let hostname = origin.hostname.to_ascii_lowercase();
    let mut entries = no_proxy
        .split([',', ' ', '\t', '\n', '\r'])
        .filter(|e| !e.is_empty());
    !entries.any(|entry| {
        let (host, port) = match entry.strip_prefix('[').and_then(|e| e.split_once("]:")) {
            Some((host, port)) if port.bytes().all(|b| b.is_ascii_digit()) => {
                (host.to_string(), port.parse().unwrap_or(0))
            }
            _ => {
                let unbracketed = entry
                    .strip_prefix('[')
                    .and_then(|e| e.strip_suffix(']'))
                    .unwrap_or(entry);
                match unbracketed.split_once(':') {
                    Some((h, p))
                        if !h.is_empty()
                            && !p.contains(':')
                            && !p.is_empty()
                            && p.bytes().all(|b| b.is_ascii_digit()) =>
                    {
                        (h.to_string(), p.parse().unwrap_or(0))
                    }
                    _ => (unbracketed.to_string(), 0),
                }
            }
        };
        let wildcard = entry.starts_with('*');
        let host = host
            .strip_prefix("*.")
            .or_else(|| host.strip_prefix('.'))
            .unwrap_or(&host);
        let host = match host.strip_suffix('.') {
            Some(h) if !h.is_empty() => h,
            _ => host,
        }
        .to_ascii_lowercase();
        if host == "*" {
            return port == 0 || port == origin.port;
        }
        if port != 0 && port != origin.port {
            return false;
        }
        (!wildcard && hostname == host) || hostname.ends_with(&format!(".{host}"))
    })
}

/// Node's trust store: the bundled roots plus `NODE_EXTRA_CA_CERTS`.
fn tls_config(env: &dyn Fn(&str) -> Option<String>) -> Result<Arc<rustls::ClientConfig>, String> {
    for name in [
        "NODE_USE_SYSTEM_CA",
        "NODE_TLS_REJECT_UNAUTHORIZED",
        "OPENSSL_CONF",
    ] {
        if env(name).is_some() {
            return Err(name.into());
        }
    }
    let mut roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    if let Some(file) = env("NODE_EXTRA_CA_CERTS").filter(|f| !f.is_empty()) {
        let pem = std::fs::read(&file).map_err(|e| format!("NODE_EXTRA_CA_CERTS ({e})"))?;
        let certs: Vec<CertificateDer> = CertificateDer::pem_slice_iter(&pem)
            .collect::<Result<_, _>>()
            .map_err(|e| format!("NODE_EXTRA_CA_CERTS ({e})"))?;
        if certs.is_empty() {
            return Err("NODE_EXTRA_CA_CERTS without certificates".into());
        }
        for cert in certs {
            roots
                .add(cert)
                .map_err(|e| format!("NODE_EXTRA_CA_CERTS ({e})"))?;
        }
    }
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

/// See the module docs.
pub fn route(base_url: &str, env: &dyn Fn(&str) -> Option<String>) -> Result<Route, String> {
    let (origin, path) = parse_url(base_url).ok_or("base URL")?;
    let path_ok = path
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@%/".contains(&b));
    if !path_ok || path.contains("/.") {
        return Err("base URL path".into());
    }
    let (http_proxy, https_proxy) = proxies(env)?;
    let no_proxy = env("no_proxy")
        .or_else(|| env("NO_PROXY"))
        .unwrap_or_default();
    let proxy = if origin.https {
        https_proxy
    } else {
        http_proxy
    };
    let proxy = proxy.filter(|_| should_proxy(&origin, &no_proxy));
    let tls = if origin.https {
        Some(tls_config(env)?)
    } else {
        None
    };
    Ok(Route {
        origin,
        path: path.trim_end_matches('/').to_string(),
        proxy,
        tls,
        abort: None,
    })
}

/// The socket under the HTTP connection: plain TCP or TLS over it.
trait Socket: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Socket for T {}

/// The HTTP/1 connection task over the socket.
type Driver = http1::Connection<TokioIo<Box<dyn Socket>>, String>;

/// An open connection to the origin, ready for one request.
pub struct Conn {
    sender: http1::SendRequest<String>,
    driver: Pin<Box<Driver>>,
    done: bool,
    host: String,
    path: String,
    abort: Option<Arc<Abort>>,
}

/// `net.connect` to `origin` as undici opens it: every resolved address in turn, each but the
/// last given `autoSelectFamilyAttemptTimeout` (2s), and the error Node reports when all fail.
async fn tcp(origin: &Origin) -> Result<TcpStream, Error> {
    let addresses: Vec<SocketAddr> =
        match tokio::net::lookup_host((origin.hostname.as_str(), origin.port)).await {
            Ok(found) => found.collect(),
            Err(e) => {
                let text = e.to_string();
                // EAI_NONAME and EAI_NODATA, as macOS and glibc word them.
                return Err(
                    if text.contains("not known") || text.contains("No address associated") {
                        Error::Cause(format!("getaddrinfo ENOTFOUND {}", origin.hostname))
                    } else {
                        Error::Unworded(format!("lookup {}: {text}", origin.hostname))
                    },
                );
            }
        };
    let mut errors = Vec::new();
    for (i, address) in addresses.iter().enumerate() {
        let attempt = TcpStream::connect(address);
        let result = if i + 1 < addresses.len() {
            tokio::time::timeout(Duration::from_secs(2), attempt)
                .await
                .unwrap_or_else(|_| Err(std::io::ErrorKind::TimedOut.into()))
        } else {
            attempt.await
        };
        match result {
            Ok(stream) => return Ok(stream),
            Err(e) => errors.push(e),
        }
    }
    let refused = |e: &std::io::Error| e.kind() == std::io::ErrorKind::ConnectionRefused;
    Err(match (&addresses[..], &errors[..]) {
        ([address], [e]) if refused(e) => Error::Cause(format!(
            "connect ECONNREFUSED {}:{}",
            address.ip(),
            address.port()
        )),
        ([_, _, ..], _) if errors.iter().all(refused) => {
            Error::Cause("AggregateError (ECONNREFUSED)".into())
        }
        _ => Error::Unworded(format!("connect {}: {errors:?}", origin.host)),
    })
}

/// The CONNECT request undici's proxy client sends, and the proxy's answer.
async fn tunnel(stream: &mut TcpStream, origin: &Origin, proxy: &Proxy) -> Result<(), Error> {
    let target = if origin.host.ends_with(&format!(":{}", origin.port)) {
        origin.host.clone()
    } else {
        format!("{}:{}", origin.host, origin.port)
    };
    let mut request = format!(
        "CONNECT {target} HTTP/1.1\r\nhost: {}\r\nconnection: close\r\n",
        origin.host
    );
    if let Some(auth) = &proxy.authorization {
        request.push_str(&format!("proxy-authorization: {auth}\r\n"));
    }
    request.push_str("proxy-connection: keep-alive\r\n\r\n");
    let unworded = |e: std::io::Error| Error::Unworded(format!("proxy: {e}"));
    stream
        .write_all(request.as_bytes())
        .await
        .map_err(unworded)?;
    // Read the head byte by byte: whatever follows it belongs to the tunnel.
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 64 * 1024 || stream.read_u8().await.map(|b| head.push(b)).is_err() {
            return Err(Error::Unworded("proxy closed the connection".into()));
        }
    }
    let status_line = String::from_utf8_lossy(&head);
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| Error::Unworded(format!("proxy answered {status_line}")))?;
    if status != 200 {
        return Err(Error::Cause(format!(
            "Proxy response ({status}) !== 200 when HTTP Tunneling (UND_ERR_ABORTED)"
        )));
    }
    Ok(())
}

impl Route {
    /// See the module docs.
    pub async fn connect(&self) -> Result<Conn, Error> {
        let abort = self.abort.clone();
        unless_aborted(abort.as_deref(), self.connect_now())
            .await
            .unwrap_or_else(|| Err(Error::Unworded(ABORTED.into())))
            .map(|mut conn| {
                conn.abort = abort;
                conn
            })
    }

    async fn connect_now(&self) -> Result<Conn, Error> {
        if is_bad_port(self.origin.port) {
            return Err(Error::Cause("bad port".into()));
        }
        let socket = tokio::time::timeout(Duration::from_secs(10), self.open())
            .await
            .map_err(|_| Error::Unworded("connect timeout".into()))??;
        let (sender, driver) = http1::handshake(TokioIo::new(socket))
            .await
            .map_err(|e| Error::Unworded(e.to_string()))?;
        Ok(Conn {
            sender,
            driver: Box::pin(driver),
            done: false,
            host: self.origin.host.clone(),
            path: self.path.clone(),
            abort: None,
        })
    }

    async fn open(&self) -> Result<Box<dyn Socket>, Error> {
        let stream = match &self.proxy {
            Some(proxy) => {
                let mut stream = tcp(&proxy.origin).await?;
                tunnel(&mut stream, &self.origin, proxy).await?;
                stream
            }
            None => tcp(&self.origin).await?,
        };
        let _ = stream.set_nodelay(true);
        let Some(config) = &self.tls else {
            return Ok(Box::new(stream));
        };
        let name = ServerName::try_from(self.origin.hostname.clone())
            .map_err(|e| Error::Unworded(format!("server name: {e}")))?;
        let tls = tokio_rustls::TlsConnector::from(config.clone())
            .connect(name, stream)
            .await
            .map_err(|e| Error::Unworded(format!("TLS: {e}")))?;
        Ok(Box::new(tls))
    }
}

impl Conn {
    /// Polls the connection task, which moves bytes between the socket and the body channel.
    fn drive(&mut self, cx: &mut std::task::Context<'_>) {
        if !self.done && self.driver.as_mut().poll(cx).is_ready() {
            self.done = true;
        }
    }

    /// See the module docs. `headers` go out after `host`, in order.
    pub async fn post(
        mut self,
        suffix: &str,
        headers: &[(&str, &str)],
        body: String,
    ) -> Result<Response, Error> {
        let mut request =
            hyper::Request::post(format!("{}{suffix}", self.path)).header("host", &self.host);
        for (name, value) in headers {
            request = request.header(*name, header_value(value)?);
        }
        let request = request
            .body(body)
            .map_err(|e| Error::Unworded(e.to_string()))?;
        let abort = self.abort.clone();
        let mut sent = std::pin::pin!(self.sender.send_request(request));
        let response = unless_aborted(
            abort.as_deref(),
            poll_fn(|cx| {
                self.drive(cx);
                sent.as_mut().poll(cx)
            }),
        )
        .await
        .ok_or_else(|| Error::Unworded(ABORTED.into()))?
        .map_err(|e| Error::Unworded(e.to_string()))?;
        Ok(Response {
            status: response.status().as_u16(),
            body: response.into_body(),
            conn: self,
            partial: Vec::new(),
            ended: false,
        })
    }
}

/// A header value as fetch sends it: leading and trailing HTTP whitespace removed, each char one
/// latin1 byte. Values fetch rejects (chars above U+00FF, NUL, CR, LF) are `Unworded`, as are the
/// ones hyper refuses (other control chars): nothing is sent.
fn header_value(value: &str) -> Result<hyper::header::HeaderValue, Error> {
    let value = value.trim_matches([' ', '\t', '\n', '\r']);
    let bytes: Option<Vec<u8>> = value
        .chars()
        .map(|c| u8::try_from(u32::from(c)).ok())
        .collect();
    bytes
        .and_then(|b| hyper::header::HeaderValue::from_bytes(&b).ok())
        .ok_or_else(|| Error::Unworded("a header value fetch would reject".into()))
}

/// A response whose head arrived.
pub struct Response {
    pub status: u16,
    body: Incoming,
    conn: Conn,
    /// The bytes after the last line break.
    partial: Vec<u8>,
    ended: bool,
}

/// The lines of one network read; `ended` when the body is complete.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Lines {
    pub lines: Vec<String>,
    pub ended: bool,
}

impl Response {
    /// The next body bytes: `Ok(None)` at the end. With `wait` false it returns `Err(None)`
    /// instead of waiting when nothing is buffered or readable now.
    async fn chunk(&mut self, wait: bool) -> Result<Option<Vec<u8>>, Option<String>> {
        loop {
            let frame = poll_fn(|cx| {
                // The body first: an empty poll tells the connection the body wants data.
                if let Poll::Ready(frame) = Pin::new(&mut self.body).poll_frame(cx) {
                    return Poll::Ready(Some(frame));
                }
                self.conn.drive(cx);
                match Pin::new(&mut self.body).poll_frame(cx) {
                    Poll::Ready(frame) => Poll::Ready(Some(frame)),
                    Poll::Pending if wait => Poll::Pending,
                    Poll::Pending => Poll::Ready(None),
                }
            })
            .await;
            match frame {
                None => return Err(None),
                Some(None) => return Ok(None),
                Some(Some(Err(e))) => return Err(Some(e.to_string())),
                Some(Some(Ok(frame))) => {
                    if let Ok(data) = frame.into_data() {
                        return Ok(Some(data.to_vec()));
                    }
                }
            }
        }
    }

    /// The whole body as text (invalid UTF-8 replaced, as `response.text()` does).
    pub async fn text(&mut self) -> Result<String, String> {
        let mut bytes = std::mem::take(&mut self.partial);
        while let Some(chunk) = self.chunk(true).await.map_err(Option::unwrap_or_default)? {
            bytes.extend(chunk);
        }
        self.ended = true;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Waits for body bytes (unless `wait` is false), takes everything else that is already
    /// there, and returns the complete lines (`\n`-terminated, one `\r` before it dropped). At
    /// the end the rest is a last line. `Err` is the error the body stream failed with.
    pub async fn lines(&mut self, wait: bool) -> Result<Lines, String> {
        let mut bytes = std::mem::take(&mut self.partial);
        let mut wait = wait && !self.ended;
        while !self.ended {
            let abort = self.conn.abort.clone();
            let Some(chunk) = unless_aborted(abort.as_deref(), self.chunk(wait)).await else {
                return Err(ABORTED.into());
            };
            match chunk {
                Ok(Some(chunk)) => bytes.extend(chunk),
                Ok(None) => self.ended = true,
                Err(None) => break,
                Err(Some(e)) => return Err(e),
            }
            wait = false;
        }
        let mut lines: Vec<String> = Vec::new();
        let mut rest: &[u8] = &bytes;
        while let Some(at) = rest.iter().position(|&b| b == b'\n') {
            let line = &rest[..at];
            lines.push(
                String::from_utf8_lossy(line.strip_suffix(b"\r").unwrap_or(line)).into_owned(),
            );
            rest = &rest[at + 1..];
        }
        if self.ended && !rest.is_empty() {
            lines.push(
                String::from_utf8_lossy(rest.strip_suffix(b"\r").unwrap_or(rest)).into_owned(),
            );
        } else {
            self.partial = rest.to_vec();
        }
        Ok(Lines {
            lines,
            ended: self.ended,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            vars.iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.to_string())
        }
    }

    #[test]
    fn abort_from_another_thread_ends_a_pending_wait() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let abort = Arc::new(Abort::default());
        assert_eq!(
            rt.block_on(unless_aborted(Some(&abort), async { 1 })),
            Some(1)
        );
        let remote = abort.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            remote.abort();
        });
        let never = std::future::pending::<()>();
        assert_eq!(rt.block_on(unless_aborted(Some(&abort), never)), None);
        t.join().unwrap();
        // Reset: the wake-up left by the abort only makes the wait check the flag again.
        abort.reset();
        abort.notify.notify_one();
        let later = async {
            tokio::time::sleep(Duration::from_millis(5)).await;
            2
        };
        assert_eq!(rt.block_on(unless_aborted(Some(&abort), later)), Some(2));
    }

    #[test]
    fn header_values_go_out_as_latin1() {
        assert_eq!(
            header_value(" h\u{e9}llo ").unwrap().as_bytes(),
            b"h\xe9llo"
        );
        assert!(header_value("\u{3b1}").is_err());
        assert!(header_value("a\0b").is_err());
    }

    #[test]
    fn parses_urls_as_new_url_does() {
        let (o, tail) = parse_url("HTTP://LocalHost:80/v1/").unwrap();
        assert_eq!(
            (o.host.as_str(), o.hostname.as_str(), o.port, tail),
            ("localhost", "localhost", 80, "/v1/")
        );
        let (o, _) = parse_url("https://[::1]:8443").unwrap();
        assert_eq!(
            (o.host.as_str(), o.hostname.as_str(), o.port),
            ("[::1]:8443", "::1", 8443)
        );
        let (o, _) = parse_url("https://api.example.com/v1").unwrap();
        assert_eq!((o.host.as_str(), o.port), ("api.example.com", 443));
        for odd in [
            "ftp://x",
            "http://127.1/",
            "http://a_b/",
            "http://x:99999/",
            "http://u@x/",
            "http://ex.com./",
        ] {
            assert!(parse_url(odd).is_none(), "{odd}");
        }
    }

    #[test]
    fn proxy_variables_as_undici_reads_them() {
        let (http, https) =
            proxies(&env(&[("HTTP_PROXY", "http://user:p%40ss@127.0.0.1:8080")])).unwrap();
        let http = http.unwrap();
        assert_eq!(http.origin.host, "127.0.0.1:8080");
        assert_eq!(http.authorization.as_deref(), Some("Basic dXNlcjpwQHNz"));
        assert_eq!(https, Some(http), "https falls back to the http proxy");
        // A defined lowercase variable wins, even when empty.
        let (http, _) = proxies(&env(&[
            ("http_proxy", ""),
            ("HTTP_PROXY", "http://127.0.0.1:9"),
        ]))
        .unwrap();
        assert!(http.is_none());
        for bad in ["notaurl", "socks5://h:1", "https://h:1", "127.0.0.1:8080"] {
            assert!(!proxy_env_ok(&env(&[("HTTPS_PROXY", bad)])), "{bad}");
        }
    }

    #[test]
    fn no_proxy_matching() {
        let (origin, _) = parse_url("http://api.example.com:8080/v1").unwrap();
        for (no_proxy, proxied) in [
            ("", true),
            ("*", false),
            ("other.com, *:9", true),
            ("example.com", false),
            (".example.com", false),
            ("*.example.com", false),
            ("api.example.com:8080", false),
            ("api.example.com:1234", true),
            ("pi.example.com", true),
        ] {
            assert_eq!(should_proxy(&origin, no_proxy), proxied, "{no_proxy}");
        }
        let (apex, _) = parse_url("http://example.com").unwrap();
        assert!(should_proxy(&apex, "*.example.com"));
        let (v6, _) = parse_url("http://[::1]:80").unwrap();
        assert!(!should_proxy(&v6, "[::1]:80"));
        assert!(!should_proxy(&v6, "::1"));
    }

    #[test]
    fn routes_decline_what_is_not_ported() {
        assert!(route("http://127.0.0.1:47811/v1", &env(&[])).is_ok());
        assert!(route("http://127.0.0.1/v1?x=1", &env(&[])).is_err());
        assert!(route("https://127.0.0.1/v1", &env(&[("NODE_USE_SYSTEM_CA", "1")])).is_err());
        assert!(
            route(
                "https://127.0.0.1/v1",
                &env(&[("NODE_EXTRA_CA_CERTS", "/nonexistent.pem")])
            )
            .is_err()
        );
        // The extra CA file matters only to TLS, as Node loads it on the first TLS connection.
        assert!(
            route(
                "http://127.0.0.1/v1",
                &env(&[("NODE_EXTRA_CA_CERTS", "/nonexistent.pem")])
            )
            .is_ok()
        );
        let proxied = route(
            "http://127.0.0.1:47811/v1",
            &env(&[("HTTP_PROXY", "http://127.0.0.1:9")]),
        )
        .unwrap();
        assert!(proxied.proxy.is_some());
        let direct = route(
            "http://127.0.0.1:47811/v1",
            &env(&[
                ("HTTP_PROXY", "http://127.0.0.1:9"),
                ("NO_PROXY", "127.0.0.1,localhost"),
            ]),
        )
        .unwrap();
        assert!(direct.proxy.is_none());
    }

    /// One connection that answers with `parts`, sleeping `pause` between them.
    fn serve(parts: Vec<&'static str>, pause: Duration) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            for part in parts {
                stream.write_all(part.as_bytes()).unwrap();
                stream.flush().unwrap();
                std::thread::sleep(pause);
            }
        });
        format!("http://{address}/v1")
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    const HEAD: &str =
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n";

    fn batches(url: &str) -> Vec<Lines> {
        runtime().block_on(async {
            let route = route(url, &env(&[])).unwrap();
            let conn = route.connect().await.unwrap();
            let mut response = conn
                .post("/x", &[("accept", "text/event-stream")], "{}".into())
                .await
                .unwrap();
            assert_eq!(response.status, 200);
            let mut out = Vec::new();
            loop {
                let lines = response.lines(true).await.unwrap();
                let ended = lines.ended;
                out.push(lines);
                if ended {
                    return out;
                }
            }
        })
    }

    #[test]
    fn one_read_is_one_batch() {
        // Head and every chunk in one write: the whole response is one read, as for the fake provider.
        let all = "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n6\r\na: 1\n\n\r\n7\r\nb: 2\r\n\n\r\n3\r\nc: \r\n0\r\n\r\n";
        let got = batches(&serve(vec![all], Duration::ZERO));
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].lines, ["a: 1", "", "b: 2", "", "c: "]);
        assert!(got[0].ended);
    }

    #[test]
    fn separate_reads_are_separate_batches() {
        // A line split across reads waits for its end; the terminator comes with the last read.
        let parts = vec![
            HEAD,
            "6\r\na: 1\n\n\r\n",
            "2\r\nb:\r\n",
            "3\r\n 2\n\r\n0\r\n\r\n",
        ];
        let got = batches(&serve(parts, Duration::from_millis(100)));
        let lines: Vec<Vec<String>> = got.iter().map(|l| l.lines.clone()).collect();
        assert_eq!(
            lines,
            [
                vec!["a: 1".to_string(), "".into()],
                vec![],
                vec!["b: 2".into()]
            ]
        );
        assert_eq!(
            got.iter().map(|l| l.ended).collect::<Vec<_>>(),
            [false, false, true]
        );
    }

    #[test]
    fn connection_failures_are_worded_as_node_does() {
        let rt = runtime();
        let free = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let refused = route(&format!("http://{free}/v1"), &env(&[])).unwrap();
        let error = rt.block_on(refused.connect()).err().unwrap();
        assert_eq!(error, Error::Cause(format!("connect ECONNREFUSED {free}")));
        let bad = route("http://127.0.0.1:9/v1", &env(&[])).unwrap();
        assert_eq!(
            rt.block_on(bad.connect()).err().unwrap(),
            Error::Cause("bad port".into())
        );
        let unknown = route("http://nonexistent.invalid/v1", &env(&[])).unwrap();
        assert_eq!(
            rt.block_on(unknown.connect()).err().unwrap(),
            Error::Cause("getaddrinfo ENOTFOUND nonexistent.invalid".into())
        );
        let local: Vec<SocketAddr> =
            std::net::ToSocketAddrs::to_socket_addrs(&("localhost", free.port()))
                .unwrap()
                .collect();
        let expected = match &local[..] {
            [one] => format!("connect ECONNREFUSED {}:{}", one.ip(), one.port()),
            _ => "AggregateError (ECONNREFUSED)".into(),
        };
        let localhost = route(&format!("http://localhost:{}/v1", free.port()), &env(&[])).unwrap();
        assert_eq!(
            rt.block_on(localhost.connect()).err().unwrap(),
            Error::Cause(expected)
        );
        // The proxy's port is not checked, only the request's: pi-env.sh's dead proxy.
        let dead = route(
            &format!("http://{free}/v1"),
            &env(&[("HTTP_PROXY", "http://127.0.0.1:9")]),
        )
        .unwrap();
        assert_eq!(
            rt.block_on(dead.connect()).err().unwrap(),
            Error::Cause("connect ECONNREFUSED 127.0.0.1:9".into())
        );
    }
}
