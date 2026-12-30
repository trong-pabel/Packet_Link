//! Trusted HTTPS: TLS, the __Host- cookie and native downloads with ranges.

mod support;
use packetlink_core::app::Mode;
use rustls::pki_types::pem::PemObject;
use serde_json::json;
use std::io::Write;
use std::sync::{Arc, Mutex};
use support::*;

async fn https_pc() -> (Pc, Phone) {
    let mut pc = Pc::new();
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = rcgen::CertificateParams::new(vec![LO.to_string()])
        .unwrap()
        .self_signed(&key)
        .unwrap();
    let mut s = pc.app.settings();
    s.cert_path = Some(pc.file("c.pem", cert.pem().as_bytes()));
    s.key_path = Some(pc.file("k.pem", key.serialize_pem().as_bytes()));
    pc.app.update_settings(s).unwrap();
    pc.start(Mode::Https).await;
    // This client trusts exactly the test certificate and validates it normally.
    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(rustls::pki_types::CertificateDer::from_pem_slice(cert.pem().as_bytes()).unwrap())
        .unwrap();
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let c = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap();
    let mut phone = Phone::scan(&pc);
    phone.tls = Some(Arc::new(
        c.with_root_certificates(roots).with_no_client_auth(),
    ));
    phone.scheme = "https";
    let phone = pc.pair(phone).await;
    (pc, phone)
}

#[tokio::test]
async fn native_download_with_ranges() {
    let (pc, p) = https_pc().await;
    let set = p.cookie.clone().unwrap();
    assert!(set.starts_with("__Host-packetlink="));
    for a in ["; Path=/", "; Secure", "; HttpOnly", "; SameSite=Strict"] {
        assert!(set.contains(a));
    }
    assert!(!set.contains("Domain"));
    let cookie = set.split(';').next().unwrap().to_string();
    let data = noise(700_001, 5);
    pc.app.queue_paths(vec![pc.file("Báo cáo.html", &data)]);
    pc.app.send_queue(false).unwrap();
    let t = pc.view()["transfers"][0].clone();
    let (id, file) = (
        t["id"].as_str().unwrap(),
        t["files"][0]["id"].as_str().unwrap(),
    );
    let url = format!("/api/v1/transfers/{id}/files/{file}/download");
    let host = p.host();
    let get = async |m: &str, extra: &[(&str, &str)]| {
        let hs = [
            &[("host", host.as_str()), ("cookie", cookie.as_str())],
            extra,
        ]
        .concat();
        p.raw(m, &url, &hs, vec![]).await.unwrap()
    };
    for m in ["GET", "HEAD"] {
        assert_eq!(get(m, &[]).await.0, 409, "not before the phone accepted");
        assert_eq!(get(m, &[("range", "bytes=0-0")]).await.0, 409);
    }
    p.rpc(json!({ "op": "accept", "id": id })).await.unwrap();
    for c in [
        "",
        "__Host-packetlink=",
        "__Host-packetlink=00",
        "packetlink=x",
    ] {
        assert_eq!(
            p.raw("GET", &url, &[("host", &host), ("cookie", c)], vec![])
                .await
                .unwrap()
                .0,
            401
        );
    }
    let (s, h, b) = get("HEAD", &[]).await;
    assert_eq!(
        (s, h["content-length"].to_str().unwrap(), b.len()),
        (200, "700001", 0)
    );
    assert_eq!(h["content-type"], "application/octet-stream");
    assert_eq!(h["accept-ranges"], "bytes");
    assert_eq!(
        h["content-disposition"],
        "attachment; filename=\"B_o c_o.html\"; filename*=UTF-8''B%C3%A1o%20c%C3%A1o.html"
    );
    let etag = h["etag"].to_str().unwrap().to_string();

    let (s, h, b) = get("GET", &[("range", "bytes=300000-")]).await;
    assert_eq!(
        (s, h["content-range"].to_str().unwrap()),
        (206, "bytes 300000-700000/700001")
    );
    assert_eq!(b, data[300_000..]);
    assert_eq!(
        get("GET", &[("range", "bytes=5-9"), ("if-range", &etag)])
            .await
            .2,
        data[5..10]
    );
    assert_eq!(
        get("GET", &[("range", "bytes=5-9"), ("if-range", "\"old\"")])
            .await
            .2,
        data,
        "changed validator: whole file"
    );
    let (s, h, _) = get("GET", &[("range", "bytes=700001-")]).await;
    assert_eq!(
        (s, h["content-range"].to_str().unwrap()),
        (416, "bytes */700001")
    );
    let (s, _, b) = get("GET", &[]).await;
    assert_eq!((s, b.len()), (200, data.len()));
    assert_eq!(b, data);
    let f = pc.transfer(id)["files"][0].clone();
    assert_eq!(
        (f["state"].as_str(), f["verified"].as_bool()),
        (Some("done"), Some(false)),
        "sent, but nobody confirmed the hash"
    );
    assert_eq!(
        f["sha256"],
        hex::encode(<sha2::Sha256 as sha2::Digest>::digest(&data))
    );

    // The sealed path still works, and everything ends with the session.
    let (up, uf) = p.offer(&[("x", 3)]).await.unwrap();
    pc.app.accept_incoming(&up, None, false).unwrap();
    p.upload(&up, &uf[0], b"abc").await.unwrap();
    pc.app.disconnect(None);
    assert_eq!(get("GET", &[]).await.0, 401);
}

