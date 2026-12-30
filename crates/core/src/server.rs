//! The LAN listener. One exact IPv4 address, one gate in front of every route.

use crate::app::{App, Auth, Mode, Res, code};
use crate::crypto;
use crate::store;
use axum::body::{Body, Bytes};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Request};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Router};
use futures_util::stream;
use http_body_util::BodyExt;
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant, SystemTime};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::{JoinHandle, JoinSet, spawn_blocking};
use tokio::time::{timeout, timeout_at};
use tokio_util::sync::CancellationToken;

const MAX_SOCKETS: usize = 48;
const MAX_SOCKETS_PER_IP: usize = 16;
const MAX_JSON: usize = 1024 * 1024;
const STREAM_BLOCK: usize = 256 * 1024;
const STALL: Duration = Duration::from_secs(30);
/// A longer gap between two one-second ticks means the PC was asleep.
const SLEEP_GAP: Duration = Duration::from_secs(15);

#[derive(Clone)]
struct Conn {
    app: Arc<App>,
    local: Ipv4Addr,
    peer: Ipv4Addr,
    authority: Arc<str>,
    origin: Arc<str>,
    csp: HeaderValue,
    closed: CancellationToken,
    /// Socket limits; WebSocket tasks outlive their connection and carry it along.
    _slots: Arc<(OwnedSemaphorePermit, IpSlot)>,
}

/// The running listener. Kept outside `App` so starting and stopping are serialised by one lock.
#[derive(Default)]
pub struct Server(tokio::sync::Mutex<Option<JoinHandle<()>>>);

impl Server {
    pub async fn start(&self, app: &Arc<App>, binding: &str, mode: Mode, port: u16) -> Res<()> {
        let mut task = self.0.lock().await;
        if app.sockets().is_some() {
            return Err("already_sharing".into());
        }
        if let Some(old) = task.take() {
            let _ = old.await;
        }
        if port < 1024 {
            return Err("port_invalid".into());
        }
        let mark = app.net.signal().mark();
        let (a, id) = (app.clone(), binding.to_string());
        let b = spawn_blocking(move || a.net.bindings().0.into_iter().find(|b| b.id() == id))
            .await
            .ok()
            .flatten();
        let b = b.ok_or("network_unavailable")?;
        let tls = match mode {
            Mode::Quick => None,
            Mode::Https => {
                let (a, ip) = (app.clone(), b.ip);
                let r = spawn_blocking(move || a.load_tls(ip))
                    .await
                    .map_err(|_| "internal")?;
                Some(r.map_err(code)?)
            }
        };
        let listener =
            crate::win::listen_exclusive(SocketAddrV4::new(b.ip, port)).map_err(|e| {
                match e.kind() {
                    std::io::ErrorKind::AddrInUse | std::io::ErrorKind::PermissionDenied => {
                        "port_busy"
                    }
                    _ => "listen_failed",
                }
            })?;
        let host = tls.as_ref().map_or(b.ip.to_string(), |t| t.host.clone());
        app.net.signal().clear(mark);
        let stop = app.set_share(b, port, mode, &host);
        *task = Some(tokio::spawn(serve(
            app.clone(),
            listener,
            tls.map(|t| t.config),
            stop,
            mode,
            format!("{host}:{port}"),
        )));
        tracing::info!(mode = ?mode, "sharing started");
        Ok(())
    }

    /// Returns after the port is free again.
    pub async fn stop(&self, app: &App) {
        let mut task = self.0.lock().await;
        app.stop(None);
        if let Some(t) = task.take() {
            let _ = t.await;
        }
    }
}

/// The next free port on the same address, found by binding without accepting anything.
pub fn suggest_port(ip: Ipv4Addr, busy: u16) -> Option<u16> {
    (busy.max(1024)..=65535)
        .skip(1)
        .take(50)
        .find(|p| crate::win::listen_exclusive(SocketAddrV4::new(ip, *p)).is_ok())
}

