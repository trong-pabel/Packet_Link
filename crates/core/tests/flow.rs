//! Real sockets on loopback, real files, an independent client.

mod support;
use futures_util::{SinkExt, StreamExt};
use packetlink_core::app::Mode;
use packetlink_core::crypto;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;
use support::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};

fn sent(pc: &Pc) -> (String, Vec<(String, u64, String)>) {
    let t = pc.view()["transfers"][0].clone();
    let files = t["files"].as_array().unwrap().iter().map(|f| {
        (
            f["id"].as_str().unwrap().to_string(),
            f["size"].as_u64().unwrap(),
            f["name"].as_str().unwrap().to_string(),
        )
    });
    (t["id"].as_str().unwrap().into(), files.collect())
}

/// Section 18 of the specification: one QR, many transfers both ways, then revocation.
#[tokio::test]
async fn acceptance_one_qr_bidirectional() {
    let mut pc = Pc::new();
    pc.start(Mode::Quick).await; // 01-02
    let phone = pc.paired().await; // 03-04
    assert_eq!(
        pc.pairing()["step"],
        "none",
        "the QR code is hidden once connected"
    );

    let to_phone = async |name: &str, data: &[u8]| {
        pc.app.queue_paths(vec![pc.file(name, data)]);
        pc.app.send_queue(false).unwrap();
        let (id, files) = sent(&pc);
        phone
            .rpc(json!({ "op": "accept", "id": id }))
            .await
            .unwrap();
        assert_eq!(
            phone.fetch(&id, &files[0].0, files[0].1).await.unwrap(),
            data
        );
        assert_eq!(pc.transfer(&id)["state"], "done");
        assert_eq!(pc.transfer(&id)["files"][0]["verified"], true);
    };
    let to_pc = async |name: &str, data: &[u8]| {
        let (id, f) = phone.offer(&[(name, data.len() as u64)]).await.unwrap();
        pc.app.accept_incoming(&id, None, false).unwrap();
        phone.upload(&id, &f[0], data).await.unwrap();
        assert_eq!(pc.received(name), data);
        assert_eq!(pc.transfer(&id)["state"], "done");
    };
    to_phone("ảnh.jpg", &noise(300_000, 1)).await; // 05-06
    to_pc("写真.heic", &noise(400_000, 2)).await; // 07-08
    to_phone("tài liệu.pdf", &noise(1 << 20, 3)).await; // 09-10
    to_pc("video.mov", &noise((5 << 20) + 17, 4)).await; // 11-12

    let text = "Xin chào\nこんにちは 🎉 <script>alert(1)</script>";
    pc.app.send_text(text.into()).unwrap(); // 13
    let id = sent(&pc).0;
    assert!(
        phone
            .rpc(json!({ "op": "get_text", "id": id }))
            .await
            .is_err(),
        "text is withheld until accepted"
    );
    phone
        .rpc(json!({ "op": "accept", "id": id }))
        .await
        .unwrap();
    assert_eq!(
        phone
            .rpc(json!({ "op": "get_text", "id": id }))
            .await
            .unwrap()["text"],
        text
    );
    let id = phone
        .rpc(json!({ "op": "offer_text", "size": text.len() }))
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string(); // 14
    assert!(
        phone
            .rpc(json!({ "op": "put_text", "id": id, "text": text }))
            .await
            .is_err()
    );
    pc.app.accept_incoming(&id, None, false).unwrap();
    phone
        .rpc(json!({ "op": "put_text", "id": id, "text": text }))
        .await
        .unwrap();
    assert_eq!(pc.transfer(&id)["text"], text);

    // 15: several files, individually and as ZIP
    let paths: Vec<_> = (0..4)
        .map(|i| pc.file(&format!("m{i}.bin"), &noise(50_000 + i, i as u64)))
        .collect();
    pc.app.queue_paths(paths.clone());
    pc.app.send_queue(false).unwrap();
    let (id, files) = sent(&pc);
    phone
        .rpc(json!({ "op": "accept", "id": id }))
        .await
        .unwrap();
    assert_eq!(
        phone.fetch(&id, &files[0].0, files[0].1).await.unwrap(),
        noise(50_000, 0)
    );
    // file 0 is done and closed, the ZIP carries the remaining ones
    phone.rpc(json!({ "op": "zip", "id": id })).await.unwrap();
    until("zip ready", || pc.transfer(&id)["zip"]["state"] == "active").await;
    let z = pc.transfer(&id)["zip"].clone();
    let zip = phone
        .fetch(&id, z["id"].as_str().unwrap(), z["size"].as_u64().unwrap())
        .await
        .unwrap();
    assert_eq!(
        zip::ZipArchive::new(std::io::Cursor::new(zip))
            .unwrap()
            .len(),
        3
    );
    assert_eq!(pc.transfer(&id)["state"], "done");

    pc.app.queue_paths(paths[..1].to_vec()); // 16
    pc.app.send_queue(false).unwrap();
    let (id, files) = sent(&pc);
    phone
        .rpc(json!({ "op": "reject", "id": id }))
        .await
        .unwrap();
    assert!(phone.read(&id, &files[0].0, 0).await.is_err());
    to_pc("after reject.txt", b"ok").await; // 17
    let (down, up) = (noise(3 << 20, 8), noise(3 << 20, 9));
    tokio::join!(to_phone("sim-down.bin", &down), to_pc("sim-up.bin", &up)); // 18

    let data = noise(3 << 20, 10); // 19
    let (id, f) = phone
        .offer(&[("cancel.bin", data.len() as u64)])
        .await
        .unwrap();
    pc.app.accept_incoming(&id, None, false).unwrap();
    phone.chunk(&id, &f[0], 0, &data[..1 << 20]).await.unwrap();
    pc.app.cancel(&id, None).unwrap();
    assert!(
        phone
            .chunk(&id, &f[0], 1, &data[1 << 20..2 << 20])
            .await
            .is_err()
    );
    assert!(!pc.dir.join("in/cancel.bin").exists());
    to_pc("again.bin", &data).await; // 20

    pc.app.disconnect(None); // 21
    assert!(
        phone
            .rpc(json!({ "op": "offer_text", "size": 1 }))
            .await
            .is_err()
    ); // 22
    assert!(phone.read(&id, &f[0], 0).await.is_err());
    pc.server.stop(&pc.app).await; // 23
    std::net::TcpListener::bind((LO, pc.port)).expect("the port is free"); // 24
    let left: Vec<_> = std::fs::read_dir(pc.dir.join("in"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert!(!left.iter().any(|n| n.contains("packetlink")), "{left:?}");
}

#[tokio::test]
async fn pairing_is_single_use_and_needs_the_pc() {
    let mut pc = Pc::new();
    pc.start(Mode::Quick).await;
    let secret = pc.secret();
    let mut a = Phone::scan(&pc);
    let mut b = Phone::scan(&pc);
    let (ra, rb) = tokio::join!(a.exchange(), b.exchange());
    assert!(
        ra.is_ok() != rb.is_ok(),
        "exactly one of two simultaneous scans wins"
    );
    let (mut win, mut lose) = if ra.is_ok() { (a, b) } else { (b, a) };
    assert!(win.claim().await.is_err(), "no self-approval");
    assert_eq!(win.status().await.unwrap()["approved"], false);
    lose.ticket = "guess".into();
    assert!(lose.status().await.is_err() && lose.claim().await.is_err());
    assert!(
        win.rpc(json!({ "op": "zip", "id": "x" })).await.is_err(),
        "the pairing key opens nothing else"
    );
    assert!(pc.app.answer_pairing("wrong code", true).is_err());
    let code = pc.pairing()["code"].as_str().unwrap().to_string();
    pc.app.answer_pairing(&code, false).unwrap();
    assert!(win.status().await.is_err());
    assert!(
        Phone::with_secret(pc.port, &secret)
            .exchange()
            .await
            .is_err(),
        "a used code stays dead"
    );

    // A new code invalidates the one before, including a waiting request.
    pc.app.new_qr().unwrap();
    let mut old = Phone::scan(&pc);
    pc.app.new_qr().unwrap();
    assert!(old.exchange().await.is_err());
    let mut p = Phone::scan(&pc);
    p.exchange().await.unwrap();
    pc.app.new_qr().unwrap();
    assert!(p.status().await.is_err());

    // Expiry of the code and of the waiting request.
    let mut p = Phone::scan(&pc);
    pc.app.age(Duration::from_secs(61));
    assert_eq!(pc.pairing()["step"], "none");
    assert!(p.exchange().await.is_err());
    pc.app.new_qr().unwrap();
    let mut p = Phone::scan(&pc);
    let code = p.exchange().await.unwrap();
    pc.app.answer_pairing(&code, true).unwrap();
    pc.app.age(Duration::from_secs(61));
    assert!(p.claim().await.is_err());

    // Claiming works once, and a second phone cannot pair while one is connected.
    pc.app.new_qr().unwrap();
    let mut p = pc.paired().await;
    assert!(p.claim().await.is_err());
    assert_eq!(pc.app.new_qr().unwrap_err(), "already_connected");
}

#[tokio::test]
async fn guessing_is_rate_limited() {
    let mut pc = Pc::new();
    pc.start(Mode::Quick).await;
    let bad = Phone::with_secret(pc.port, &[9; 32]);
    for _ in 0..10 {
        assert_eq!(
            bad.post("/api/v1/pair/exchange", vec![0; 60])
                .await
                .unwrap()
                .0,
            403
        );
    }
    assert!(
        bad.post("/api/v1/pair/exchange", vec![0; 60])
            .await
            .is_none(),
        "further connections are dropped"
    );
}

#[tokio::test]
async fn host_origin_and_proxy_headers() {
    let mut pc = Pc::new();
    pc.start(Mode::Quick).await;
    let p = Phone::scan(&pc);
    let (h, o) = (p.host(), p.origin());
    let get = async |hs: &[(&str, &str)]| p.raw("GET", "/", hs, vec![]).await.unwrap();
    let (s, headers, _) = get(&[("host", &h)]).await;
    assert_eq!(s, 200);
    let csp = headers["content-security-policy"].to_str().unwrap();
    assert!(
        csp.contains("default-src 'none'")
            && csp.contains("frame-ancestors 'none'")
            && !csp.contains("unsafe")
    );
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(headers["referrer-policy"], "no-referrer");
    assert_eq!(headers["cache-control"], "no-store");
    assert!(!headers.contains_key("access-control-allow-origin"));

    for host in [
        "evil.example",
        "127.0.0.1",
        "localhost",
        &format!("127.0.0.1:{}", pc.port + 1),
        &format!("{h}."),
    ] {
        assert_eq!(get(&[("host", host)]).await.0, 421, "{host}");
    }
    assert_eq!(get(&[]).await.0, 421);
    assert_eq!(get(&[("host", &h), ("host", "evil.example")]).await.0, 421);
    // Forwarding headers change nothing in either direction.
    let forged = [
        ("host", h.as_str()),
        ("x-forwarded-for", "8.8.8.8"),
        ("forwarded", "for=8.8.8.8;host=evil"),
        ("x-forwarded-host", "evil"),
    ];
    assert_eq!(get(&forged).await.0, 200);
    pc.net.admit.store(false, SeqCst);
    assert!(
        p.raw(
            "GET",
            "/",
            &[("host", &h), ("x-forwarded-for", "192.168.1.2")],
            vec![]
        )
        .await
        .is_none()
    );
    pc.net.admit.store(true, SeqCst);

    for path in [
        "/api/v1/rpc",
        "/api/v1/pair/exchange",
        "/api/v1/transfers/a/files/b/chunks/0",
        "/api/v1/transfers/a/files/b/read/0",
    ] {
        for origin in [
            "http://evil.example",
            "null",
            &format!("https://{h}"),
            &format!("{o}/"),
        ] {
            assert_eq!(
                p.raw("POST", path, &[("host", &h), ("origin", origin)], vec![])
                    .await
                    .unwrap()
                    .0,
                403,
                "{path} {origin}"
            );
        }
        assert_eq!(
            p.raw("POST", path, &[("host", &h)], vec![])
                .await
                .unwrap()
                .0,
            403
        );
        assert_eq!(
            p.raw("GET", path, &[("host", &h)], vec![]).await.unwrap().0,
            405
        );
        assert_eq!(
            p.raw(
                "OPTIONS",
                path,
                &[("host", &h), ("origin", "http://evil.example")],
                vec![]
            )
            .await
            .unwrap()
            .0,
            403
        );
    }
    for path in [
        "/../Cargo.toml",
        "/%2e%2e/settings.json",
        "/C:/Windows/win.ini",
        "/api/v1/settings",
        "/api/v1/accept",
        "/mobile.html",
    ] {
        assert_eq!(
            p.raw("GET", path, &[("host", &h)], vec![]).await.unwrap().0,
            404,
            "{path}"
        );
    }
}

#[tokio::test]
async fn requests_cannot_be_replayed_forged_or_reflected() {
    let mut pc = Pc::new();
    pc.start(Mode::Quick).await;
    let p = pc.paired().await;
    let path = "/api/v1/rpc";
    let msg = crypto::seal(
        &p.keys.to_pc,
        path.as_bytes(),
        br#"{"op":"offer_text","size":3}"#,
    );
    assert_eq!(p.post(path, msg.clone()).await.unwrap().0, 200);
    assert_eq!(
        p.post(path, msg.clone()).await.unwrap().0,
        401,
        "a captured request is useless"
    );
    assert_eq!(pc.view()["transfers"].as_array().unwrap().len(), 1);
    // Sealed for another endpoint, sealed with the other direction's key, unsealed, truncated.
    let other = crypto::seal(&p.keys.to_pc, b"/api/v1/ws", br#"{"op":"disconnect"}"#);
    let reflected = crypto::seal(&p.keys.to_phone, path.as_bytes(), br#"{"op":"disconnect"}"#);
    for bad in [
        other,
        reflected,
        br#"{"op":"disconnect"}"#.to_vec(),
        msg[..30].to_vec(),
        vec![],
    ] {
        assert_eq!(p.post(path, bad).await.unwrap().0, 401);
    }
    assert!(pc.view()["share"]["session"].is_object());
    for junk in [
        json!({ "op": "accept_incoming", "id": "x" }),
        json!({ "op": "zip", "id": "x", "path": "C:\\" }),
        json!([]),
        json!({ "op": "offer", "files": [{ "name": "a", "size": -1 }] }),
    ] {
        assert_eq!(p.rpc(junk).await.unwrap_err(), "bad_request");
    }
}

#[tokio::test]
async fn every_file_needs_its_own_permission() {
    let mut pc = Pc::new();
    pc.start(Mode::Quick).await;
    let p = pc.paired().await;
    // Phone cannot approve its own offer, nor write before the PC agreed.
    let (up, uf) = p.offer(&[("a.bin", 4), ("b.bin", 4)]).await.unwrap();
    assert!(p.rpc(json!({ "op": "accept", "id": up })).await.is_err());
    assert_eq!(
        p.chunk(&up, &uf[0], 0, b"abcd").await.unwrap_err(),
        "not_available"
    );
    assert!(
        p.rpc(json!({ "op": "complete", "id": up, "file": uf[0], "sha256": "" }))
            .await
            .is_err()
    );
    assert_eq!(std::fs::read_dir(pc.dir.join("in")).unwrap().count(), 0);

    // PC -> phone: nothing before acceptance, wrong direction, wrong pairing of ids.
    pc.file("secret.txt", b"not selected");
    pc.app.queue_paths(vec![pc.file("x.bin", b"wxyz")]);
    pc.app.send_queue(false).unwrap();
    let (down, df) = sent(&pc);
    let f = &df[0].0;
    assert!(p.read(&down, f, 0).await.is_err());
    assert!(
        pc.app.accept_incoming(&down, None, true).is_err(),
        "the PC cannot accept for the phone"
    );
    p.rpc(json!({ "op": "accept", "id": down })).await.unwrap();
    assert!(
        p.rpc(json!({ "op": "accept", "id": down })).await.is_err(),
        "a decision is final"
    );
    assert!(p.rpc(json!({ "op": "reject", "id": down })).await.is_err());
    assert_eq!(p.read(&down, f, 0).await.unwrap(), b"wxyz");
    assert!(p.read(&down, f, 1).await.is_err());
    assert!(p.read(&down, f, u64::MAX).await.is_err());
    assert!(p.read(&up, f, 0).await.is_err() && p.read(&down, &uf[0], 0).await.is_err());
    assert!(p.chunk(&down, f, 0, b"evil").await.is_err());
    for id in ["secret.txt", "..%2Fsecret.txt", "C:%5Cx"] {
        assert!(p.read(&down, id, 0).await.is_err());
    }
    // The native download route does not exist for Quick Connect, not even with HEAD or Range.
    let url = format!("/api/v1/transfers/{down}/files/{f}/download");
    for m in ["GET", "HEAD"] {
        assert_eq!(
            p.raw(
                m,
                &url,
                &[("host", &p.host()), ("range", "bytes=0-1")],
                vec![]
            )
            .await
            .unwrap()
            .0,
            401
        );
    }
    // The phone's view holds no path.
    assert!(
        !pc.view()
            .to_string()
            .contains(pc.dir.file_name().unwrap().to_str().unwrap())
    );
}

#[tokio::test]
async fn sessions_do_not_leak_into_each_other() {
    let mut pc = Pc::new();
    pc.start(Mode::Quick).await;
    let a = pc.paired().await;
    pc.app.queue_paths(vec![pc.file("x.bin", b"wxyz")]);
    pc.app.send_queue(false).unwrap();
    let (id, f) = sent(&pc);
    a.rpc(json!({ "op": "accept", "id": id })).await.unwrap();
    a.rpc(json!({ "op": "disconnect" })).await.ok();
    until("disconnected", || pc.view()["share"]["session"].is_null()).await;
    assert_eq!(
        pc.pairing()["step"],
        "none",
        "pairing again needs a new code from the PC"
    );
    pc.app.new_qr().unwrap();
    let b = pc.paired().await;
    assert!(
        a.rpc(json!({ "op": "offer_text", "size": 1 }))
            .await
            .is_err()
    );
    assert!(
        b.read(&id, &f[0].0, 0).await.is_err(),
        "an old id means nothing to the next phone"
    );
    assert_eq!(pc.view()["transfers"], json!([]));
    pc.app.age(Duration::from_secs(29 * 60));
    b.rpc(json!({ "op": "offer_text", "size": 1 }))
        .await
        .unwrap();
    pc.app.age(Duration::from_secs(31 * 60));
    assert!(
        b.rpc(json!({ "op": "offer_text", "size": 1 }))
            .await
            .is_err(),
        "idle sessions end"
    );
    pc.app.new_qr().unwrap();
    let c = pc.paired().await;
    for _ in 0..17 {
        pc.app.age(Duration::from_secs(29 * 60));
        let _ = c.rpc(json!({ "op": "offer_text", "size": 1 })).await;
    }
    assert!(
        c.rpc(json!({ "op": "offer_text", "size": 1 }))
            .await
            .is_err(),
        "activity cannot exceed the absolute limit"
    );
}

#[tokio::test]
async fn uploads_are_exact_verified_and_resumable() {
    let mut pc = Pc::new();
    pc.start(Mode::Quick).await;
    let p = pc.paired().await;
    let data = noise((2 << 20) + 5, 1);
    let (id, f) = p
        .offer(&[("a.bin", data.len() as u64), ("empty", 0), ("bad.bin", 3)])
        .await
        .unwrap();
    pc.app.accept_incoming(&id, None, false).unwrap();
    let f0 = &f[0];
    let chunk = |n: usize| &data[n << 20..((n + 1) << 20).min(data.len())];
    p.chunk(&id, f0, 0, chunk(0)).await.unwrap();
    p.chunk(&id, f0, 0, chunk(0)).await.unwrap(); // lost answer, same chunk again
    assert_eq!(
        p.chunk(&id, f0, 2, chunk(2)).await.unwrap_err(),
        "out_of_order"
    );
    assert_eq!(
        p.chunk(&id, f0, 0, chunk(1)).await.unwrap_err(),
        "out_of_order"
    );
    assert_eq!(
        p.chunk(&id, f0, 1, &chunk(1)[..100]).await.unwrap_err(),
        "bad_chunk"
    );
    // The server answers and hangs up without reading the rest, so the client may only see the hang-up.
    let e = p
        .chunk(&id, f0, 1, &noise((1 << 20) + 1, 3))
        .await
        .unwrap_err();
    assert!(e == "too_large" || e == "closed", "{e}");
    let hash = |d: &[u8]| hex::encode(<sha2::Sha256 as sha2::Digest>::digest(d));
    let done =
        |f: &str, h: String| p.rpc(json!({ "op": "complete", "id": id, "file": f, "sha256": h }));
    assert_eq!(done(f0, hash(&data)).await.unwrap_err(), "incomplete");
    // After a reload the page learns how much is there and what it must hash to.
    let o = p
        .rpc(json!({ "op": "offset", "id": id, "file": f0 }))
        .await
        .unwrap();
    assert_eq!(
        (o["next"].as_u64(), o["sha256"].as_str()),
        (Some(1), Some(hash(chunk(0)).as_str()))
    );
    p.rpc(json!({ "op": "pause", "id": id, "paused": true }))
        .await
        .unwrap();
    assert_eq!(p.chunk(&id, f0, 1, chunk(1)).await.unwrap_err(), "paused");
    pc.app.pause(&id, false).unwrap();
    p.chunk(&id, f0, 1, chunk(1)).await.unwrap();
    p.chunk(&id, f0, 2, chunk(2)).await.unwrap();
    assert!(
        !pc.dir.join("in/a.bin").exists(),
        "nothing is visible before verification"
    );
    done(f0, hash(&data)).await.unwrap();
    done(f0, hash(&data)).await.unwrap(); // repeated completion is harmless
    assert_eq!(pc.received("a.bin"), data);
    done(&f[1], hash(b"")).await.unwrap();
    assert_eq!(pc.received("empty"), b"");

    // A wrong hash never publishes, allows a bounded number of restarts, then fails for good.
    for attempt in 1..=3 {
        p.chunk(&id, &f[2], 0, b"abc").await.unwrap();
        assert_eq!(
            done(&f[2], hash(b"xyz")).await.unwrap_err(),
            "hash_mismatch"
        );
        let r = p
            .rpc(json!({ "op": "restart", "id": id, "file": f[2] }))
            .await;
        assert_eq!(r.is_ok(), attempt < 3);
    }
    assert!(!pc.dir.join("in/bad.bin").exists());
    assert_eq!(pc.transfer(&id)["state"], "done");
    assert_eq!(std::fs::read_dir(pc.dir.join("in")).unwrap().count(), 2);
}

#[tokio::test]
async fn limits_and_dangerous_files() {
    let mut pc = Pc::new();
    pc.start(Mode::Quick).await;
    let p = pc.paired().await;
    const GIB: u64 = 1 << 30;
    assert_eq!(
        p.offer(&[("a", 20 * GIB + 1)]).await.unwrap_err(),
        "too_large"
    );
    assert_eq!(
        p.offer(&[("a", 20 * GIB), ("b", 20 * GIB), ("c", 11 * GIB)])
            .await
            .unwrap_err(),
        "too_large"
    );
    assert_eq!(
        p.offer(&[("a", u64::MAX), ("b", u64::MAX)])
            .await
            .unwrap_err(),
        "too_large"
    );
    assert_eq!(
        p.offer(&vec![("a", 1); 501]).await.unwrap_err(),
        "too_many_files"
    );
    assert_eq!(p.offer(&[]).await.unwrap_err(), "too_many_files");
    assert!(p.offer(&[(&"x".repeat(5000), 1)]).await.is_err());
    assert!(
        p.rpc(json!({ "op": "offer_text", "size": 65537 }))
            .await
            .is_err()
    );
    let e = p
        .call("/api/v1/rpc", &vec![b' '; (1 << 20) + 1])
        .await
        .unwrap_err();
    assert!(e == "too_large" || e == "closed", "{e}");
    assert!(pc.app.send_text("x".repeat(65537)).is_err());

    let (id, f) = p
        .offer(&[("hóa đơn.pdf.exe", 2), ("../../../Startup/x.lnk", 2)])
        .await
        .unwrap();
    assert_eq!(
        pc.app.accept_incoming(&id, None, false).unwrap_err(),
        "needs_confirmation"
    );
    pc.app.accept_incoming(&id, None, true).unwrap();
    p.upload(&id, &f[0], b"MZ").await.unwrap();
    let r = p.upload(&id, &f[1], b"MZ").await.unwrap();
    assert_eq!(r["name"], ".._.._.._Startup_x.lnk");
    assert_eq!(pc.received(".._.._.._Startup_x.lnk"), b"MZ");

    let free = std::iter::repeat_n((), 5);
    for () in free {
        p.offer(&[("w", 1)]).await.unwrap();
    }
    assert_eq!(p.offer(&[("w", 1)]).await.unwrap_err(), "too_many_offers");
    // A destination that cannot exist, or is remote, is refused without creating anything.
    let id = pc.view()["transfers"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        pc.app
            .accept_incoming(&id, Some(r"\\server\share".into()), false)
            .is_err()
    );
    assert!(
        pc.app
            .accept_incoming(&id, Some(pc.file("plain", b"")), false)
            .is_err()
    );
}

#[tokio::test]
async fn changed_sources_are_never_sent() {
    let mut pc = Pc::new();
    pc.start(Mode::Quick).await;
    let _p = pc.paired().await;
    let f = pc.file("s.txt", b"first");
    pc.app.queue_paths(vec![f.clone()]);
    std::fs::write(&f, b"other content").unwrap();
    assert_eq!(pc.app.send_queue(false).unwrap_err(), "source_changed");
    assert_eq!(
        pc.view()["queue"].as_array().unwrap().len(),
        1,
        "the queue is kept for the user to fix"
    );
    pc.app.queue_remove(None);
    pc.app.queue_paths(vec![f.clone()]);
    pc.app.send_queue(false).unwrap();
    assert!(std::fs::write(&f, b"x").is_err(), "locked while offered");
    pc.app.cancel(&sent(&pc).0, None).unwrap();
    std::fs::write(&f, b"x").unwrap();
}

#[tokio::test]
async fn quick_download_limit_is_enforced_by_the_pc() {
    let mut pc = Pc::new();
    let mut s = pc.app.settings();
    s.quick_download_max_mib = 16;
    pc.app.update_settings(s).unwrap();
    pc.start(Mode::Quick).await;
    let p = pc.paired().await;
    let big = pc.dir.join("big");
    std::fs::File::create(&big)
        .unwrap()
        .set_len((16 << 20) + 1)
        .unwrap();
    pc.app.queue_paths(vec![big]);
    pc.app.send_queue(false).unwrap();
    let (id, f) = sent(&pc);
    p.rpc(json!({ "op": "accept", "id": id })).await.unwrap();
    assert_eq!(
        p.read(&id, &f[0].0, 0).await.unwrap_err(),
        "too_big_for_quick"
    );
}

async fn socket(
    p: &Phone,
    origin: &str,
) -> Option<tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>> {
    let mut r = format!("ws://{}/api/v1/ws", p.host())
        .into_client_request()
        .unwrap();
    r.headers_mut().insert("origin", origin.parse().unwrap());
    let tcp = tokio::net::TcpStream::connect((LO, p.port)).await.unwrap();
    tokio_tungstenite::client_async(r, tcp)
        .await
        .ok()
        .map(|x| x.0)
}

#[tokio::test]
async fn websocket_needs_origin_and_key_and_dies_with_the_session() {
    let mut pc = Pc::new();
    pc.start(Mode::Quick).await;
    let p = pc.paired().await;
    assert!(socket(&p, "http://evil.example").await.is_none());
    for bad in [
        vec![0; 60],
        crypto::seal(&p.keys.to_phone, b"/api/v1/ws", b""),
    ] {
        let mut s = socket(&p, &p.origin()).await.unwrap();
        s.send(Message::Binary(bad.into())).await.unwrap();
        assert!(
            !matches!(s.next().await, Some(Ok(Message::Binary(_)))),
            "nothing is sent to a stranger"
        );
    }
    let mut s = socket(&p, &p.origin()).await.unwrap();
    let hello = crypto::seal(&p.keys.to_pc, b"/api/v1/ws", b"");
    s.send(Message::Binary(hello.clone().into())).await.unwrap();
    let mut seq = 0u64;
    let mut next = async |s: &mut tokio_tungstenite::WebSocketStream<_>| loop {
        let m = tokio::time::timeout(Duration::from_secs(5), s.next())
            .await
            .unwrap()?
            .ok()?;
        let Message::Binary(b) = m else { continue };
        let aad = [
            &crypto::reply_aad("/api/v1/ws", &hello[..24])[..],
            &seq.to_be_bytes(),
        ]
        .concat();
        seq += 1;
        return Some(
            serde_json::from_slice::<Value>(&crypto::open(&p.keys.to_phone, &aad, &b).unwrap().1)
                .unwrap(),
        );
    };
    assert_eq!(next(&mut s).await.unwrap()["transfers"], json!([]));
    pc.app.send_text("hi".into()).unwrap();
    let v = next(&mut s).await.unwrap();
    assert_eq!(v["transfers"][0]["kind"], "text");
    assert!(
        !v.to_string().contains("hi\""),
        "content is not part of the offer"
    );
    pc.app.disconnect(None);
    while let Some(v) = next(&mut s).await {
        assert_eq!(v["transfers"].as_array().map(Vec::len), Some(1));
    }
}

#[tokio::test]
async fn network_change_stops_everything() {
    let mut pc = Pc::new();
    pc.start(Mode::Quick).await;
    let p = pc.paired().await;
    let (id, f) = p.offer(&[("a.bin", 2 << 20)]).await.unwrap();
    pc.app.accept_incoming(&id, None, false).unwrap();
    p.chunk(&id, &f[0], 0, &noise(1 << 20, 1)).await.unwrap();
    // A harmless change notification keeps the session.
    pc.net.signal.raise();
    p.rpc(json!({ "op": "offset", "id": id, "file": f[0] }))
        .await
        .unwrap();
    // The network is no longer the one the user chose.
    pc.net.valid.store(false, SeqCst);
    pc.net.signal.raise();
    assert!(p.chunk(&id, &f[0], 1, &noise(1 << 20, 2)).await.is_err());
    until("stopped", || pc.view()["share"].is_null()).await;
    assert_eq!(pc.view()["notice"]["code"], "network_changed");
    until("port free", || {
        std::net::TcpListener::bind((LO, pc.port)).is_ok()
    })
    .await;
    assert_eq!(
        std::fs::read_dir(pc.dir.join("in")).unwrap().count(),
        0,
        "the partial file is gone"
    );
    // Nothing restarts on its own when the network returns.
    pc.net.valid.store(true, SeqCst);
    pc.net.signal.raise();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(pc.view()["share"].is_null());
}

#[tokio::test]
async fn stop_works_while_pairing_and_sockets_are_bounded() {
    let mut pc = Pc::new();
    pc.start(Mode::Quick).await;
    let mut held = vec![];
    for _ in 0..16 {
        held.push(tokio::net::TcpStream::connect((LO, pc.port)).await.unwrap());
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut p = Phone::scan(&pc);
    assert!(
        p.exchange().await.is_err(),
        "one address cannot take more sockets"
    );
    held.clear();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let code = p.exchange().await.unwrap();
    pc.server.stop(&pc.app).await;
    assert!(pc.app.answer_pairing(&code, true).is_err());
    assert!(p.status().await.is_err());
    std::net::TcpListener::bind((LO, pc.port)).unwrap();
    // A busy port is reported, never taken over.
    let other = std::net::TcpListener::bind((LO, pc.port)).unwrap();
    let r = pc
        .server
        .start(&pc.app, "1-127.0.0.1", Mode::Quick, pc.port)
        .await;
    assert_eq!(r.unwrap_err(), "port_busy");
    drop(other);
    assert_eq!(
        pc.server
            .start(&pc.app, "1-127.0.0.1", Mode::Https, pc.port)
            .await
            .unwrap_err(),
        "cert_missing"
    );
    assert!(
        pc.view()["share"].is_null(),
        "HTTPS never falls back to HTTP"
    );
}

// Regressions from the independent review, see docs/SECURITY_REVIEW.md.

#[tokio::test]
async fn a_lost_answer_never_loses_the_file_or_text() {
    let mut pc = Pc::new();
    pc.start(Mode::Quick).await;
    let p = pc.paired().await;
    pc.app.queue_paths(vec![pc.file("empty.txt", b"")]);
    pc.app.send_queue(false).unwrap();
    let (id, f) = sent(&pc);
    p.rpc(json!({ "op": "accept", "id": id })).await.unwrap();
    // Also covers an empty file, for which no byte is ever read.
    let done = json!({ "op": "received", "id": id, "file": f[0].0, "sha256": hex::encode(Sha256::digest(b"")) });
    p.rpc(done.clone()).await.unwrap();
    assert_eq!(pc.transfer(&id)["state"], "done");
    p.rpc(done)
        .await
        .expect("asking again gives the same answer");

    pc.app.send_text("xin chào".into()).unwrap();
    let id = sent(&pc).0;
    p.rpc(json!({ "op": "accept", "id": id })).await.unwrap();
    for _ in 0..2 {
        let r = p.rpc(json!({ "op": "get_text", "id": id })).await.unwrap();
        assert_eq!(r["text"], "xin chào");
    }
}

#[tokio::test]
async fn pairing_drops_the_sockets_of_everybody_else() {
    let mut pc = Pc::new();
    pc.start(Mode::Quick).await;
    // Loopback offers many addresses, which stand in for a second machine.
    let other = tokio::net::TcpSocket::new_v4().unwrap();
    other.bind("127.0.0.2:0".parse().unwrap()).unwrap();
    let mut other = other.connect((LO, pc.port).into()).await.unwrap();
    other
        .write_all(b"POST /api/v1/rpc HTTP/1.1\r\n")
        .await
        .unwrap();
    pc.paired().await;
    let end = tokio::time::timeout(Duration::from_secs(3), other.read(&mut [0; 64])).await;
    assert!(matches!(end.expect("closed at once"), Ok(0) | Err(_)));
}

#[tokio::test]
async fn a_failed_send_keeps_the_queue_and_remote_paths_are_refused() {
    let mut pc = Pc::new();
    pc.start(Mode::Quick).await;
    let p = pc.paired().await;
    let start = std::time::Instant::now();
    pc.app.queue_paths(vec![
        r"\\packetlink.invalid\share\x".into(),
        r"\\?\UNC\packetlink.invalid\share".into(),
    ]);
    assert!(
        start.elapsed() < Duration::from_millis(200),
        "no name lookup"
    );
    assert_eq!(pc.view()["notice"]["code"], "not_local");
    assert!(pc.view()["queue"].as_array().unwrap().is_empty());

    let path = pc.file("a.txt", b"one");
    pc.app.queue_paths(vec![path.clone()]);
    std::fs::write(&path, b"changed").unwrap();
    assert_eq!(pc.app.send_queue(false).unwrap_err(), "source_changed");
    assert_eq!(pc.view()["queue"].as_array().unwrap().len(), 1);

    // Offers nobody accepted leave no history.
    let mut s = pc.app.settings();
    s.history = true;
    pc.app.update_settings(s).unwrap();
    let (id, _) = p.offer(&[("spam", 1)]).await.unwrap();
    p.rpc(json!({ "op": "cancel", "id": id })).await.unwrap();
    assert!(pc.app.history().is_empty());
    let (id, f) = p.offer(&[("kept", 1)]).await.unwrap();
    pc.app.accept_incoming(&id, None, false).unwrap();
    p.upload(&id, &f[0], b"k").await.unwrap();
    assert_eq!(pc.app.history().len(), 1);
}

#[tokio::test]
async fn a_cancelled_zip_stays_cancelled() {
    let mut pc = Pc::new();
    pc.start(Mode::Quick).await;
    let p = pc.paired().await;
    let data = noise(60 << 20, 4);
    pc.app
        .queue_paths(vec![pc.file("a", &data), pc.file("b", &data)]);
    pc.app.send_queue(false).unwrap();
    let id = sent(&pc).0;
    p.rpc(json!({ "op": "accept", "id": id })).await.unwrap();
    p.rpc(json!({ "op": "zip", "id": id })).await.unwrap();
    let zip = pc.transfer(&id)["zip"].clone();
    assert_eq!(zip["state"], "preparing");
    p.rpc(json!({ "op": "cancel_file", "id": id, "file": zip["id"] }))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(pc.transfer(&id)["zip"]["state"], "cancelled");
    assert_eq!(pc.transfer(&id)["state"], "active");
}
