//! Per-user JSON settings and the optional transfer history. Neither ever holds a secret.

use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MIB: u64 = 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub lang: String,
    pub theme: String,
    pub port: u16,
    /// `None` means Downloads\Packet Link.
    pub receive_dir: Option<PathBuf>,
    /// MB/s for all transfers together, 0 = unlimited.
    pub bandwidth_mb: u32,
    pub chunk_mib: u32,
    /// Largest file the phone may decrypt in memory in Quick Connect.
    pub quick_download_max_mib: u32,
    pub history: bool,
    pub debug: bool,
    /// "ask", "tray" or "exit".
    pub on_close: String,
    pub cert_path: Option<PathBuf>,
    pub key_path: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            lang: "vi".into(),
            theme: "system".into(),
            port: 8686,
            receive_dir: None,
            bandwidth_mb: 0,
            chunk_mib: 4,
            quick_download_max_mib: 512,
            history: false,
            debug: false,
            on_close: "ask".into(),
            cert_path: None,
            key_path: None,
        }
    }
}

impl Settings {
    /// Brings hand-edited or outdated values back into the supported range.
    pub fn normalized(mut self) -> Self {
        let one_of = |v: &mut String, ok: &[&str]| {
            if !ok.contains(&v.as_str()) {
                *v = ok[0].into();
            }
        };
        one_of(&mut self.lang, &["vi", "en"]);
        one_of(&mut self.theme, &["system", "light", "dark"]);
        one_of(&mut self.on_close, &["ask", "tray", "exit"]);
        self.port = self.port.max(1024);
        self.chunk_mib = self.chunk_mib.clamp(1, 16);
        self.bandwidth_mb = self.bandwidth_mb.min(10_000);
        self.quick_download_max_mib = self.quick_download_max_mib.clamp(16, 2048);
        self
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct HistoryItem {
    pub at: u64,
    /// "to_phone" or "to_pc".
    pub dir: String,
    pub names: Vec<String>,
    pub bytes: u64,
    pub state: String,
}

const HISTORY_DAYS: u64 = 30;
const HISTORY_MAX: usize = 500;

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn prune(items: &mut Vec<HistoryItem>, now: u64) {
    items.retain(|i| i.at + HISTORY_DAYS * 86400 > now);
    let extra = items.len().saturating_sub(HISTORY_MAX);
    items.drain(..extra);
}

/// A missing or damaged file gives the defaults.
pub fn load<T: Default + for<'a> Deserialize<'a>>(path: &Path) -> T {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Written next to the target and renamed, so a crash cannot leave half a file.
pub fn save<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension("new");
    std::fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    std::fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_settings_are_normalised() {
        let s: Settings =
            serde_json::from_str(r#"{"lang":"xx","port":80,"chunk_mib":999,"unknown":1}"#).unwrap();
        let s = s.normalized();
        assert_eq!((s.lang.as_str(), s.port, s.chunk_mib), ("vi", 1024, 16));
    }

    #[test]
    fn history_expires() {
        let item = |at| HistoryItem {
            at,
            dir: "to_pc".into(),
            names: vec![],
            bytes: 0,
            state: "done".into(),
        };
        let mut v = vec![item(0), item(100 * 86400)];
        prune(&mut v, 101 * 86400);
        assert_eq!(v.len(), 1);
    }
}