async fn serve(
    app: Arc<App>,
    listener: std::net::TcpListener,
    tls: Option<Arc<rustls::ServerConfig>>,
    stop: CancellationToken,
    mode: Mode,
    authority: String,
) {
    let Ok(listener) = TcpListener::from_std(listener) else {
        return app.stop(Some("listen_failed"));
    };
    let (scheme, ws) = if mode == Mode::Https {
        ("https", "wss")
    } else {
        ("http", "ws")
    };
    let csp = format!(
        "default-src 'none'; script-src 'self'; worker-src 'self'; style-src 'self'; img-src 'self' data:; \
         connect-src 'self' {ws}://{authority}; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
    );
    let csp = HeaderValue::from_str(&csp).expect("host names are restricted to safe ASCII");
    let origin: Arc<str> = format!("{scheme}://{authority}").into();
    let authority: Arc<str> = authority.into();
    let tls = tls.map(tokio_rustls::TlsAcceptor::from);
    let slots = Arc::new(Semaphore::new(MAX_SOCKETS));
    let per_ip = Arc::new(Mutex::new(HashMap::new()));
    let router = router();
    let mut conns = JoinSet::new();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let (mut last, mut wall, mut n) = (Instant::now(), SystemTime::now(), 0u32);

    loop {
        tokio::select! {
            biased;
            () = stop.cancelled() => break,
            _ = tick.tick() => {
                let gap = last.elapsed().max(wall.elapsed().unwrap_or_default());
                (last, wall) = (Instant::now(), SystemTime::now());
                if gap > SLEEP_GAP {
                    app.stop(Some("suspended"));
                    break;
                }
                app.tick();
                n += 1;
                // Profile changes raise no notification, hence the slow check.
                let a = app.clone();
                let force = n % 3 == 0;
                if force || a.net.signal().is_dirty() {
                    conns.spawn(async move { let _ = spawn_blocking(move || a.revalidate(force)).await; });
                }
            }
            () = app.net.signal().raised() => {
                let a = app.clone();
                conns.spawn(async move { let _ = spawn_blocking(move || a.revalidate(false)).await; });
            }
            Some(_) = conns.join_next(), if !conns.is_empty() => {}
            r = listener.accept() => {
                let Ok((tcp, peer)) = r else {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                };
                let (SocketAddr::V4(peer), Ok(SocketAddr::V4(local))) = (peer, tcp.local_addr()) else { continue };
                let (peer, local) = (*peer.ip(), *local.ip());
                if let Err(why) = app.admit(local, peer) {
                    tracing::info!(?why, "connection refused by policy");
                    continue; // closes the socket before reading a byte
                }
                let Ok(slot) = slots.clone().try_acquire_owned() else { continue };
                let Some(ip_slot) = IpSlot::take(&per_ip, peer) else { continue };
                let Some(closed) = app.sockets() else { continue };
                let conn = Conn { app: app.clone(), local, peer, authority: authority.clone(), origin: origin.clone(), csp: csp.clone(), closed, _slots: Arc::new((slot, ip_slot)) };
                let (router, tls) = (router.clone(), tls.clone());
                conns.spawn(async move {
                    let (closed, app) = (conn.closed.clone(), conn.app.clone());
                    tokio::select! {
                        () = closed.cancelled() => {}
                        () = outsider(app, peer) => {}
                        () = connection(tcp, tls, router, conn) => {}
                    }
                });
            }
        }
    }
    drop(listener);
    conns.shutdown().await;
}

/// Resolves when another phone has connected: everybody else loses their open sockets.
async fn outsider(app: Arc<App>, peer: Ipv4Addr) {
    let mut changes = app.changes();
    while !app.is_outsider(peer) {
        if changes.changed().await.is_err() {
            return;
        }
    }
}

/// Ends a connection whose peer stops reading, which also frees the file and slot behind a paused download.
struct WriteTimeout {
    tcp: TcpStream,
    stalled: Option<Pin<Box<tokio::time::Sleep>>>,
}
impl WriteTimeout {
    fn watch<T>(
        &mut self,
        cx: &mut Context,
        r: Poll<std::io::Result<T>>,
    ) -> Poll<std::io::Result<T>> {
        if r.is_ready() {
            self.stalled = None;
            return r;
        }
        let t = self
            .stalled
            .get_or_insert_with(|| Box::pin(tokio::time::sleep(STALL)));
        t.as_mut()
            .poll(cx)
            .map(|()| Err(std::io::ErrorKind::TimedOut.into()))
    }
}
impl AsyncRead for WriteTimeout {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context,
        b: &mut ReadBuf,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.tcp).poll_read(cx, b)
    }
}
impl AsyncWrite for WriteTimeout {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context,
        b: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let r = Pin::new(&mut self.tcp).poll_write(cx, b);
        self.watch(cx, r)
    }
    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context,
        b: &[std::io::IoSlice],
    ) -> Poll<std::io::Result<usize>> {
        let r = Pin::new(&mut self.tcp).poll_write_vectored(cx, b);
        self.watch(cx, r)
    }
    fn is_write_vectored(&self) -> bool {
        self.tcp.is_write_vectored()
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.tcp).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.tcp).poll_shutdown(cx)
    }
}