#[tokio::test]
async fn disconnect_cuts_a_running_download() {
    let (pc, p) = https_pc().await;
    let mut s = pc.app.settings();
    s.bandwidth_mb = 5;
    pc.app.update_settings(s).unwrap();
    pc.app
        .queue_paths(vec![pc.file("big", &noise(20 << 20, 5))]);
    pc.app.send_queue(false).unwrap();
    let t = pc.view()["transfers"][0].clone();
    let (id, file) = (
        t["id"].as_str().unwrap().to_string(),
        t["files"][0]["id"].as_str().unwrap().to_string(),
    );
    p.rpc(json!({ "op": "accept", "id": id })).await.unwrap();
    let cookie = p
        .cookie
        .clone()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let url = format!("/api/v1/transfers/{id}/files/{file}/download");
    let host = p.host();
    let started = std::time::Instant::now();
    let hs = [("host", host.as_str()), ("cookie", cookie.as_str())];
    let (r, ()) = tokio::join!(p.raw("GET", &url, &hs, vec![]), async {
        until("bytes flow", || {
            pc.transfer(&id)["files"][0]["done"].as_u64() > Some(1 << 20)
        })
        .await;
        pc.app.disconnect(None);
    });
    assert!(r.is_none(), "the body was cut off");
    assert!(started.elapsed().as_secs() < 3);
}

#[tokio::test]
async fn plain_http_on_the_https_port_gets_nothing() {
    let (pc, mut p) = https_pc().await;
    p.tls = None;
    assert!(
        p.raw("GET", "/", &[("host", &p.host())], vec![])
            .await
            .is_none()
    );
    drop(pc);
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);
impl Write for Log {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Runs at the most verbose level, stricter than what the app ever writes.
#[tokio::test]
async fn logs_hold_no_secret_name_or_path() {
    let log = Log::default();
    let l = log.clone();
    let _g = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(move || l.clone())
            .finish(),
    );
    let mut pc = Pc::new();
    pc.start(Mode::Quick).await;
    let secret = hex::encode(pc.secret());
    let p = pc.paired().await;
    let (id, f) = p.offer(&[("private-name.txt", 3)]).await.unwrap();
    pc.app.accept_incoming(&id, None, false).unwrap();
    p.upload(&id, &f[0], b"abc").await.unwrap();
    pc.server.stop(&pc.app).await;
    let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    assert!(
        text.contains("sharing started") && text.contains("paired"),
        "logging works: {text}"
    );
    let ours: String = text.lines().filter(|l| l.contains("packetlink")).collect();
    for s in [
        secret.as_str(),
        "private-name",
        "#pair",
        &id,
        &f[0],
        "127.0.0.1",
        "Users",
    ] {
        assert!(!ours.contains(s), "leaked {s}: {ours}");
    }
}

/// A running native download keeps the session alive; one that is not read is cut and frees its slot.
#[tokio::test]
async fn native_downloads_count_as_activity_and_stalled_ones_end() {
    let (pc, p) = https_pc().await;
    let data = noise(40 << 20, 9);
    pc.app.queue_paths(vec![pc.file("big", &data)]);
    pc.app.send_queue(false).unwrap();
    let t = pc.view()["transfers"][0].clone();
    let (id, file) = (
        t["id"].as_str().unwrap(),
        t["files"][0]["id"].as_str().unwrap(),
    );
    p.rpc(json!({ "op": "accept", "id": id })).await.unwrap();
    let cookie = p.cookie.clone().unwrap();
    let cookie = cookie.split(';').next().unwrap();
    let tcp = tokio::net::TcpStream::connect((LO, p.port)).await.unwrap();
    let mut s = tokio_rustls::TlsConnector::from(p.tls.clone().unwrap())
        .connect(LO.to_string().try_into().unwrap(), tcp)
        .await
        .unwrap();
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let head = format!(
        "GET /api/v1/transfers/{id}/files/{file}/download HTTP/1.1\r\nHost: {}\r\nCookie: {cookie}\r\n\r\n",
        p.host()
    );
    s.write_all(head.as_bytes()).await.unwrap();
    let mut buf = vec![0; 1 << 20];
    s.read_exact(&mut buf).await.unwrap();
    pc.app.age(std::time::Duration::from_secs(20 * 60));
    for _ in 0..10 {
        s.read_exact(&mut buf).await.unwrap();
    }
    pc.app.age(std::time::Duration::from_secs(20 * 60));
    assert!(
        !pc.view()["share"]["session"].is_null(),
        "40 idle minutes, but bytes were flowing"
    );

    // Nobody reads now. After the stall limit the rest is only what was already buffered.
    tokio::time::sleep(std::time::Duration::from_secs(33)).await;
    let mut got = 11 << 20;
    while let Ok(n @ 1..) = s.read(&mut buf).await {
        got += n;
    }
    assert!(got < data.len(), "the stalled connection was closed");
}
