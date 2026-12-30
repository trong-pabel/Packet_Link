//! Pairing, the single session and every transfer. All authorisation decisions are made here.
//!
//! Lock order: a transfer's sink lock may be held while taking `inner`, never the reverse.

use crate::crypto::{self, Keys};
use crate::lan::{Binding, Deny, Net};
use crate::settings::{self, HistoryItem, MIB, Settings};
use crate::store::{self, Dest, Sink, Source, StoreError};
use crate::{names, tls};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::{Semaphore, watch};
use tokio_util::sync::CancellationToken;

pub const MAX_FILE: u64 = 20 * 1024 * MIB;
pub const MAX_BATCH: u64 = 50 * 1024 * MIB;
pub const MAX_FILES: usize = 500;
pub const MAX_TEXT: usize = 64 * 1024;
const MAX_WAITING: usize = 5;
const MAX_KEPT: usize = 60;
const MAX_ATTEMPTS: u8 = 3;
const MAX_NONCES: usize = 400_000;
const PAIR_TTL: Duration = Duration::from_secs(60);
const IDLE: Duration = Duration::from_secs(30 * 60);
const LIFETIME: Duration = Duration::from_secs(8 * 3600);
const DOWNLOAD_IDLE: Duration = Duration::from_secs(15 * 60);
const DOWNLOAD_GRACE: Duration = Duration::from_secs(5 * 60);

/// Errors are short stable codes; the interfaces translate them. No system text or path leaks.
pub type Res<T> = Result<T, String>;