struct IpSlot(Arc<Mutex<HashMap<Ipv4Addr, usize>>>, Ipv4Addr);
impl IpSlot {
    fn take(map: &Arc<Mutex<HashMap<Ipv4Addr, usize>>>, ip: Ipv4Addr) -> Option<Self> {
        let mut m = map.lock().ok()?;
        let n = m.entry(ip).or_insert(0);
        (*n < MAX_SOCKETS_PER_IP).then(|| *n += 1)?;
        Some(Self(map.clone(), ip))
    }
}
impl Drop for IpSlot {
    fn drop(&mut self) {
        let Ok(mut m) = self.0.lock() else { return };
        if let Some(n) = m.get_mut(&self.1) {
            *n -= 1;
            if *n == 0 {
                m.remove(&self.1);
            }
        }
    }
}

async fn connection(
    tcp: TcpStream,
    tls: Option<tokio_rustls::TlsAcceptor>,
    router: Router,
    conn: Conn,
) {
    let _ = tcp.set_nodelay(true);
    let tcp = WriteTimeout { tcp, stalled: None };
    let service = hyper_util::service::TowerToHyperService::new(router.layer(Extension(conn)));
    let mut http = hyper::server::conn::http1::Builder::new();
    http.timer(TokioTimer::new())
        .header_read_timeout(Duration::from_secs(20))
        .max_buf_size(64 * 1024);
    // Errors here are the peer going away; there is nothing useful or safe to log.
    match tls {
        None => drop(
            http.serve_connection(TokioIo::new(tcp), service)
                .with_upgrades()
                .await,
        ),
        Some(acceptor) => {
            if let Ok(Ok(s)) = timeout(Duration::from_secs(10), acceptor.accept(tcp)).await {
                drop(
                    http.serve_connection(TokioIo::new(s), service)
                        .with_upgrades()
                        .await,
                );
            }
        }
    }
}

// ---------------------------------------------------------------- routing

macro_rules! asset {
    ($file:literal, $mime:literal) => {
        get(|| async {
            (
                [(header::CONTENT_TYPE, $mime)],
                include_bytes!(concat!("../../../ui/dist/mobile/", $file)).as_slice(),
            )
        })
    };
}

fn router() -> Router {
    Router::new()
        .route("/", asset!("mobile.html", "text/html; charset=utf-8"))
        .route(
            "/app.js",
            asset!("app.js", "text/javascript; charset=utf-8"),
        )
        .route(
            "/worker.js",
            asset!("worker.js", "text/javascript; charset=utf-8"),
        )
        .route("/app.css", asset!("app.css", "text/css; charset=utf-8"))
        .route("/icon.svg", asset!("icon.svg", "image/svg+xml"))
        .route("/icon.png", asset!("icon.png", "image/png"))
        .route("/api/v1/pair/{step}", post(pair))
        .route("/api/v1/rpc", post(rpc))
        .route(
            "/api/v1/transfers/{id}/files/{file}/chunks/{n}",
            post(upload),
        )
        .route("/api/v1/transfers/{id}/files/{file}/read/{n}", post(read))
        .route(
            "/api/v1/transfers/{id}/files/{file}/download",
            get(download),
        )
        .route("/api/v1/ws", get(ws))
        .fallback(|| async { StatusCode::NOT_FOUND })
        .layer(axum::middleware::from_fn(gate))
        .with_state(())
}

/// Network policy, Host and Origin for every request, security headers for every response.
async fn gate(Extension(c): Extension<Conn>, req: Request, next: Next) -> Response {
    if c.app.net.signal().is_dirty() {
        // The network just changed: decide on fresh facts, never on the old ones.
        let app = c.app.clone();
        let _ = spawn_blocking(move || app.revalidate(false)).await;
    }
    let mut res = match check(&c, &req) {
        Ok(()) => next.run(req).await,
        Err(status) => status.into_response(),
    };
    let h = res.headers_mut();
    h.insert(header::CONTENT_SECURITY_POLICY, c.csp.clone());
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    h.insert(
        "cross-origin-opener-policy",
        HeaderValue::from_static("same-origin"),
    );
    h.insert(
        "permissions-policy",
        HeaderValue::from_static("camera=(), microphone=(), geolocation=()"),
    );
    res
}

