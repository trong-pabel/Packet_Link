//! A loopback "network" and an independent phone client. Test code only: the app never uses this.
#![allow(dead_code)]

use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper_util::rt::TokioIo;
use packetlink_core::app::{App, Mode};
use packetlink_core::crypto::{self, Keys};
use packetlink_core::lan::*;
use packetlink_core::server::{Server, suggest_port};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

pub const LO: Ipv4Addr = Ipv4Addr::LOCALHOST;

pub struct FakeNet {
    pub valid: AtomicBool,
    pub admit: AtomicBool,
    pub signal: Signal,
}
impl FakeNet {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            valid: true.into(),
            admit: true.into(),
            signal: Signal::new(),
        })
    }
}
impl Net for FakeNet {
    fn adapters(&self) -> Vec<Adapter> {
        vec![]
    }
    fn route(&self, _: Ipv4Addr, _: Ipv4Addr) -> Option<Route> {
        None
    }
    fn signal(&self) -> &Signal {
        &self.signal
    }
    fn bindings(&self) -> (Vec<Binding>, Vec<(String, Deny)>) {
        let adapter = Adapter {
            luid: 1,
            guid: "test".into(),
            name: "Loopback test".into(),
            if_type: 6,
            hardware: true,
            up: true,
            profile: Profile::Private,
            network_id: "test".into(),
            addrs: vec![(LO, 8)],
            gateways: vec![],
        };
        let b = Binding {
            adapter,
            kind: Kind::Ethernet,
            ip: LO,
            prefix: 8,
        };
        (
            if self.valid.load(SeqCst) {
                vec![b]
            } else {
                vec![]
            },
            vec![],
        )
    }
    fn admit(&self, b: &Binding, local: Ipv4Addr, _: Ipv4Addr) -> Result<(), Deny> {
        if self.admit.load(SeqCst) && local == b.ip {
            Ok(())
        } else {
            Err(Deny::PeerOtherSubnet)
        }
    }
}