pub fn code(e: impl Serialize) -> String {
    serde_json::to_value(e)
        .ok()
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_else(|| "internal".into())
}
impl From<StoreError> for String {
    fn from(e: StoreError) -> Self {
        code(e)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Plain HTTP pages, every message sealed with a key that only travels inside the QR code.
    Quick,
    /// HTTPS with the user's certificate; the same sealed messages plus native downloads.
    Https,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Dir {
    ToPhone,
    ToPc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Preparing,
    Offered,
    Active,
    Verifying,
    Done,
    Rejected,
    Cancelled,
    Failed,
    Expired,
}
impl State {
    pub fn is_final(self) -> bool {
        matches!(
            self,
            Self::Done | Self::Rejected | Self::Cancelled | Self::Failed | Self::Expired
        )
    }
}

type SharedSink = Arc<Mutex<Option<Sink>>>;

struct Item {
    id: String,
    name: String,
    size: u64,
    done: u64,
    state: State,
    error: Option<String>,
    danger: bool,
    source: Option<Arc<File>>,
    sink: Option<SharedSink>,
    /// Running hash of an outgoing file, valid while it is read in order.
    hash: Option<(u64, Sha256)>,
    sha256: Option<String>,
    /// Both ends compared the hash.
    verified: bool,
    attempts: u8,
}

impl Item {
    fn new(name: String, size: u64, danger: bool) -> Self {
        Self {
            id: crypto::random_id(),
            name,
            size,
            done: 0,
            state: State::Offered,
            error: None,
            danger,
            source: None,
            sink: None,
            hash: Some((0, Sha256::new())),
            sha256: None,
            verified: false,
            attempts: 1,
        }
    }
    fn close(&mut self, state: State) {
        if !self.state.is_final() {
            self.state = state;
        }
        self.source = None;
        self.sink = None;
        self.hash = None;
    }
    fn view(&self) -> Value {
        json!({ "id": self.id, "name": self.name, "size": self.size, "done": self.done, "state": self.state,
            "error": self.error, "danger": self.danger, "sha256": self.sha256, "verified": self.verified })
    }
}

struct Transfer {
    id: String,
    session: String,
    dir: Dir,
    is_text: bool,
    text: Option<String>,
    text_size: usize,
    state: State,
    error: Option<String>,
    paused: bool,
    files: Vec<Item>,
    zip: Option<Item>,
    chunk: u64,
    dest: Option<Arc<Dest>>,
    created: u64,
    touched: Instant,
    cancel: CancellationToken,
    speed: f64,
    window: (Instant, u64),
}

impl Transfer {
    fn new(session: &str, dir: Dir, chunk: u64) -> Self {
        Self {
            id: crypto::random_id(),
            session: session.into(),
            dir,
            is_text: false,
            text: None,
            text_size: 0,
            state: State::Offered,
            error: None,
            paused: false,
            files: vec![],
            zip: None,
            chunk,
            dest: None,
            created: settings::now(),
            touched: Instant::now(),
            cancel: CancellationToken::new(),
            speed: 0.0,
            window: (Instant::now(), 0),
        }
    }
    fn item(&mut self, file: &str) -> Option<&mut Item> {
        self.files
            .iter_mut()
            .chain(self.zip.as_mut())
            .find(|f| f.id == file)
    }
    fn count(&mut self, bytes: u64) {
        self.touched = Instant::now();
        self.window.1 += bytes;
        let t = self.window.0.elapsed().as_secs_f64();
        if t >= 0.5 {
            let now = self.window.1 as f64 / t;
            self.speed = if self.speed == 0.0 {
                now
            } else {
                self.speed * 0.6 + now * 0.4
            };
            self.window = (Instant::now(), 0);
        }
    }
    fn view(&self, for_pc: bool) -> Value {
        let speed = if self.touched.elapsed() > Duration::from_secs(3) || self.state.is_final() {
            0
        } else {
            self.speed as u64
        };
        let mut v = json!({
            "id": self.id, "dir": self.dir, "kind": if self.is_text { "text" } else { "files" },
            "state": self.state, "error": self.error, "paused": self.paused, "speed": speed, "created": self.created,
            "size": if self.is_text { self.text_size as u64 } else { self.files.iter().map(|f| f.size).sum() },
            "files": self.files.iter().map(Item::view).collect::<Vec<_>>(),
            "zip": self.zip.as_ref().map(Item::view), "chunk": self.chunk,
        });
        if for_pc && self.dir == Dir::ToPc && self.state == State::Done {
            v["text"] = json!(self.text);
        }
        v
    }
}

/// One phone, one key set, both directions, any number of transfers.
struct Session {
    id: String,
    keys: Keys,
    cookie: String,
    peer: Ipv4Addr,
    device: String,
    since: Instant,
    active: Instant,
    seen: HashSet<[u8; crypto::NONCE]>,
}

enum Pairing {
    None,
    Token {
        secret: [u8; 32],
        until: Instant,
    },
    Pending {
        keys: Keys,
        id: String,
        code: String,
        peer: Ipv4Addr,
        device: String,
        until: Instant,
        approved: bool,
    },
}

pub(crate) struct Share {
    pub binding: Binding,
    pub port: u16,
    pub mode: Mode,
    pub origin: String,
    pub stop: CancellationToken,
    /// Covers every open socket; replaced whenever a session ends.
    sockets: CancellationToken,
    pairing: Pairing,
    session: Option<Session>,
    failures: HashMap<Ipv4Addr, (u32, Instant)>,
}

enum Picked {
    Disk(Source),
    Scratch(Arc<File>),
}
struct Queued {
    id: String,
    name: String,
    size: u64,
    hidden: bool,
    in_folder: bool,
    picked: Picked,
}

pub(crate) struct Inner {
    pub settings: Settings,
    pub share: Option<Share>,
    queue: Vec<Queued>,
    transfers: Vec<Transfer>,
    history: Vec<HistoryItem>,
    notice: Option<(String, u64)>,
    notices: u64,
}

pub struct App {
    pub net: Arc<dyn Net>,
    data: PathBuf,
    inner: Mutex<Inner>,
    rev: watch::Sender<u64>,
    pub(crate) up: Arc<Semaphore>,
    pub(crate) down: Arc<Semaphore>,
    pace: tokio::sync::Mutex<Instant>,
}

/// Proof that a request came from the current session.
#[derive(Clone)]
pub(crate) struct Auth {
    pub session: String,
    pub keys: Keys,
}

/// A chosen outgoing file, opened and locked.
pub(crate) struct Outgoing {
    pub file: Arc<File>,
    pub name: String,
    pub size: u64,
    pub chunk: u64,
    pub cancel: CancellationToken,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Meta {
    name: String,
    size: u64,
}

/// Everything the phone may ask for besides moving bytes.
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Rpc {
    Offer {
        files: Vec<Meta>,
    },
    OfferText {
        size: usize,
    },
    PutText {
        id: String,
        text: String,
    },
    GetText {
        id: String,
    },
    Accept {
        id: String,
    },
    Reject {
        id: String,
    },
    Cancel {
        id: String,
    },
    CancelFile {
        id: String,
        file: String,
    },
    Pause {
        id: String,
        paused: bool,
    },
    Offset {
        id: String,
        file: String,
    },
    Restart {
        id: String,
        file: String,
    },
    Complete {
        id: String,
        file: String,
        sha256: String,
    },
    Received {
        id: String,
        file: String,
        sha256: String,
    },
    Zip {
        id: String,
    },
    Disconnect {},
}

fn gone<T>(o: Option<T>) -> Res<T> {
    o.ok_or_else(|| "not_available".into())
}

impl App {
    pub fn new(net: Arc<dyn Net>, data: PathBuf) -> Arc<Self> {
        let settings = settings::load::<Settings>(&data.join("settings.json")).normalized();
        let mut history: Vec<HistoryItem> = settings::load(&data.join("history.json"));
        settings::prune(&mut history, settings::now());
        Arc::new(Self {
            net,
            data,
            inner: Mutex::new(Inner {
                settings,
                share: None,
                queue: vec![],
                transfers: vec![],
                history,
                notice: None,
                notices: 0,
            }),
            rev: watch::channel(0).0,
            up: Arc::new(Semaphore::new(2)),
            down: Arc::new(Semaphore::new(2)),
            pace: tokio::sync::Mutex::new(Instant::now()),
        })
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Inner> {
        // A panic elsewhere must not disable stop/disconnect.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.rev.subscribe()
    }
    fn changed(&self) {
        self.rev.send_modify(|r| *r += 1);
    }
    fn scratch_dir(&self) -> PathBuf {
        self.data.join("tmp")
    }

    /// Shared bandwidth limit: reserves time for `bytes`, then waits for the slot.
    pub(crate) async fn pace(&self, bytes: usize) {
        let mb = self.lock().settings.bandwidth_mb;
        if mb == 0 {
            return;
        }
        let at = {
            let mut next = self.pace.lock().await;
            let at = (*next).max(Instant::now());
            *next = at + Duration::from_secs_f64(bytes as f64 / (f64::from(mb) * 1e6));
            at
        };
        tokio::time::sleep_until(at.into()).await;
    }

    // ------------------------------------------------------------ sharing

    pub(crate) fn set_share(
        &self,
        binding: Binding,
        port: u16,
        mode: Mode,
        host: &str,
    ) -> CancellationToken {
        let scheme = if mode == Mode::Https { "https" } else { "http" };
        let stop = CancellationToken::new();
        self.lock().share = Some(Share {
            binding,
            port,
            mode,
            origin: format!("{scheme}://{host}:{port}"),
            sockets: stop.child_token(),
            stop: stop.clone(),
            pairing: Pairing::None,
            session: None,
            failures: HashMap::new(),
        });
        let _ = self.new_qr();
        stop
    }

    /// Revokes everything at once. The server task then closes the listener and all sockets.
    pub fn stop(&self, reason: Option<&str>) {
        let mut g = self.lock();
        g.end_session(&self.data);
        if let Some(s) = g.share.take() {
            s.stop.cancel();
            tracing::info!(reason = reason.unwrap_or("user"), "sharing stopped");
            if let Some(r) = reason {
                g.notify(r);
            }
        }
        drop(g);
        self.changed();
    }

    /// Replaces any earlier code or waiting request.
    pub fn new_qr(&self) -> Res<()> {
        let mut g = self.lock();
        let s = gone(g.share.as_mut())?;
        if s.session.is_some() {
            return Err("already_connected".into());
        }
        s.pairing = Pairing::Token {
            secret: crypto::random(),
            until: Instant::now() + PAIR_TTL,
        };
        drop(g);
        self.changed();
        Ok(())
    }

    /// Text of the QR code, for the automated tests. The window only ever gets the QR modules.
    #[doc(hidden)]
    pub fn pairing_url(&self) -> Option<String> {
        let g = self.lock();
        let s = g.share.as_ref()?;
        match &s.pairing {
            Pairing::Token { secret, .. } => {
                Some(format!("{}/#pair={}", s.origin, hex::encode(secret)))
            }
            _ => None,
        }
    }

    pub fn answer_pairing(&self, request: &str, allow: bool) -> Res<()> {
        let mut g = self.lock();
        let s = gone(g.share.as_mut())?;
        match &mut s.pairing {
            Pairing::Pending {
                code,
                approved,
                until,
                ..
            } if code == request && *until > Instant::now() => {
                if allow {
                    *approved = true;
                } else {
                    s.pairing = Pairing::None;
                }
            }
            _ => return Err("pairing_expired".into()),
        }
        drop(g);
        self.changed();
        Ok(())
    }

    pub fn disconnect(&self, notice: Option<&str>) {
        let mut g = self.lock();
        g.end_session(&self.data);
        if let Some(n) = notice {
            g.notify(n);
        }
        drop(g);
        self.changed();
    }

    /// Called right after `accept` and before every request.
    pub(crate) fn admit(&self, local: Ipv4Addr, peer: Ipv4Addr) -> Result<(), Deny> {
        let binding = {
            let g = self.lock();
            let s = g.share.as_ref().ok_or(Deny::NetworkChanged)?;
            // While a phone is connected nobody else is even answered.
            if s.session.as_ref().is_some_and(|x| x.peer != peer) {
                return Err(Deny::PeerOtherSubnet);
            }
            if s.failures
                .get(&peer)
                .is_some_and(|f| f.0 >= 10 && f.1.elapsed() < PAIR_TTL)
            {
                return Err(Deny::PeerOtherSubnet);
            }
            s.binding.clone()
        };
        self.net.admit(&binding, local, peer)
    }

    /// Re-reads the network state if Windows reported a change. False means sharing was stopped.
    pub(crate) fn revalidate(&self, force: bool) -> bool {
        let Some(binding) = self.lock().share.as_ref().map(|s| s.binding.clone()) else {
            return false;
        };
        if force || self.net.signal().is_dirty() {
            let mark = self.net.signal().mark();
            if !self.net.still_valid(&binding) {
                self.stop(Some("network_changed"));
                return false;
            }
            // Only now: requests arriving during the check must wait for their own check.
            self.net.signal().clear(mark);
        }
        true
    }

    /// True once somebody else is connected.
    pub(crate) fn is_outsider(&self, peer: Ipv4Addr) -> bool {
        self.lock().session().is_some_and(|s| s.peer != peer)
    }

    pub(crate) fn sockets(&self) -> Option<CancellationToken> {
        self.lock().share.as_ref().map(|s| s.sockets.clone())
    }

    fn failed(&self, peer: Ipv4Addr) {
        let mut g = self.lock();
        let Some(s) = g.share.as_mut() else { return };
        if s.failures.len() > 1000 {
            s.failures.retain(|_, f| f.1.elapsed() < PAIR_TTL);
        }
        let f = s.failures.entry(peer).or_insert((0, Instant::now()));
        if f.1.elapsed() >= PAIR_TTL {
            *f = (0, Instant::now());
        }
        f.0 += 1;
    }

    // ------------------------------------------------------------ pairing (phone side)

    /// `step` is "exchange", "status" or "claim". Returns the sealed reply and, once, the cookie.
    pub(crate) fn pair(
        &self,
        step: &str,
        peer: Ipv4Addr,
        device: String,
        sealed: &[u8],
    ) -> Res<(Vec<u8>, Option<String>)> {
        let path = format!("/api/v1/pair/{step}");
        let (r, bad_key) = self.pair_inner(step, &path, peer, device, sealed);
        if bad_key {
            self.failed(peer);
        }
        self.changed();
        r
    }

    #[allow(clippy::type_complexity)]
    fn pair_inner(
        &self,
        step: &str,
        path: &str,
        peer: Ipv4Addr,
        device: String,
        sealed: &[u8],
    ) -> (Res<(Vec<u8>, Option<String>)>, bool) {
        let expired = || Err("pairing_expired".to_string());
        let mut g = self.lock();
        let Some(s) = g.share.as_mut().filter(|s| s.session.is_none()) else {
            return (expired(), false);
        };
        let now = Instant::now();
        let keys = match &s.pairing {
            Pairing::Token { secret, until } if step == "exchange" && *until > now => {
                Keys::derive(secret, "pair")
            }
            Pairing::Pending {
                keys,
                until,
                peer: p,
                ..
            } if step != "exchange" && *until > now && *p == peer => keys.clone(),
            _ => return (expired(), false),
        };
        let Some((nonce, msg)) = crypto::open(&keys.to_pc, path.as_bytes(), sealed) else {
            return (expired(), true);
        };
        let reply = |v: Value| {
            crypto::seal(
                &keys.to_phone,
                &crypto::reply_aad(path, &nonce),
                v.to_string().as_bytes(),
            )
        };

        if step == "exchange" {
            // Replacing the token under the lock is what makes it single use.
            let id = crypto::random_id() + &crypto::random_id();
            let code = format!(
                "{:06}",
                u64::from_le_bytes(crypto::random::<8>()) % 1_000_000
            );
            let out = reply(json!({ "id": id, "code": code }));
            s.pairing = Pairing::Pending {
                keys,
                id,
                code,
                peer,
                device,
                until: now + PAIR_TTL,
                approved: false,
            };
            return (Ok((out, None)), false);
        }

        #[derive(Deserialize)]
        struct Ticket {
            id: String,
        }
        let Pairing::Pending {
            id,
            approved,
            device,
            ..
        } = &s.pairing
        else {
            return (expired(), false);
        };
        if serde_json::from_slice::<Ticket>(&msg)
            .ok()
            .is_none_or(|t| t.id != *id)
        {
            return (expired(), true);
        }
        match (step, *approved) {
            ("status", ok) => (Ok((reply(json!({ "approved": ok })), None)), false),
            ("claim", true) => {
                let secret = crypto::random::<32>();
                let session = Session {
                    id: crypto::random_id(),
                    keys: Keys::derive(&secret, "session"),
                    cookie: hex::encode(crypto::random::<32>()),
                    peer,
                    device: device.clone(),
                    since: now,
                    active: now,
                    seen: HashSet::new(),
                };
                let out = reply(json!({ "secret": hex::encode(secret) }));
                let cookie = (s.mode == Mode::Https).then(|| session.cookie.clone());
                s.pairing = Pairing::None;
                s.session = Some(session);
                g.transfers.clear(); // nothing from an earlier phone is visible to this one
                tracing::info!("a phone was paired");
                (Ok((out, cookie)), false)
            }
            _ => (Err("not_approved".into()), false),
        }
    }

    // ------------------------------------------------------------ session

    /// Authenticates one sealed request. Each nonce works once, so captured requests are useless.
    pub(crate) fn open_request(
        &self,
        path: &str,
        peer: Ipv4Addr,
        sealed: &[u8],
        activity: bool,
    ) -> Res<(Auth, Vec<u8>, Vec<u8>)> {
        let denied = || "session_ended".to_string();
        let (id, keys) = {
            let g = self.lock();
            let s = g.session().filter(|s| s.peer == peer).ok_or_else(denied)?;
            (s.id.clone(), s.keys.clone())
        };
        let Some((nonce, msg)) = crypto::open(&keys.to_pc, path.as_bytes(), sealed) else {
            self.failed(peer);
            return Err(denied());
        };
        let mut g = self.lock();
        let s = g
            .share
            .as_mut()
            .and_then(|s| s.session.as_mut())
            .filter(|s| s.id == id)
            .ok_or_else(denied)?;
        if s.seen.len() >= MAX_NONCES || !s.seen.insert(nonce) {
            return Err(denied());
        }
        if activity {
            s.active = Instant::now();
        }
        Ok((Auth { session: id, keys }, nonce.to_vec(), msg))
    }

    /// Native HTTPS downloads cannot carry a sealed body, so they use the `__Host-` cookie.
    pub(crate) fn check_cookie(&self, peer: Ipv4Addr, cookie: Option<&str>) -> Res<Auth> {
        let mut g = self.lock();
        let share = gone(g.share.as_mut())?;
        let https = share.mode == Mode::Https;
        let s = share.session.as_mut().filter(|s| {
            // Comparing digests keeps the comparison time independent of the secret.
            https
                && s.peer == peer
                && cookie.is_some_and(|c| Sha256::digest(c) == Sha256::digest(&s.cookie))
        });
        let s = s.ok_or("session_ended")?;
        s.active = Instant::now();
        Ok(Auth {
            session: s.id.clone(),
            keys: s.keys.clone(),
        })
    }

    pub(crate) fn rpc(self: &Arc<Self>, auth: &Auth, r: Rpc) -> Res<Value> {
        let out = self.rpc_inner(auth, r);
        self.changed();
        out
    }

    fn rpc_inner(self: &Arc<Self>, auth: &Auth, r: Rpc) -> Res<Value> {
        let sid = &auth.session;
        match r {
            Rpc::Offer { files } => {
                if files.is_empty() || files.len() > MAX_FILES {
                    return Err("too_many_files".into());
                }
                let total = files
                    .iter()
                    .try_fold(0u64, |a, f| a.checked_add(f.size))
                    .unwrap_or(u64::MAX);
                if total > MAX_BATCH
                    || files
                        .iter()
                        .any(|f| f.size > MAX_FILE || f.name.len() > 4096)
                {
                    return Err("too_large".into());
                }
                let mut g = self.lock();
                g.check_waiting(sid)?;
                let chunk = u64::from(g.settings.chunk_mib) * MIB;
                let mut t = Transfer::new(sid, Dir::ToPc, chunk);
                t.files = files
                    .iter()
                    .map(|f| {
                        Item::new(
                            names::sanitize(&f.name),
                            f.size,
                            names::is_dangerous(&f.name),
                        )
                    })
                    .collect();
                let reply = json!({ "id": t.id, "files": t.files.iter().map(|f| &f.id).collect::<Vec<_>>() });
                g.push(t);
                Ok(reply)
            }
            Rpc::OfferText { size } => {
                if size == 0 || size > MAX_TEXT {
                    return Err("too_large".into());
                }
                let mut g = self.lock();
                g.check_waiting(sid)?;
                let mut t = Transfer::new(sid, Dir::ToPc, 0);
                t.is_text = true;
                t.text_size = size;
                let id = t.id.clone();
                g.push(t);
                Ok(json!({ "id": id }))
            }
            Rpc::PutText { id, text } => {
                let mut g = self.lock();
                let t = g.find(sid, &id, Dir::ToPc)?;
                if !t.is_text || t.state != State::Active || text.len() != t.text_size {
                    return Err("not_available".into());
                }
                t.text = Some(text);
                g.finish(&id, State::Done, None, &self.data);
                Ok(Value::Null)
            }
            Rpc::GetText { id } => {
                let mut g = self.lock();
                let t = g.find(sid, &id, Dir::ToPhone)?;
                if !t.is_text || !matches!(t.state, State::Active | State::Done) {
                    return Err("not_available".into());
                }
                let text = t.text.clone();
                g.finish(&id, State::Done, None, &self.data);
                Ok(json!({ "text": text }))
            }
            Rpc::Accept { id } => {
                let mut g = self.lock();
                let t = g.find(sid, &id, Dir::ToPhone)?;
                t.accept()?;
                Ok(Value::Null)
            }
            Rpc::Reject { id } => {
                let mut g = self.lock();
                if g.find(sid, &id, Dir::ToPhone)?.state != State::Offered {
                    return Err("not_available".into());
                }
                g.finish(&id, State::Rejected, None, &self.data);
                Ok(Value::Null)
            }
            Rpc::Cancel { id } => {
                let mut g = self.lock();
                gone(g.transfers.iter().find(|t| t.id == id && t.session == *sid))?;
                g.finish(&id, State::Cancelled, None, &self.data);
                Ok(Value::Null)
            }
            Rpc::CancelFile { id, file } => {
                let mut g = self.lock();
                gone(g.transfers.iter().find(|t| t.id == id && t.session == *sid))?;
                g.cancel_file(&id, &file, &self.data)?;
                Ok(Value::Null)
            }
            Rpc::Pause { id, paused } => {
                let mut g = self.lock();
                let t = gone(
                    g.transfers
                        .iter_mut()
                        .find(|t| t.id == id && t.session == *sid),
                )?;
                t.set_paused(paused)?;
                Ok(Value::Null)
            }
            Rpc::Offset { id, file } => {
                let sink = self.sink(sid, &id, &file)?;
                let g = sink.lock().unwrap_or_else(|e| e.into_inner());
                let s = gone(g.as_ref())?;
                Ok(json!({ "next": s.next(), "sha256": s.prefix_hash() }))
            }
            Rpc::Restart { id, file } => {
                {
                    let mut g = self.lock();
                    let t = g.find(sid, &id, Dir::ToPc)?;
                    let f = gone(t.item(&file))?;
                    let retry =
                        f.state == State::Failed && f.error.as_deref() == Some("hash_mismatch");
                    if f.attempts >= MAX_ATTEMPTS || !(retry || f.state == State::Active) {
                        return Err("not_available".into());
                    }
                    f.attempts += 1;
                    f.done = 0;
                    f.error = None;
                    f.state = State::Active;
                }
                let sink = self.sink(sid, &id, &file)?;
                gone(sink.lock().unwrap_or_else(|e| e.into_inner()).as_mut())?.restart();
                Ok(Value::Null)
            }
            Rpc::Complete { id, file, sha256 } => self.complete(sid, &id, &file, &sha256),
            Rpc::Received { id, file, sha256 } => {
                let mut g = self.lock();
                let t = g.find(sid, &id, Dir::ToPhone)?;
                // Checked first: if the first answer was lost, the phone still holds an unsaved file.
                if t.item(&file).is_some_and(|f| f.verified) {
                    return Ok(json!({ "verified": true }));
                }
                if t.state != State::Active {
                    return Err("not_available".into());
                }
                let is_zip = t.zip.as_ref().is_some_and(|z| z.id == file);
                let f = gone(t.item(&file))?;
                let ours = if f.size == 0 {
                    store::sha256_hex(Sha256::new()) // nothing was ever read
                } else {
                    gone(f.sha256.clone())?
                };
                if !ours.eq_ignore_ascii_case(&sha256) {
                    f.state = State::Failed;
                    f.error = Some("hash_mismatch".into());
                    return Err("hash_mismatch".into());
                }
                f.verified = true;
                f.state = State::Done;
                f.source = None;
                if is_zip {
                    for f in &mut t.files {
                        f.done = f.size;
                        f.close(State::Done);
                    }
                }
                g.settle(&id, &self.data);
                Ok(json!({ "verified": true }))
            }
            Rpc::Zip { id } => self.zip_for_phone(sid, &id),
            Rpc::Disconnect {} => {
                self.disconnect(Some("phone_disconnected"));
                Ok(Value::Null)
            }
        }
    }

    // ------------------------------------------------------------ phone -> PC bytes

    fn sink(&self, session: &str, id: &str, file: &str) -> Res<SharedSink> {
        let (slot, dest, size, chunk) = {
            let mut g = self.lock();
            let t = g.find(session, id, Dir::ToPc)?;
            if t.state != State::Active || t.is_text {
                return Err("not_available".into());
            }
            let (dest, chunk) = (gone(t.dest.clone())?, t.chunk);
            let f = gone(t.item(file))?;
            if f.state != State::Active {
                return Err("not_available".into());
            }
            (
                f.sink.get_or_insert_with(Default::default).clone(),
                dest,
                f.size,
                chunk,
            )
        };
        let mut s = slot.lock().unwrap_or_else(|e| e.into_inner());
        if s.is_none() {
            match Sink::create(&dest, size, chunk) {
                Ok(new) => *s = Some(new),
                Err(e) => {
                    self.fail_file(id, file, e);
                    return Err(e.into());
                }
            }
        }
        drop(s);
        Ok(slot)
    }

    fn fail_file(&self, id: &str, file: &str, e: StoreError) {
        let mut g = self.lock();
        if let Some(f) = g
            .transfers
            .iter_mut()
            .find(|t| t.id == id)
            .and_then(|t| t.item(file))
        {
            f.close(State::Failed);
            f.error = Some(e.into());
        }
        g.settle(id, &self.data);
        drop(g);
        self.changed();
    }

    /// Largest plaintext chunk of an accepted upload, or an error before any body is read.
    pub(crate) fn chunk_limit(&self, id: &str, file: &str) -> Res<u64> {
        let mut g = self.lock();
        let sid = gone(g.session())?.id.clone();
        let t = g.find(&sid, id, Dir::ToPc)?;
        if t.paused {
            return Err("paused".into());
        }
        let (state, chunk) = (t.state, t.chunk);
        let ok = state == State::Active && t.item(file).is_some_and(|f| f.state == State::Active);
        if ok {
            Ok(chunk)
        } else {
            Err("not_available".into())
        }
    }

    /// Blocking: runs on the blocking pool.
    pub(crate) fn write_chunk(
        &self,
        auth: &Auth,
        id: &str,
        file: &str,
        index: u64,
        data: &[u8],
    ) -> Res<Value> {
        let sink = self.sink(&auth.session, id, file)?;
        let mut s = sink.lock().unwrap_or_else(|e| e.into_inner());
        let k = gone(s.as_mut())?;
        let r = k.write(index, data);
        let (next, written) = (k.next(), k.written());
        match r {
            Ok(new) => {
                let mut g = self.lock();
                let t = g.find(&auth.session, id, Dir::ToPc)?;
                t.count(new);
                if let Some(f) = t.item(file).filter(|f| f.state == State::Active) {
                    f.done = written;
                }
                drop(g);
                self.changed();
                Ok(json!({ "next": next }))
            }
            Err(StoreError::OutOfOrder) => Err("out_of_order".into()),
            Err(StoreError::TooLong) => Err("bad_chunk".into()),
            Err(e) => {
                *s = None;
                drop(s);
                self.fail_file(id, file, e);
                Err(e.into())
            }
        }
    }

    fn complete(&self, session: &str, id: &str, file: &str, sha256: &str) -> Res<Value> {
        {
            let mut g = self.lock();
            let f = gone(g.find(session, id, Dir::ToPc)?.item(file))?;
            if f.state == State::Done && f.sha256.as_deref() == Some(sha256) {
                return Ok(json!({ "name": f.name })); // the first answer was lost on the way
            }
        }
        let sink = self.sink(session, id, file)?; // also creates empty files
        let mut s = sink.lock().unwrap_or_else(|e| e.into_inner());
        {
            let mut g = self.lock();
            let f = gone(g.find(session, id, Dir::ToPc)?.item(file))?;
            if f.state != State::Active {
                return Err("not_available".into());
            }
            f.state = State::Verifying;
        }
        let verdict = gone(s.as_ref())?.verify(sha256);
        // Publishing happens under the state lock: a cancel is either before it or after it.
        let mut g = self.lock();
        let t = g.find(session, id, Dir::ToPc)?;
        let dest = gone(t.dest.clone())?;
        let f = gone(t.item(file))?;
        if f.state != State::Verifying {
            return Err("not_available".into());
        }
        let out = verdict.and_then(|h| {
            Ok((
                h,
                gone(s.take())
                    .map_err(|_| StoreError::Incomplete)?
                    .publish(&dest, &f.name)?,
            ))
        });
        match out {
            Ok((hash, name)) => {
                f.sha256 = Some(hash);
                f.verified = true;
                f.name = name.clone();
                f.done = f.size;
                f.close(State::Done);
                g.settle(id, &self.data);
                Ok(json!({ "name": name }))
            }
            Err(StoreError::Incomplete) => {
                f.state = State::Active;
                Err("incomplete".into())
            }
            Err(StoreError::HashMismatch) if f.attempts < MAX_ATTEMPTS => {
                f.state = State::Failed; // the sink stays for a restart, nothing is visible on disk
                f.error = Some("hash_mismatch".into());
                Err("hash_mismatch".into())
            }
            Err(e) => {
                f.close(State::Failed);
                f.error = Some(e.into());
                g.settle(id, &self.data);
                Err(e.into())
            }
        }
    }

    // ------------------------------------------------------------ PC -> phone bytes

    pub(crate) fn outgoing(&self, session: &str, id: &str, file: &str) -> Res<Outgoing> {
        let mut g = self.lock();
        let quick = g.share.as_ref().is_some_and(|s| s.mode == Mode::Quick);
        let max = u64::from(g.settings.quick_download_max_mib) * MIB;
        let t = g.find(session, id, Dir::ToPhone)?;
        if t.state != State::Active {
            return Err("not_available".into());
        }
        if t.paused {
            return Err("paused".into());
        }
        let (cancel, chunk) = (t.cancel.clone(), t.chunk);
        let f = gone(t.item(file))?;
        if !matches!(f.state, State::Active | State::Done) {
            return Err("not_available".into());
        }
        if quick && f.size > max {
            return Err("too_big_for_quick".into());
        }
        Ok(Outgoing {
            file: gone(f.source.clone())?,
            name: f.name.clone(),
            size: f.size,
            chunk,
            cancel,
        })
    }

    /// Records bytes handed to the socket and hashes them while they are in order.
    pub(crate) fn sent(&self, id: &str, file: &str, offset: u64, data: &[u8]) {
        let taken = {
            let mut g = self.lock();
            g.transfers
                .iter_mut()
                .find(|t| t.id == id)
                .and_then(|t| t.item(file))
                .and_then(|f| f.hash.take_if(|h| h.0 == offset))
        };
        let hashed = taken.map(|(at, mut h)| {
            h.update(data);
            (at + data.len() as u64, h)
        });
        let mut g = self.lock();
        let Some(t) = g.transfers.iter_mut().find(|t| t.id == id) else {
            return;
        };
        t.count(data.len() as u64);
        let session = t.session.clone();
        let Some(f) = t.item(file) else { return };
        if let Some((at, h)) = hashed {
            if at == f.size {
                f.sha256 = Some(store::sha256_hex(h));
            } else {
                f.hash = Some((at, h));
            }
        }
        f.done = f.done.max(offset + data.len() as u64);
        // A long native download is the only traffic of its session and must keep it alive.
        let current = g.share.as_mut().and_then(|s| s.session.as_mut());
        if let Some(s) = current.filter(|s| s.id == session) {
            s.active = Instant::now();
        }
        drop(g);
        self.changed();
    }

    /// A native download handed over its last byte. Whether iOS stored it cannot be known.
    pub(crate) fn sent_all(&self, id: &str, file: &str) {
        let mut g = self.lock();
        if let Some(t) = g.transfers.iter_mut().find(|t| t.id == id) {
            let is_zip = t.zip.as_ref().is_some_and(|z| z.id == file);
            if let Some(f) = t.item(file).filter(|f| f.state == State::Active) {
                f.state = State::Done;
            }
            if is_zip {
                for f in t.files.iter_mut().filter(|f| f.state == State::Active) {
                    f.done = f.size;
                    f.state = State::Done;
                }
            }
        }
        drop(g);
        self.changed();
    }

    pub(crate) fn source_failed(&self, id: &str, file: &str, e: StoreError) {
        self.fail_file(id, file, e);
    }

    fn zip_for_phone(self: &Arc<Self>, session: &str, id: &str) -> Res<Value> {
        let (entries, cancel) = {
            let mut g = self.lock();
            let quick = g.share.as_ref().is_some_and(|s| s.mode == Mode::Quick);
            let max = u64::from(g.settings.quick_download_max_mib) * MIB;
            let t = g.find(session, id, Dir::ToPhone)?;
            if t.state != State::Active || t.is_text || t.zip.is_some() || t.files.len() < 2 {
                return Err("not_available".into());
            }
            let entries: Vec<_> = t
                .files
                .iter()
                .filter_map(|f| Some((f.name.clone(), f.source.clone()?, f.size)))
                .collect();
            let total: u64 = entries.iter().map(|e| e.2 + 1024).sum();
            if quick && total > max {
                return Err("too_big_for_quick".into());
            }
            let mut z = Item::new("Packet Link.zip".into(), total, false);
            z.state = State::Preparing;
            t.zip = Some(z);
            (entries, t.cancel.clone())
        };
        let (app, id) = (self.clone(), id.to_string());
        tokio::task::spawn_blocking(move || {
            let r = store::build_zip(&app.scratch_dir(), &entries, |n| {
                app.zip_progress(&id, n, &cancel)
            });
            let mut g = app.lock();
            if let Some(z) = g
                .transfers
                .iter_mut()
                .find(|t| t.id == id && !t.state.is_final())
                .and_then(|t| t.zip.as_mut())
                .filter(|z| z.state == State::Preparing)
            {
                match r {
                    Ok((f, len)) => {
                        (z.source, z.size, z.done, z.state) =
                            (Some(Arc::new(f)), len, 0, State::Active)
                    }
                    Err(e) => (z.error, z.state) = (Some(e.into()), State::Failed),
                }
            }
            drop(g);
            app.changed();
        });
        Ok(Value::Null)
    }

    fn zip_progress(&self, id: &str, bytes: u64, cancel: &CancellationToken) -> bool {
        let mut g = self.lock();
        let mut wanted = !cancel.is_cancelled();
        if let Some(t) = g.transfers.iter_mut().find(|t| t.id == id) {
            t.count(bytes);
            let target = if t.state == State::Preparing {
                t.files.first_mut()
            } else {
                t.zip.as_mut()
            };
            if let Some(z) = target {
                z.done += bytes;
                wanted &= !z.state.is_final();
            }
        }
        drop(g);
        self.changed();
        wanted
    }

    // ------------------------------------------------------------ PC user: queue and sending

    pub fn queue_paths(&self, paths: Vec<PathBuf>) {
        for p in paths {
            let r = if store::is_remote_path(&p) {
                Err(StoreError::NotLocal.into())
            } else if p.is_dir() {
                self.queue_folder(&p)
            } else {
                self.queue_file(&p, None)
            };
            if let Err(e) = r {
                self.lock().notify(&e);
            }
        }
        self.changed();
    }

    fn queue_file(&self, p: &Path, rel: Option<String>) -> Res<()> {
        let s = Source::inspect(p)?;
        let in_folder = rel.is_some();
        let name = rel.unwrap_or_else(|| {
            names::sanitize(&p.file_name().unwrap_or_default().to_string_lossy())
        });
        self.enqueue(Queued {
            id: crypto::random_id(),
            name,
            size: s.size,
            hidden: s.hidden,
            in_folder,
            picked: Picked::Disk(s),
        })
    }

    fn queue_folder(&self, p: &Path) -> Res<()> {
        let files = store::walk(p, MAX_FILES).map_err(|e| {
            if e == StoreError::TooLong {
                "too_many_files".into()
            } else {
                String::from(e)
            }
        })?;
        for (path, rel) in files {
            self.queue_file(&path, Some(rel))?;
        }
        Ok(())
    }

    /// An image the user pasted into the window.
    pub fn queue_bytes(&self, name: &str, data: &[u8]) -> Res<()> {
        use std::io::Write;
        let mut f = store::scratch(&self.scratch_dir())?;
        f.write_all(data)
            .map_err(|_| String::from(StoreError::WriteFailed))?;
        let q = Queued {
            id: crypto::random_id(),
            name: names::sanitize(name),
            size: data.len() as u64,
            hidden: false,
            in_folder: false,
            picked: Picked::Scratch(Arc::new(f)),
        };
        self.enqueue(q)?;
        self.changed();
        Ok(())
    }

    fn enqueue(&self, q: Queued) -> Res<()> {
        let mut g = self.lock();
        if g.queue.len() >= MAX_FILES {
            return Err("too_many_files".into());
        }
        if q.size > MAX_FILE || g.queue.iter().map(|q| q.size).sum::<u64>() + q.size > MAX_BATCH {
            return Err("too_large".into());
        }
        g.queue.push(q);
        Ok(())
    }

    pub fn queue_remove(&self, id: Option<&str>) {
        self.lock().queue.retain(|q| id.is_some_and(|i| q.id != i));
        self.changed();
    }

    /// Offers the queue to the phone that is connected right now. Nothing is ever offered implicitly.
    pub fn send_queue(self: &Arc<Self>, as_zip: bool) -> Res<()> {
        let (session, queue) = {
            let mut g = self.lock();
            let s = g.session().ok_or("not_connected")?.id.clone();
            if g.queue.is_empty() {
                return Err("queue_empty".into());
            }
            g.check_waiting(&s)?;
            (s, std::mem::take(&mut g.queue))
        };
        let opened: Res<Vec<_>> = queue
            .iter()
            .map(|q| {
                let f = match &q.picked {
                    Picked::Disk(s) => Arc::new(s.open()?),
                    Picked::Scratch(f) => f.clone(),
                };
                Ok((q.name.clone(), f, q.size))
            })
            .collect();
        let restore = |mut g: MutexGuard<Inner>, queue, e: String| {
            let newer = std::mem::replace(&mut g.queue, queue);
            g.queue.extend(newer);
            drop(g);
            self.changed();
            Err(e)
        };
        let opened = match opened {
            Ok(o) => o,
            Err(e) => return restore(self.lock(), queue, e),
        };
        let mut t = Transfer::new(
            &session,
            Dir::ToPhone,
            u64::from(self.lock().settings.chunk_mib) * MIB,
        );
        let (id, cancel) = (t.id.clone(), t.cancel.clone());
        if as_zip {
            let top = opened[0]
                .0
                .split('/')
                .next()
                .filter(|_| opened[0].0.contains('/'))
                .unwrap_or("Packet Link");
            t.files = vec![Item::new(
                format!("{top}.zip"),
                opened.iter().map(|o| o.2).sum(),
                false,
            )];
            t.state = State::Preparing;
        } else {
            t.files = opened
                .iter()
                .map(|(name, f, size)| {
                    let plain = name.rsplit('/').next().unwrap_or(name).to_string();
                    let danger = names::is_dangerous(&plain);
                    Item {
                        source: Some(f.clone()),
                        ..Item::new(plain, *size, danger)
                    }
                })
                .collect();
        }
        {
            let mut g = self.lock();
            if g.session().is_none_or(|s| s.id != session) {
                return restore(g, queue, "not_connected".into());
            }
            g.push(t);
        }
        self.changed();
        if as_zip {
            let app = self.clone();
            std::thread::spawn(move || {
                let r = store::build_zip(&app.scratch_dir(), &opened, |n| {
                    app.zip_progress(&id, n, &cancel)
                });
                let mut g = app.lock();
                match r {
                    Ok((f, len)) => {
                        if let Some(t) = g
                            .transfers
                            .iter_mut()
                            .find(|t| t.id == id && t.state == State::Preparing)
                        {
                            let z = &mut t.files[0];
                            (z.source, z.size, z.done) = (Some(Arc::new(f)), len, 0);
                            t.state = State::Offered;
                        }
                    }
                    Err(e) => g.finish(&id, State::Failed, Some(e.into()), &app.data),
                }
                drop(g);
                app.changed();
            });
        }
        Ok(())
    }

    pub fn send_text(&self, text: String) -> Res<()> {
        if text.is_empty() || text.len() > MAX_TEXT {
            return Err("too_large".into());
        }
        let mut g = self.lock();
        let s = g.session().ok_or("not_connected")?.id.clone();
        g.check_waiting(&s)?;
        let mut t = Transfer::new(&s, Dir::ToPhone, 0);
        t.is_text = true;
        t.text_size = text.len();
        t.text = Some(text);
        g.push(t);
        drop(g);
        self.changed();
        Ok(())
    }

    // ------------------------------------------------------------ PC user: decisions

    pub fn receive_dir(&self) -> Option<PathBuf> {
        let d = self.lock().settings.receive_dir.clone();
        d.or_else(|| Some(crate::downloads_dir()?.join("Packet Link")))
    }

    /// Only the desktop calls this. Dangerous names need `confirmed`.
    pub fn accept_incoming(&self, id: &str, dir: Option<PathBuf>, confirmed: bool) -> Res<()> {
        let sizes: Vec<u64> = {
            let g = self.lock();
            let t = gone(
                g.transfers
                    .iter()
                    .find(|t| t.id == id && t.dir == Dir::ToPc && t.state == State::Offered),
            )?;
            if !confirmed && t.files.iter().any(|f| f.danger) {
                return Err("needs_confirmation".into());
            }
            t.files.iter().map(|f| f.size).collect()
        };
        let dest = match dir.or_else(|| self.receive_dir()) {
            _ if sizes.is_empty() => None,
            Some(d) => Some(Arc::new(Dest::open(&d)?)),
            None => return Err("destination_unusable".into()),
        };
        if let Some(d) = &dest {
            // Space already promised to other running transfers counts as used.
            let reserved = self.lock().reserved();
            d.check(&sizes)?;
            store::ensure_space(d.path(), sizes.iter().sum::<u64>().saturating_add(reserved))?;
        }
        let mut g = self.lock();
        let t = gone(g.transfers.iter_mut().find(|t| t.id == id))?;
        t.accept()?;
        t.dest = dest;
        drop(g);
        self.changed();
        Ok(())
    }

    pub fn reject_incoming(&self, id: &str) -> Res<()> {
        let mut g = self.lock();
        gone(
            g.transfers
                .iter()
                .find(|t| t.id == id && t.dir == Dir::ToPc && t.state == State::Offered),
        )?;
        g.finish(id, State::Rejected, None, &self.data);
        drop(g);
        self.changed();
        Ok(())
    }

    pub fn cancel(&self, id: &str, file: Option<&str>) -> Res<()> {
        let mut g = self.lock();
        match file {
            Some(f) => g.cancel_file(id, f, &self.data)?,
            None => g.finish(id, State::Cancelled, None, &self.data),
        }
        drop(g);
        self.changed();
        Ok(())
    }

    pub fn pause(&self, id: &str, paused: bool) -> Res<()> {
        gone(self.lock().transfers.iter_mut().find(|t| t.id == id))?.set_paused(paused)?;
        self.changed();
        Ok(())
    }

    pub fn clear_finished(&self) {
        self.lock().transfers.retain(|t| !t.state.is_final());
        self.changed();
    }

    // ------------------------------------------------------------ settings, history, views

    pub fn settings(&self) -> Settings {
        self.lock().settings.clone()
    }

    pub fn update_settings(&self, new: Settings) -> Res<()> {
        let new = new.normalized();
        let mut g = self.lock();
        settings::save(&self.data.join("settings.json"), &new).map_err(|_| "write_failed")?;
        g.settings = new;
        drop(g);
        self.changed();
        Ok(())
    }

    pub fn history(&self) -> Vec<HistoryItem> {
        self.lock().history.clone()
    }

    pub fn clear_history(&self) -> Res<()> {
        self.lock().history.clear();
        match std::fs::remove_file(self.data.join("history.json")) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err("write_failed".into()),
            _ => Ok(()),
        }
    }

    /// Everything the desktop window shows.
    pub fn desktop_view(&self) -> Value {
        let g = self.lock();
        let left = |until: Instant| until.saturating_duration_since(Instant::now()).as_secs();
        let share = g.share.as_ref().map(|s| {
            let pairing = match &s.pairing {
                Pairing::Token { secret, until } if left(*until) > 0 => {
                    let url = format!("{}/#pair={}", s.origin, hex::encode(secret));
                    json!({ "step": "qr", "qr": qr(&url), "left": left(*until) })
                }
                Pairing::Pending { code, device, peer, until, approved, .. } if left(*until) > 0 => {
                    json!({ "step": if *approved { "approved" } else { "pending" }, "code": code, "device": device, "ip": peer, "left": left(*until) })
                }
                _ => json!({ "step": "none" }),
            };
            json!({
                "ip": s.binding.ip, "prefix": s.binding.prefix, "port": s.port, "origin": s.origin, "mode": s.mode,
                "adapter": s.binding.adapter.name, "kind": s.binding.kind, "pairing": pairing,
                "session": s.session.as_ref().map(|x| json!({
                    "device": x.device, "ip": x.peer, "seconds": x.since.elapsed().as_secs(), "ends_in": left(x.since + LIFETIME),
                })),
            })
        });
        json!({
            "share": share,
            "transfers": g.transfers.iter().rev().map(|t| t.view(true)).collect::<Vec<_>>(),
            "queue": g.queue.iter().map(|q| json!({ "id": q.id, "name": q.name, "size": q.size, "hidden": q.hidden, "in_folder": q.in_folder })).collect::<Vec<_>>(),
            "notice": g.notice.as_ref().map(|n| json!({ "code": n.0, "n": n.1 })),
            "quick_max": u64::from(g.settings.quick_download_max_mib) * MIB,
        })
    }

    /// What the connected phone may know. `None` once its session is gone.
    pub(crate) fn phone_view(&self, session: &str) -> Option<Value> {
        let g = self.lock();
        let s = g.session().filter(|s| s.id == session)?;
        let mode = g.share.as_ref()?.mode;
        let left = |d: Duration, from: Instant| d.saturating_sub(from.elapsed()).as_secs();
        Some(json!({
            "mode": mode,
            "ends_in": left(LIFETIME, s.since), "idle_in": left(IDLE, s.active),
            "quick_max": u64::from(g.settings.quick_download_max_mib) * MIB,
            "transfers": g.transfers.iter().rev().filter(|t| t.session == session && t.state != State::Preparing).map(|t| t.view(false)).collect::<Vec<_>>(),
        }))
    }

    /// Expiry of codes, sessions and download rights. Runs once a second while sharing.
    pub(crate) fn tick(&self) {
        let mut g = self.lock();
        let Some(s) = g.share.as_mut() else { return };
        let now = Instant::now();
        let mut dirty = false;
        if let Pairing::Token { until, .. } | Pairing::Pending { until, .. } = &s.pairing
            && *until <= now
        {
            s.pairing = Pairing::None;
            dirty = true;
        }
        if s.session
            .as_ref()
            .is_some_and(|x| x.active.elapsed() >= IDLE || x.since.elapsed() >= LIFETIME)
        {
            g.end_session(&self.data);
            g.notify("session_expired");
            dirty = true;
        }
        let ended: Vec<(String, State)> = g
            .transfers
            .iter()
            .filter(|t| t.dir == Dir::ToPhone && t.state == State::Active && !t.is_text)
            .filter_map(|t| {
                let sent = t.files.iter().all(|f| f.state.is_final());
                let idle = t.touched.elapsed();
                (idle > if sent { DOWNLOAD_GRACE } else { DOWNLOAD_IDLE }).then(|| {
                    (
                        t.id.clone(),
                        if sent { State::Done } else { State::Expired },
                    )
                })
            })
            .collect();
        for (id, state) in &ended {
            g.finish(id, *state, None, &self.data);
        }
        drop(g);
        if dirty || !ended.is_empty() {
            self.changed();
        }
    }

    #[doc(hidden)]
    /// Test hook: pretend this much time passed for the session and pairing clocks.
    pub fn age(&self, by: Duration) {
        let mut g = self.lock();
        let Some(s) = g.share.as_mut() else { return };
        let back = |i: &mut Instant| *i = i.checked_sub(by).unwrap_or(*i);
        match &mut s.pairing {
            Pairing::Token { until, .. } | Pairing::Pending { until, .. } => back(until),
            Pairing::None => {}
        }
        if let Some(x) = s.session.as_mut() {
            back(&mut x.active);
            back(&mut x.since);
        }
        drop(g);
        self.tick();
    }

    /// Resolves the certificate configured by the user for this address.
    pub fn load_tls(&self, ip: Ipv4Addr) -> Result<tls::Tls, tls::TlsError> {
        let s = self.settings();
        tls::load(
            s.cert_path.as_deref(),
            s.key_path.as_deref(),
            ip,
            settings::now() as i64,
        )
    }
}

impl Transfer {
    fn accept(&mut self) -> Res<()> {
        if self.state != State::Offered {
            return Err("not_available".into());
        }
        self.state = State::Active;
        self.touched = Instant::now();
        for f in &mut self.files {
            f.state = State::Active;
        }
        Ok(())
    }
    fn set_paused(&mut self, paused: bool) -> Res<()> {
        if self.state != State::Active || self.is_text {
            return Err("not_available".into());
        }
        self.paused = paused;
        Ok(())
    }
}

impl Inner {
    fn session(&self) -> Option<&Session> {
        self.share.as_ref()?.session.as_ref()
    }

    fn notify(&mut self, code: &str) {
        self.notices += 1;
        self.notice = Some((code.into(), self.notices));
    }

    /// Knowing an id is not enough: session, direction and transfer must all match.
    fn find(&mut self, session: &str, id: &str, dir: Dir) -> Res<&mut Transfer> {
        gone(
            self.transfers
                .iter_mut()
                .find(|t| t.id == id && t.session == session && t.dir == dir),
        )
    }

    fn check_waiting(&self, session: &str) -> Res<()> {
        // The session may have ended after the request was authenticated.
        if self.session().is_none_or(|s| s.id != session) {
            return Err("session_ended".into());
        }
        let n = self
            .transfers
            .iter()
            .filter(|t| {
                t.session == session && matches!(t.state, State::Offered | State::Preparing)
            })
            .count();
        if n < MAX_WAITING {
            Ok(())
        } else {
            Err("too_many_offers".into())
        }
    }

    fn push(&mut self, t: Transfer) {
        while self.transfers.len() >= MAX_KEPT {
            let Some(i) = self.transfers.iter().position(|t| t.state.is_final()) else {
                break;
            };
            self.transfers.remove(i);
        }
        self.transfers.push(t);
    }

    /// Bytes accepted for the PC but not yet written.
    fn reserved(&self) -> u64 {
        let open = self
            .transfers
            .iter()
            .filter(|t| t.dir == Dir::ToPc && t.state == State::Active);
        open.flat_map(|t| &t.files)
            .filter(|f| !f.state.is_final() && f.sink.is_none())
            .map(|f| f.size)
            .sum()
    }

    /// Ends a transfer once, drops its file handles (temporary files vanish) and records it.
    fn finish(&mut self, id: &str, state: State, error: Option<String>, data: &Path) {
        let Some(t) = self
            .transfers
            .iter_mut()
            .find(|t| t.id == id && !t.state.is_final())
        else {
            return;
        };
        let accepted = t.state == State::Active;
        t.state = state;
        t.error = error;
        t.cancel.cancel();
        tracing::debug!(dir = ?t.dir, ?state, files = t.files.len(), "transfer finished");
        t.dest = None;
        t.paused = false;
        for f in t.files.iter_mut().chain(t.zip.as_mut()) {
            f.close(state);
        }
        if state != State::Done {
            t.text = None;
        }
        // Only what was accepted is history; otherwise a phone could flood it with offers.
        if self.settings.history && !t.is_text && accepted {
            self.history.push(HistoryItem {
                at: settings::now(),
                dir: code(t.dir),
                names: t.files.iter().take(20).map(|f| f.name.clone()).collect(),
                bytes: t
                    .files
                    .iter()
                    .filter(|f| f.state == State::Done)
                    .map(|f| f.size)
                    .sum(),
                state: code(t.state),
            });
            settings::prune(&mut self.history, settings::now());
            if settings::save(&data.join("history.json"), &self.history).is_err() {
                tracing::warn!("the history could not be saved");
            }
        }
    }

    /// Ends the transfer when no file is left to move.
    fn settle(&mut self, id: &str, data: &Path) {
        let Some(t) = self
            .transfers
            .iter()
            .find(|t| t.id == id && t.state == State::Active)
        else {
            return;
        };
        if t.files
            .iter()
            .any(|f| !f.state.is_final() || (f.state == State::Failed && f.sink.is_some()))
        {
            return;
        }
        let has = |s: State| t.files.iter().any(|f| f.state == s);
        let state = if has(State::Done) {
            State::Done
        } else if has(State::Failed) {
            State::Failed
        } else {
            State::Cancelled
        };
        self.finish(id, state, None, data);
    }

    fn cancel_file(&mut self, id: &str, file: &str, data: &Path) -> Res<()> {
        let t = gone(
            self.transfers
                .iter_mut()
                .find(|t| t.id == id && t.state == State::Active),
        )?;
        gone(t.item(file))?.close(State::Cancelled);
        self.settle(id, data);
        Ok(())
    }

    fn end_session(&mut self, data: &Path) {
        let open: Vec<String> = self
            .transfers
            .iter()
            .filter(|t| !t.state.is_final())
            .map(|t| t.id.clone())
            .collect();
        for id in open {
            self.finish(&id, State::Cancelled, None, data);
        }
        for t in self.transfers.iter_mut().filter(|t| t.dir == Dir::ToPhone) {
            t.text = None; // was kept only so the phone could ask again
        }
        let Some(s) = self.share.as_mut() else { return };
        s.pairing = Pairing::None;
        if s.session.take().is_some() {
            tracing::info!("session ended");
        }
        s.sockets.cancel();
        s.sockets = s.stop.child_token();
    }
}

/// Rows of '0'/'1' modules.
fn qr(url: &str) -> Vec<String> {
    let Ok(c) = qrcode::QrCode::with_error_correction_level(url, qrcode::EcLevel::M) else {
        return vec![];
    };
    let dark = c
        .to_colors()
        .iter()
        .map(|m| if *m == qrcode::Color::Dark { '1' } else { '0' })
        .collect::<Vec<_>>();
    dark.chunks(c.width()).map(|r| r.iter().collect()).collect()
}