fn check(c: &Conn, req: &Request) -> Result<(), StatusCode> {
    c.app
        .admit(c.local, c.peer)
        .map_err(|_| StatusCode::FORBIDDEN)?;
    let one = |name| {
        let mut it = req.headers().get_all(name).iter();
        it.next()
            .filter(|_| it.next().is_none())
            .and_then(|v| v.to_str().ok())
    };
    // An exact Host defeats DNS rebinding; absolute-form targets are only meant for proxies.
    if one(header::HOST) != Some(&*c.authority) || req.uri().authority().is_some() {
        return Err(StatusCode::MISDIRECTED_REQUEST);
    }
    let read_only = matches!(*req.method(), Method::GET | Method::HEAD);
    let needs_origin = !read_only || req.headers().contains_key(header::UPGRADE);
    if needs_origin && one(header::ORIGIN) != Some(&*c.origin) {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(())
}

fn refuse(e: &str) -> Response {
    tracing::debug!(code = e, "request refused");
    let status = match e {
        "session_ended" => StatusCode::UNAUTHORIZED,
        "not_approved" | "pairing_expired" => StatusCode::FORBIDDEN,
        "too_large" => StatusCode::PAYLOAD_TOO_LARGE,
        "busy" => StatusCode::SERVICE_UNAVAILABLE,
        "disk_full" => StatusCode::INSUFFICIENT_STORAGE,
        _ => StatusCode::CONFLICT,
    };
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        json!({ "error": e }).to_string(),
    )
        .into_response()
}

fn sealed(auth: &Auth, path: &str, nonce: &[u8], msg: &[u8]) -> Response {
    let body = crypto::seal(&auth.keys.to_phone, &crypto::reply_aad(path, nonce), msg);
    ([(header::CONTENT_TYPE, "application/octet-stream")], body).into_response()
}

/// Reads at most `max` bytes no matter what Content-Length claims, and gives up on a stalled peer.
async fn body(app: &App, req: Request, max: usize) -> Res<Vec<u8>> {
    let hint = req
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<usize>().ok());
    if hint.is_some_and(|n| n > max) {
        return Err("too_large".into());
    }
    let mut out = Vec::with_capacity(hint.unwrap_or(0));
    let mut body = req.into_body();
    // A trickling sender must keep up 64 KiB/s on top of the first half minute.
    let end = tokio::time::Instant::now() + STALL + Duration::from_secs(max as u64 >> 16);
    loop {
        let next = timeout_at(end.min(tokio::time::Instant::now() + STALL), body.frame());
        match next.await {
            Err(_) | Ok(Some(Err(_))) => return Err("interrupted".into()),
            Ok(None) => return Ok(out),
            Ok(Some(Ok(f))) => {
                let Ok(d) = f.into_data() else { continue };
                if out.len() + d.len() > max {
                    return Err("too_large".into());
                }
                app.pace(d.len()).await;
                out.extend_from_slice(&d);
            }
        }
    }
}

/// Coarse device label for the approval dialog. Never used for authentication.
fn device(h: &HeaderMap) -> String {
    let ua = h
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let pick = |list: &[(&str, &str)], other: &str| {
        list.iter()
            .find(|x| ua.contains(x.0))
            .map_or(other, |x| x.1)
            .to_string()
    };
    let os = pick(
        &[
            ("iPhone", "iPhone"),
            ("iPad", "iPad"),
            ("Android", "Android"),
            ("Macintosh", "Mac"),
            ("Windows", "Windows"),
        ],
        "?",
    );
    let browser = pick(
        &[
            ("CriOS", "Chrome"),
            ("FxiOS", "Firefox"),
            ("EdgiOS", "Edge"),
            ("Edg/", "Edge"),
            ("Chrome/", "Chrome"),
            ("Firefox/", "Firefox"),
            ("Safari/", "Safari"),
        ],
        "?",
    );
    format!("{os} · {browser}")
}