pub struct Pc {
    pub app: Arc<App>,
    pub server: Server,
    pub net: Arc<FakeNet>,
    pub dir: PathBuf,
    pub port: u16,
}
impl Pc {
    /// `base` keeps parallel tests on separate ports.
    pub fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("packetlink-it-{}", crypto::random_id()));
        std::fs::create_dir_all(dir.join("in")).unwrap();
        let net = FakeNet::new();
        let app = App::new(net.clone(), dir.join("data"));
        let mut s = app.settings();
        s.receive_dir = Some(dir.join("in"));
        s.chunk_mib = 1;
        app.update_settings(s).unwrap();
        Self {
            app,
            server: Server::default(),
            net,
            dir,
            port: 0,
        }
    }
    pub async fn start(&mut self, mode: Mode) {
        loop {
            let r = u16::from_le_bytes(crypto::random::<2>());
            self.port = suggest_port(LO, 20000 + r % 30000).unwrap();
            match self
                .server
                .start(&self.app, &format!("1-{LO}"), mode, self.port)
                .await
            {
                Err(e) if e == "port_busy" => {}
                r => return r.unwrap(),
            }
        }
    }
    pub fn secret(&self) -> [u8; 32] {
        let url = self.app.pairing_url().expect("a QR code is shown");
        hex::decode(url.split("/#pair=").nth(1).unwrap())
            .unwrap()
            .try_into()
            .unwrap()
    }
    pub fn view(&self) -> Value {
        self.app.desktop_view()
    }
    pub fn pairing(&self) -> Value {
        self.view()["share"]["pairing"].clone()
    }
    pub async fn paired(&self) -> Phone {
        self.pair(Phone::scan(self)).await
    }
    pub async fn pair(&self, mut p: Phone) -> Phone {
        let code = p.exchange().await.unwrap();
        assert_eq!(self.pairing()["code"], code);
        self.app.answer_pairing(&code, true).unwrap();
        p.claim().await.unwrap();
        p
    }
    pub fn file(&self, name: &str, data: &[u8]) -> PathBuf {
        let p = self.dir.join(name);
        std::fs::write(&p, data).unwrap();
        p
    }
    pub fn received(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.dir.join("in").join(name)).unwrap()
    }
    pub fn transfer(&self, id: &str) -> Value {
        self.view()["transfers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == id)
            .cloned()
            .unwrap_or_default()
    }
}
impl Drop for Pc {
    fn drop(&mut self) {
        self.app.stop(None);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub type Reply = (u16, hyper::HeaderMap, Bytes);

pub trait Io: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin> Io for T {}

pub struct Phone {
    pub tls: Option<Arc<rustls::ClientConfig>>,
    pub port: u16,
    pub scheme: &'static str,
    pub keys: Keys,
    pub ticket: String,
    pub cookie: Option<String>,
}
impl Phone {
    pub fn scan(pc: &Pc) -> Self {
        Self::with_secret(pc.port, &pc.secret())
    }
    pub fn with_secret(port: u16, secret: &[u8; 32]) -> Self {
        Self {
            tls: None,
            port,
            scheme: "http",
            keys: Keys::derive(secret, "pair"),
            ticket: String::new(),
            cookie: None,
        }
    }

    /// One raw request on its own connection.
    pub async fn raw(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Vec<u8>,
    ) -> Option<Reply> {
        let tcp = tokio::net::TcpStream::connect((LO, self.port)).await.ok()?;
        let io: Box<dyn Io> = match &self.tls {
            None => Box::new(tcp),
            Some(c) => Box::new(
                tokio_rustls::TlsConnector::from(c.clone())
                    .connect(LO.to_string().try_into().unwrap(), tcp)
                    .await
                    .ok()?,
            ),
        };
        let (mut tx, conn) = hyper::client::conn::http1::handshake(TokioIo::new(io))
            .await
            .ok()?;
        tokio::spawn(conn);
        let mut r = hyper::Request::builder().method(method).uri(path);
        for (k, v) in headers {
            r = r.header(*k, *v);
        }
        let res = tx
            .send_request(r.body(Full::new(Bytes::from(body))).unwrap())
            .await
            .ok()?;
        let (s, h) = (res.status().as_u16(), res.headers().clone());
        Some((s, h, res.into_body().collect().await.ok()?.to_bytes()))
    }
    pub fn host(&self) -> String {
        format!("{LO}:{}", self.port)
    }
    pub fn origin(&self) -> String {
        format!("{}://{}", self.scheme, self.host())
    }
    pub async fn post(&self, path: &str, body: Vec<u8>) -> Option<Reply> {
        self.raw(
            "POST",
            path,
            &[("host", &self.host()), ("origin", &self.origin())],
            body,
        )
        .await
    }
    /// Seals, sends, checks that the answer belongs to this request.
    pub async fn call(&self, path: &str, msg: &[u8]) -> Result<Vec<u8>, String> {
        let sealed = crypto::seal(&self.keys.to_pc, path.as_bytes(), msg);
        let nonce = sealed[..24].to_vec();
        let (s, _, b) = self.post(path, sealed).await.ok_or("closed")?;
        if s != 200 {
            let e: Value = serde_json::from_slice(&b).unwrap_or_default();
            return Err(e["error"]
                .as_str()
                .map_or(format!("http {s}"), String::from));
        }
        Ok(
            crypto::open(&self.keys.to_phone, &crypto::reply_aad(path, &nonce), &b)
                .expect("reply is authentic")
                .1,
        )
    }
    async fn json(&self, path: &str, v: Value) -> Result<Value, String> {
        Ok(serde_json::from_slice(&self.call(path, v.to_string().as_bytes()).await?).unwrap())
    }

    /// Returns the comparison code.
    pub async fn exchange(&mut self) -> Result<String, String> {
        let v = self.json("/api/v1/pair/exchange", json!({})).await?;
        self.ticket = v["id"].as_str().unwrap().into();
        Ok(v["code"].as_str().unwrap().into())
    }
    pub async fn status(&self) -> Result<Value, String> {
        self.json("/api/v1/pair/status", json!({ "id": self.ticket }))
            .await
    }
    pub async fn claim(&mut self) -> Result<(), String> {
        let path = "/api/v1/pair/claim";
        let sealed = crypto::seal(
            &self.keys.to_pc,
            path.as_bytes(),
            json!({ "id": self.ticket }).to_string().as_bytes(),
        );
        let nonce = sealed[..24].to_vec();
        let (s, h, b) = self.post(path, sealed).await.ok_or("closed")?;
        if s != 200 {
            return Err(format!("http {s}"));
        }
        self.cookie = h.get("set-cookie").map(|v| v.to_str().unwrap().to_string());
        let b = crypto::open(&self.keys.to_phone, &crypto::reply_aad(path, &nonce), &b)
            .unwrap()
            .1;
        let v: Value = serde_json::from_slice(&b).unwrap();
        let s: [u8; 32] = hex::decode(v["secret"].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap();
        self.keys = Keys::derive(&s, "session");
        Ok(())
    }
    pub async fn rpc(&self, v: Value) -> Result<Value, String> {
        let r = self.json("/api/v1/rpc", v).await?;
        r["error"]
            .as_str()
            .map_or(Ok(r["ok"].clone()), |e| Err(e.into()))
    }

    /// Offers and returns (transfer id, file ids).
    pub async fn offer(&self, files: &[(&str, u64)]) -> Result<(String, Vec<String>), String> {
        let f: Vec<_> = files
            .iter()
            .map(|(n, s)| json!({ "name": n, "size": s }))
            .collect();
        let r = self.rpc(json!({ "op": "offer", "files": f })).await?;
        Ok((
            r["id"].as_str().unwrap().into(),
            serde_json::from_value(r["files"].clone()).unwrap(),
        ))
    }
    pub async fn chunk(
        &self,
        id: &str,
        file: &str,
        n: u64,
        data: &[u8],
    ) -> Result<Vec<u8>, String> {
        self.call(
            &format!("/api/v1/transfers/{id}/files/{file}/chunks/{n}"),
            data,
        )
        .await
    }
    pub async fn upload(&self, id: &str, file: &str, data: &[u8]) -> Result<Value, String> {
        for (n, c) in data.chunks(1 << 20).enumerate() {
            self.chunk(id, file, n as u64, c).await?;
        }
        self.rpc(json!({ "op": "complete", "id": id, "file": file, "sha256": hex::encode(Sha256::digest(data)) })).await
    }
    pub async fn read(&self, id: &str, file: &str, n: u64) -> Result<Vec<u8>, String> {
        self.call(
            &format!("/api/v1/transfers/{id}/files/{file}/read/{n}"),
            b"",
        )
        .await
    }
    pub async fn fetch(&self, id: &str, file: &str, size: u64) -> Result<Vec<u8>, String> {
        let mut out = vec![];
        for n in 0..size.div_ceil(1 << 20) {
            out.extend(self.read(id, file, n).await?);
        }
        self.rpc(json!({ "op": "received", "id": id, "file": file, "sha256": hex::encode(Sha256::digest(&out)) })).await?;
        Ok(out)
    }
}

pub fn noise(n: usize, seed: u64) -> Vec<u8> {
    let mut x = seed | 1;
    let mut v: Vec<u8> = Vec::with_capacity(n + 8);
    while v.len() < n {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        v.extend(x.to_le_bytes());
    }
    v.truncate(n);
    v
}

pub async fn until(what: &str, mut f: impl FnMut() -> bool) {
    for _ in 0..200 {
        if f() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("timed out: {what}");
}
