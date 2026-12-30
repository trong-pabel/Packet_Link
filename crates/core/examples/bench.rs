//! Loopback throughput: `cargo run --release --example bench -- [MiB]`.
//! Measures this PC's CPU and disk cost, not Wi-Fi and not Safari.

#[path = "../tests/support/mod.rs"]
mod support;
use packetlink_core::app::Mode;
use packetlink_core::store::hash_file;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::time::Instant;
use support::{Pc, noise};

#[tokio::main]
async fn main() {
    let mib: usize = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(1024);
    let mut pc = Pc::new();
    let mut s = pc.app.settings();
    s.quick_download_max_mib = 2048;
    pc.app.update_settings(s).unwrap();
    pc.start(Mode::Quick).await;
    let p = pc.paired().await;
    let block = noise(1 << 20, 77);

    let (id, f) = p.offer(&[("big.bin", (mib as u64) << 20)]).await.unwrap();
    pc.app.accept_incoming(&id, None, true).unwrap();
    let mut h = Sha256::new();
    let t = Instant::now();
    for n in 0..mib {
        h.update(&block);
        p.chunk(&id, &f[0], n as u64, &block).await.unwrap();
    }
    let sha = hex::encode(h.finalize());
    p.rpc(json!({ "op": "complete", "id": id, "file": f[0], "sha256": sha }))
        .await
        .unwrap();
    println!(
        "upload   (encrypted, hashed, flushed) {mib} MiB: {:.0} MiB/s",
        mib as f64 / t.elapsed().as_secs_f64()
    );
    let saved = pc.dir.join("in/big.bin");
    assert_eq!(
        hash_file(&saved).unwrap(),
        sha,
        "independent hash of the saved file"
    );

    let down = mib.min(2048);
    std::fs::File::options()
        .write(true)
        .open(&saved)
        .unwrap()
        .set_len((down as u64) << 20)
        .unwrap();
    pc.app.queue_paths(vec![saved]);
    pc.app.send_queue(false).unwrap();
    let t0 = pc.view()["transfers"][0].clone();
    let (id, file) = (
        t0["id"].as_str().unwrap(),
        t0["files"][0]["id"].as_str().unwrap(),
    );
    p.rpc(json!({ "op": "accept", "id": id })).await.unwrap();
    let t = Instant::now();
    let mut h = Sha256::new();
    for n in 0..down {
        h.update(p.read(id, file, n as u64).await.unwrap());
    }
    p.rpc(json!({ "op": "received", "id": id, "file": file, "sha256": hex::encode(h.finalize()) }))
        .await
        .unwrap();
    println!(
        "download (encrypted, both hashes equal) {down} MiB: {:.0} MiB/s",
        down as f64 / t.elapsed().as_secs_f64()
    );
}