async fn pair(Extension(c): Extension<Conn>, Path(step): Path<String>, req: Request) -> Response {
    if !["exchange", "status", "claim"].contains(&step.as_str()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let dev = device(req.headers());
    let msg = match body(&c.app, req, 1024).await {
        Ok(m) => m,
        Err(e) => return refuse(&e),
    };
    match c.app.pair(&step, c.peer, dev, &msg) {
        Err(e) => refuse(&e),
        Ok((out, cookie)) => {
            let mut r = ([(header::CONTENT_TYPE, "application/octet-stream")], out).into_response();
            if let Some(v) = cookie.and_then(|v| {
                HeaderValue::from_str(&format!(
                    "__Host-packetlink={v}; Path=/; Secure; HttpOnly; SameSite=Strict"
                ))
                .ok()
            }) {
                r.headers_mut().insert(header::SET_COOKIE, v);
            }
            r
        }
    }
}

async fn rpc(Extension(c): Extension<Conn>, req: Request) -> Response {
    let path = "/api/v1/rpc";
    let msg = match body(&c.app, req, MAX_JSON + crypto::OVERHEAD).await {
        Ok(m) => m,
        Err(e) => return refuse(&e),
    };
    // Completing a file flushes it to disk, so this never runs on the async threads.
    let run = spawn_blocking(move || {
        let (auth, nonce, msg) = c.app.open_request(path, c.peer, &msg, true)?;
        let r = serde_json::from_slice(&msg)
            .map_err(|_| "bad_request".to_string())
            .and_then(|r| c.app.rpc(&auth, r));
        let v = r.map_or_else(|e| json!({ "error": e }), |v| json!({ "ok": v }));
        Ok(sealed(&auth, path, &nonce, v.to_string().as_bytes()))
    });
    run.await
        .unwrap_or_else(|_| Err("internal".into()))
        .unwrap_or_else(|e: String| refuse(&e))
}

async fn permit(s: &Arc<Semaphore>) -> Res<OwnedSemaphorePermit> {
    timeout(STALL, s.clone().acquire_owned())
        .await
        .ok()
        .and_then(Result::ok)
        .ok_or_else(|| "busy".into())
}

async fn upload(
    Extension(c): Extension<Conn>,
    Path((id, file, n)): Path<(String, String, u64)>,
    req: Request,
) -> Response {
    let path = req.uri().path().to_string();
    let ready = async {
        let max = c.app.chunk_limit(&id, &file)?;
        Ok::<_, String>((max, permit(&c.app.up).await?))
    };
    let (max, slot) = match ready.await {
        Ok(r) => r,
        Err(e) => {
            // Discard one chunk's worth, otherwise the browser reports a broken connection instead of `e`.
            let mut left = 17 * 1024 * 1024usize;
            let mut rest = req.into_body();
            while let Ok(Some(Ok(f))) = timeout(Duration::from_secs(5), rest.frame()).await {
                let Some(l) = left.checked_sub(f.data_ref().map_or(0, Bytes::len)) else {
                    break;
                };
                left = l;
            }
            return refuse(&e);
        }
    };
    let run = async {
        let msg = body(&c.app, req, max as usize + crypto::OVERHEAD).await?;
        let work = spawn_blocking(move || {
            let _slot = slot;
            let (auth, nonce, data) = c.app.open_request(&path, c.peer, &msg, true)?;
            drop(msg);
            let v = c.app.write_chunk(&auth, &id, &file, n, &data)?;
            Ok(sealed(&auth, &path, &nonce, v.to_string().as_bytes()))
        });
        work.await.map_err(|_| "internal".to_string())?
    };
    run.await.unwrap_or_else(|e: String| refuse(&e))
}

async fn read(
    Extension(c): Extension<Conn>,
    Path((id, file, n)): Path<(String, String, u64)>,
    req: Request,
) -> Response {
    let path = req.uri().path().to_string();
    let run = async {
        let msg = body(&c.app, req, 256).await?;
        let (auth, nonce, _) = c.app.open_request(&path, c.peer, &msg, true)?;
        let out = c.app.outgoing(&auth.session, &id, &file)?;
        let chunk = out.chunk;
        let offset = n
            .checked_mul(chunk)
            .filter(|o| *o < out.size)
            .ok_or("bad_chunk")?;
        let len = chunk.min(out.size - offset) as usize;
        let slot = permit(&c.app.down).await?;
        c.app.pace(len).await;
        if out.cancel.is_cancelled() {
            return Err("not_available".to_string());
        }
        let work = spawn_blocking(move || {
            let _slot = slot;
            let mut buf = vec![0; len];
            if let Err(e) = store::read_at(&out.file, offset, &mut buf) {
                c.app.source_failed(&id, &file, e);
                return Err(e.into());
            }
            c.app.sent(&id, &file, offset, &buf);
            Ok(sealed(&auth, &path, &nonce, &buf))
        });
        work.await.map_err(|_| "internal".to_string())?
    };
    run.await.unwrap_or_else(|e: String| refuse(&e))
}

// ---------------------------------------------------------------- native HTTPS download

/// `None`: no usable single range, send everything. `Some(Err)`: unsatisfiable.
fn parse_range(h: &str, size: u64) -> Option<Result<(u64, u64), ()>> {
    let spec = h.strip_prefix("bytes=")?.trim();
    let (a, b) = spec.split_once('-').filter(|_| !spec.contains(','))?;
    let (start, end) = match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(a), Ok(b)) if a <= b => (a, b.min(size.saturating_sub(1))),
        (Ok(a), Err(_)) if b.is_empty() => (a, size.saturating_sub(1)),
        (Err(_), Ok(n)) if a.is_empty() => {
            if n == 0 {
                return Some(Err(()));
            }
            (size.saturating_sub(n), size.saturating_sub(1))
        }
        _ => return None,
    };
    Some(if start < size {
        Ok((start, end))
    } else {
        Err(())
    })
}

