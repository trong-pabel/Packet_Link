//! Small rotating log. Only this program's own fixed messages are written: no names, paths,
//! addresses, headers or keys (see the test `logs_hold_no_secret_name_or_path`).

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use tracing_subscriber::fmt::MakeWriter;

const MAX: u64 = 512 * 1024;
static DEBUG: AtomicBool = AtomicBool::new(false);

pub fn set_debug(on: bool) {
    DEBUG.store(on, Relaxed);
}

#[derive(Clone)]
pub struct Log(Arc<Mutex<(PathBuf, Option<File>)>>);

impl Write for Log {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if g.1
            .as_ref()
            .and_then(|f| f.metadata().ok())
            .is_none_or(|m| m.len() > MAX)
        {
            g.1 = None;
            if std::fs::metadata(&g.0).is_ok_and(|m| m.len() > MAX) {
                let _ = std::fs::rename(&g.0, g.0.with_extension("old.log"));
            }
            g.1 = OpenOptions::new().append(true).create(true).open(&g.0).ok();
        }
        if let Some(f) = &mut g.1 {
            f.write_all(b)?;
        }
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl<'a> MakeWriter<'a> for Log {
    type Writer = Log;
    fn make_writer(&'a self) -> Log {
        self.clone()
    }
}

struct OwnMessages;
impl<S: tracing::Subscriber> tracing_subscriber::layer::Filter<S> for OwnMessages {
    fn enabled(
        &self,
        m: &tracing::Metadata<'_>,
        _: &tracing_subscriber::layer::Context<'_, S>,
    ) -> bool {
        let max = if DEBUG.load(Relaxed) {
            tracing::Level::DEBUG
        } else {
            tracing::Level::INFO
        };
        m.target().to_ascii_lowercase().starts_with("packetlink") && *m.level() <= max
    }
}

pub fn init(file: PathBuf) {
    use tracing_subscriber::prelude::*;
    let _ = file.parent().map(std::fs::create_dir_all);
    let layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(Log(Arc::new(Mutex::new((file, None)))));
    let _ = tracing_subscriber::registry()
        .with(layer.with_filter(OwnMessages))
        .try_init();
}
