//! Loopback host for browser tests: stands in for the desktop window over stdin/stdout.
//! It is an example target, so it is never part of the app or its installer.

#[path = "../tests/support/mod.rs"]
mod support;
use packetlink_core::app::Mode;
use serde_json::{Value, json};
use std::io::BufRead;
use support::Pc;

#[tokio::main]
async fn main() {
    let mut pc = Pc::new();
    let mut s = pc.app.settings();
    s.chunk_mib = 4;
    pc.app.update_settings(s).unwrap();
    pc.start(Mode::Quick).await;
    println!("{}", json!({ "port": pc.port, "dir": pc.dir }));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
    std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines().map_while(Result::ok) {
            let _ = tx.send(serde_json::from_str(&l).unwrap());
        }
    });
    while let Some(c) = rx.recv().await {
        let id = c["id"].as_str().unwrap_or("");
        let r: Result<Value, String> = match c["cmd"].as_str().unwrap() {
            "url" => Ok(json!(pc.app.pairing_url())),
            "qr" => pc.app.new_qr().map(|()| Value::Null),
            "approve" => pc.app.answer_pairing(id, true).map(|()| Value::Null),
            "view" => Ok(pc.view()),
            "send" => {
                pc.app.queue_paths(
                    c["paths"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|p| p.as_str().unwrap().into())
                        .collect(),
                );
                pc.app.send_queue(c["zip"] == true).map(|()| Value::Null)
            }
            "text" => pc
                .app
                .send_text(c["text"].as_str().unwrap().into())
                .map(|()| Value::Null),
            "accept" => pc.app.accept_incoming(id, None, true).map(|()| Value::Null),
            "reject" => pc.app.reject_incoming(id).map(|()| Value::Null),
            "disconnect" => Ok(json!(pc.app.disconnect(None))),
            _ => Err("unknown".into()),
        };
        println!("{}", r.unwrap_or_else(|e| json!({ "error": e })));
    }
    pc.server.stop(&pc.app).await;
}