/// Always an attachment. Every byte outside a small safe set is percent-encoded.
fn disposition(name: &str) -> HeaderValue {
    let ascii: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._- ()".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut enc = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b"._-".contains(&b) {
            enc.push(b as char)
        } else {
            enc.push_str(&format!("%{b:02X}"))
        }
    }
    HeaderValue::from_str(&format!(
        "attachment; filename=\"{ascii}\"; filename*=UTF-8''{enc}"
    ))
    .unwrap_or(HeaderValue::from_static("attachment"))
}

async fn download(
    Extension(c): Extension<Conn>,
    Path((id, file)): Path<(String, String)>,
    req: Request,
) -> Response {
    let (parts, _) = req.into_parts(); // a request body is not Sync and must not live across awaits
    let head = parts.method == Method::HEAD;
    let [cookie, range, if_range] = [header::COOKIE, header::RANGE, header::IF_RANGE].map(|n| {
        parts
            .headers
            .get(n)
            .and_then(|v| v.to_str().ok())
            .map(String::from)
    });
    let cookie = cookie.and_then(|v| {
        v.split("; ")
            .find_map(|kv| kv.strip_prefix("__Host-packetlink=").map(String::from))
    });
    let run = async move {
        let auth = c.app.check_cookie(c.peer, cookie.as_deref())?;
        let out = c.app.outgoing(&auth.session, &id, &file)?;
        // The source is locked against changes while offered, so the random file id is a strong validator.
        let etag = format!("\"{file}\"");
        let range = range.filter(|_| if_range.is_none_or(|v| v == etag));
        let (status, start, len) = match range.and_then(|r| parse_range(&r, out.size)) {
            None => (StatusCode::OK, 0, out.size),
            Some(Ok((a, b))) => (StatusCode::PARTIAL_CONTENT, a, b - a + 1),
            Some(Err(())) => {
                let r = (
                    StatusCode::RANGE_NOT_SATISFIABLE,
                    [(header::CONTENT_RANGE, format!("bytes */{}", out.size))],
                );
                return Ok(r.into_response());
            }
        };
        let mut res = Response::new(Body::empty());
        *res.status_mut() = status;
        let hs = res.headers_mut();
        hs.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        );
        hs.insert(header::CONTENT_DISPOSITION, disposition(&out.name));
        hs.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
        hs.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
        if let Ok(v) = HeaderValue::from_str(&etag) {
            hs.insert(header::ETAG, v);
        }
        if status == StatusCode::PARTIAL_CONTENT
            && let Ok(v) =
                HeaderValue::from_str(&format!("bytes {start}-{}/{}", start + len - 1, out.size))
        {
            hs.insert(header::CONTENT_RANGE, v);
        }
        if head {
            return Ok(res);
        }
        let slot = permit(&c.app.down).await?;
        if len == 0 {
            c.app.sent_all(&id, &file);
            return Ok(res);
        }
        *res.body_mut() = Body::from_stream(stream::unfold(Some((start, slot)), move |st| {
            let (c, out, id, file) = (
                c.clone(),
                (out.file.clone(), out.cancel.clone(), out.size),
                id.clone(),
                file.clone(),
            );
            async move {
                let (at, slot) = st?;
                let (src, cancel, size) = out;
                let n = STREAM_BLOCK.min((start + len - at) as usize);
                c.app.pace(n).await;
                let stopped = || Some((Err(std::io::Error::other("stopped")), None));
                if cancel.is_cancelled() {
                    return stopped();
                }
                let app = c.app.clone();
                let block = spawn_blocking(move || {
                    let mut buf = vec![0; n];
                    if let Err(e) = store::read_at(&src, at, &mut buf) {
                        app.source_failed(&id, &file, e);
                        return None;
                    }
                    app.sent(&id, &file, at, &buf);
                    if at + n as u64 == size {
                        app.sent_all(&id, &file);
                    }
                    Some(Bytes::from(buf))
                });
                let Ok(Some(b)) = block.await else {
                    return stopped();
                };
                let at = at + n as u64;
                Some((Ok(b), (at < start + len).then_some((at, slot))))
            }
        }));
        Ok(res)
    };
    run.await.unwrap_or_else(|e: String| refuse(&e))
}

// ---------------------------------------------------------------- events

async fn ws(Extension(c): Extension<Conn>, up: WebSocketUpgrade) -> Response {
    up.max_message_size(4096)
        .max_frame_size(4096)
        .on_upgrade(move |s| async move {
            let closed = c.closed.clone();
            tokio::select! {
                () = closed.cancelled() => {}
                _ = events(c, s) => {}
            }
        })
}

/// The first message must prove the session key. Afterwards only sealed state snapshots flow out.
async fn events(c: Conn, mut s: WebSocket) -> Option<()> {
    let Message::Binary(hello) = timeout(Duration::from_secs(5), s.recv())
        .await
        .ok()??
        .ok()?
    else {
        return None;
    };
    let (auth, nonce, _) = c
        .app
        .open_request("/api/v1/ws", c.peer, &hello, false)
        .ok()?;
    let mut changes = c.app.changes();
    let mut seq = 0u64;
    let mut beat = tokio::time::interval(Duration::from_secs(20));
    loop {
        changes.borrow_and_update();
        let v: Value = c.app.phone_view(&auth.session)?;
        // The sequence number in the AAD lets the page notice dropped or reordered snapshots.
        let aad = [
            &crypto::reply_aad("/api/v1/ws", &nonce)[..],
            &seq.to_be_bytes(),
        ]
        .concat();
        let msg = crypto::seal(&auth.keys.to_phone, &aad, v.to_string().as_bytes());
        timeout(STALL, s.send(Message::Binary(msg.into())))
            .await
            .ok()?
            .ok()?;
        seq += 1;
        tokio::time::sleep(Duration::from_millis(150)).await; // at most ~6 updates a second
        loop {
            tokio::select! {
                r = changes.changed() => { r.ok()?; break }
                _ = beat.tick() => { timeout(STALL, s.send(Message::Ping(Bytes::new()))).await.ok()?.ok()?; }
                m = s.recv() => if let Message::Close(_) = m?.ok()? { return None },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-9", 100), Some(Ok((0, 9))));
        assert_eq!(parse_range("bytes=90-", 100), Some(Ok((90, 99))));
        assert_eq!(parse_range("bytes=-10", 100), Some(Ok((90, 99))));
        assert_eq!(parse_range("bytes=-1000", 100), Some(Ok((0, 99))));
        assert_eq!(parse_range("bytes=0-1000", 100), Some(Ok((0, 99))));
        for bad in ["bytes=100-", "bytes=-0", "bytes=500-600"] {
            assert_eq!(parse_range(bad, 100), Some(Err(())), "{bad}");
        }
        assert_eq!(parse_range("bytes=0-", 0), Some(Err(())));
        for ignored in [
            "bytes=0-1,5-6",
            "items=0-1",
            "bytes=9-1",
            "bytes=a-b",
            "bytes=99999999999999999999999-",
        ] {
            assert_eq!(parse_range(ignored, 100), None, "{ignored}");
        }
    }

    #[test]
    fn disposition_cannot_be_broken_out_of() {
        let v = disposition("a\"\r\nSet-Cookie: x;ộ.html");
        let s = v.to_str().unwrap();
        assert!(
            s.starts_with("attachment; filename=\"a___Set-Cookie_ x__.html\""),
            "{s}"
        );
        assert!(
            s.ends_with("filename*=UTF-8''a%22%0D%0ASet-Cookie%3A%20x%3B%E1%BB%99.html"),
            "{s}"
        );
    }
}
