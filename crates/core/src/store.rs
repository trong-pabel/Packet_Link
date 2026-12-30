//! Files on disk: receiving without ever overwriting, reading without ever sending something else.

use crate::names;
use crate::win;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const DELETE: u32 = 0x0001_0000;
const SHARE_READ: u32 = 1;
const SHARE_READ_WRITE: u32 = 3;
const FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000; // needed to open a directory
const FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
const ATTR_HIDDEN: u32 = 0x2;
const ATTR_SYSTEM: u32 = 0x4;
/// OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS: reading would fetch the file from a cloud.
const ATTR_CLOUD: u32 = 0x1000 | 0x4_0000 | 0x40_0000;
const FAT32_MAX: u64 = u32::MAX as u64;
/// Never fill a disk completely.
const DISK_MARGIN: u64 = 200 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StoreError {
    NotLocal,
    CloudOnly,
    NotAFile,
    SourceChanged,
    Unreadable,
    DestinationUnusable,
    DiskFull,
    FileTooLargeForDisk,
    WriteFailed,
    OutOfOrder,
    TooLong,
    HashMismatch,
    Incomplete,
}
use StoreError::*;

pub fn sha256_hex(h: Sha256) -> String {
    hex::encode(h.finalize())
}

// ---------------------------------------------------------------- sending

/// What the user picked. The path never leaves this process.
#[derive(Clone, Debug)]
pub struct Source {
    path: PathBuf,
    id: (u32, u64),
    pub size: u64,
    modified: Option<SystemTime>,
    pub hidden: bool,
}

/// Others may read but not write, replace or delete the file while this handle is open.
fn open_locked(path: &Path) -> Result<File, StoreError> {
    let f = OpenOptions::new()
        .read(true)
        .share_mode(SHARE_READ)
        .open(path)
        .map_err(|_| Unreadable)?;
    let m = f.metadata().map_err(|_| Unreadable)?;
    if !m.is_file() {
        return Err(NotAFile);
    }
    let real = win::final_path(&f).map_err(|_| NotLocal)?;
    win::local_root(&real).ok_or(NotLocal)?;
    Ok(f)
}

/// Decided from the text and the drive type, so an SMB server is never contacted.
pub(crate) fn is_remote_path(path: &Path) -> bool {
    let s = path.as_os_str().to_string_lossy().replace('/', "\\");
    let s = s
        .strip_prefix(r"\\?\")
        .filter(|r| !r.to_uppercase().starts_with("UNC\\"))
        .unwrap_or(&s);
    win::local_root(Path::new(&format!(r"\\?\{s}"))).is_none()
}

impl Source {
    pub fn inspect(path: &Path) -> Result<Self, StoreError> {
        if is_remote_path(path) {
            return Err(NotLocal);
        }
        // Attributes first: opening a cloud placeholder could already trigger a download.
        let m = std::fs::metadata(path).map_err(|_| Unreadable)?;
        if m.file_attributes() & ATTR_CLOUD != 0 {
            return Err(CloudOnly);
        }
        let f = open_locked(path)?;
        let m = f.metadata().map_err(|_| Unreadable)?;
        Ok(Self {
            path: path.to_path_buf(),
            id: win::file_id(&f).map_err(|_| Unreadable)?,
            size: m.len(),
            modified: m.modified().ok(),
            hidden: m.file_attributes() & (ATTR_HIDDEN | ATTR_SYSTEM) != 0,
        })
    }

    /// Opens the same file again for a transfer, or fails if it was edited, swapped or removed.
    pub fn open(&self) -> Result<File, StoreError> {
        let f = open_locked(&self.path)?;
        let m = f.metadata().map_err(|_| Unreadable)?;
        let same = win::file_id(&f).ok() == Some(self.id)
            && m.len() == self.size
            && m.modified().ok() == self.modified;
        if same { Ok(f) } else { Err(SourceChanged) }
    }
}

/// Files below `dir` with their relative names. Links and junctions are never followed.
pub fn walk(dir: &Path, max: usize) -> Result<Vec<(PathBuf, String)>, StoreError> {
    if is_remote_path(dir) {
        return Err(NotLocal);
    }
    let base = dir
        .file_name()
        .map(|n| names::sanitize(&n.to_string_lossy()))
        .unwrap_or_else(|| "folder".into());
    let mut out = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), base)];
    while let Some((d, rel)) = stack.pop() {
        for e in std::fs::read_dir(&d).map_err(|_| Unreadable)? {
            let e = e.map_err(|_| Unreadable)?;
            let t = e.file_type().map_err(|_| Unreadable)?;
            let child = format!(
                "{rel}/{}",
                names::sanitize(&e.file_name().to_string_lossy())
            );
            if t.is_symlink() {
                continue;
            } else if t.is_dir() {
                if child.matches('/').count() < 64 {
                    stack.push((e.path(), child));
                }
            } else {
                out.push((e.path(), child));
            }
            if out.len() > max {
                return Err(TooLong);
            }
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    Ok(out)
}

pub fn read_at(f: &File, mut offset: u64, buf: &mut [u8]) -> Result<(), StoreError> {
    let mut at = 0;
    while at < buf.len() {
        match f.seek_read(&mut buf[at..], offset) {
            Ok(0) => return Err(SourceChanged),
            Ok(n) => {
                at += n;
                offset += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return Err(Unreadable),
        }
    }
    Ok(())
}

/// Anonymous scratch file (ZIP, pasted image) that Windows deletes with its last handle.
pub fn scratch(dir: &Path) -> Result<File, StoreError> {
    std::fs::create_dir_all(dir).map_err(|_| WriteFailed)?;
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .share_mode(0)
        .custom_flags(FLAG_DELETE_ON_CLOSE)
        .open(dir.join(format!("{}.tmp", crate::crypto::random_id())))
        .map_err(|_| WriteFailed)
}

pub fn ensure_space(dir: &Path, need: u64) -> Result<(), StoreError> {
    let free = win::free_space(dir).map_err(|_| DestinationUnusable)?;
    if need.checked_add(DISK_MARGIN).is_some_and(|n| n <= free) {
        Ok(())
    } else {
        Err(DiskFull)
    }
}

/// Stored (uncompressed) ZIP64. `progress` returns false to cancel.
pub fn build_zip(
    dir: &Path,
    entries: &[(String, std::sync::Arc<File>, u64)],
    mut progress: impl FnMut(u64) -> bool,
) -> Result<(File, u64), StoreError> {
    use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};
    let total = entries
        .iter()
        .try_fold(0u64, |a, e| a.checked_add(e.2)?.checked_add(1024))
        .ok_or(DiskFull)?;
    let f = scratch(dir)?;
    ensure_space(dir, total)?;
    let mut z = ZipWriter::new(io::BufWriter::with_capacity(256 * 1024, f));
    let mut used = std::collections::HashSet::new();
    let mut buf = vec![0; 1024 * 1024];
    for (name, src, size) in entries {
        let safe: Vec<String> = name.split('/').map(names::sanitize).collect();
        let safe = safe.join("/");
        let name = (0..)
            .map(|n| names::numbered(&safe, n))
            .find(|n| used.insert(n.to_lowercase()))
            .ok_or(WriteFailed)?;
        let opt = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .large_file(*size >= FAT32_MAX);
        z.start_file(name, opt).map_err(|_| WriteFailed)?;
        let mut at = 0;
        while at < *size {
            let n = buf.len().min((*size - at) as usize);
            read_at(src, at, &mut buf[..n])?;
            z.write_all(&buf[..n]).map_err(|_| WriteFailed)?;
            at += n as u64;
            if !progress(n as u64) {
                return Err(Incomplete);
            }
        }
    }
    let f = z
        .finish()
        .map_err(|_| WriteFailed)?
        .into_inner()
        .map_err(|_| WriteFailed)?;
    let len = f.metadata().map_err(|_| WriteFailed)?.len();
    Ok((f, len))
}

// ---------------------------------------------------------------- receiving

/// A verified local destination directory. The open handle keeps it from being renamed or swapped.
pub struct Dest {
    _lock: File,
    path: PathBuf,
    fat32: bool,
}

impl Dest {
    pub fn open(dir: &Path) -> Result<Self, StoreError> {
        if is_remote_path(dir) {
            return Err(NotLocal);
        }
        std::fs::create_dir_all(dir).map_err(|_| DestinationUnusable)?;
        let lock = OpenOptions::new()
            .access_mode(GENERIC_READ)
            .share_mode(SHARE_READ_WRITE)
            .custom_flags(FLAG_BACKUP_SEMANTICS)
            .open(dir)
            .map_err(|_| DestinationUnusable)?;
        if !lock.metadata().is_ok_and(|m| m.is_dir()) {
            return Err(DestinationUnusable);
        }
        // From here on only the resolved path of the locked handle is used.
        let path = win::final_path(&lock).map_err(|_| DestinationUnusable)?;
        let root = win::local_root(&path).ok_or(NotLocal)?;
        let fat32 = win::filesystem(&root)
            .map_err(|_| DestinationUnusable)?
            .starts_with("FAT");
        Ok(Self {
            _lock: lock,
            path,
            fat32,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Checked before accepting, for the whole batch.
    pub fn check(&self, sizes: &[u64]) -> Result<(), StoreError> {
        if self.fat32 && sizes.iter().any(|s| *s > FAT32_MAX) {
            return Err(FileTooLargeForDisk);
        }
        let total = sizes
            .iter()
            .try_fold(0u64, |a, b| a.checked_add(*b))
            .ok_or(DiskFull)?;
        ensure_space(&self.path, total)
    }
}

/// One incoming file. Until `finish` it is an exclusive temporary that vanishes when dropped.
pub struct Sink {
    file: File,
    size: u64,
    chunk: u64,
    next: u64,
    hash: Sha256,
    last: Option<[u8; 32]>,
}

impl Sink {
    pub fn create(dest: &Dest, size: u64, chunk: u64) -> Result<Self, StoreError> {
        dest.check(&[size])?;
        let file = OpenOptions::new()
            .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE)
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(
                dest.path
                    .join(format!(".packetlink-{}.part", crate::crypto::random_id())),
            )
            .map_err(|_| DestinationUnusable)?;
        win::set_delete_on_close(&file, true).map_err(|_| DestinationUnusable)?;
        file.set_len(size).map_err(|_| DiskFull)?; // reserves the space now
        Ok(Self {
            file,
            size,
            chunk,
            next: 0,
            hash: Sha256::new(),
            last: None,
        })
    }

    pub fn chunks(&self) -> u64 {
        self.size.div_ceil(self.chunk)
    }
    pub fn next(&self) -> u64 {
        self.next
    }
    pub fn written(&self) -> u64 {
        (self.next * self.chunk).min(self.size)
    }
    /// Hash of everything written so far; lets a reloaded page prove it holds the same file.
    pub fn prefix_hash(&self) -> String {
        sha256_hex(self.hash.clone())
    }
    pub fn restart(&mut self) {
        self.next = 0;
        self.hash = Sha256::new();
        self.last = None;
    }

    /// Strictly sequential. Repeating the previous chunk is accepted once more without writing.
    /// Returns the number of new bytes.
    pub fn write(&mut self, index: u64, data: &[u8]) -> Result<u64, StoreError> {
        let digest: [u8; 32] = Sha256::digest(data).into();
        if index.checked_add(1) == Some(self.next) && self.last == Some(digest) {
            return Ok(0);
        }
        if index != self.next || index >= self.chunks() {
            return Err(OutOfOrder);
        }
        let offset = index * self.chunk;
        if data.len() as u64 != self.chunk.min(self.size - offset) {
            return Err(TooLong);
        }
        let mut at = 0;
        while at < data.len() {
            match self.file.seek_write(&data[at..], offset + at as u64) {
                Ok(0) => return Err(WriteFailed),
                Ok(n) => at += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return Err(WriteFailed),
            }
        }
        self.hash.update(data);
        self.last = Some(digest);
        self.next += 1;
        Ok(data.len() as u64)
    }

    /// Checks size and hash before anything becomes visible.
    pub fn verify(&self, expected: &str) -> Result<String, StoreError> {
        if self.next != self.chunks()
            || self.file.metadata().map(|m| m.len()).ok() != Some(self.size)
        {
            return Err(Incomplete);
        }
        let ours = self.prefix_hash();
        if !ours.eq_ignore_ascii_case(expected) {
            return Err(HashMismatch);
        }
        self.file.sync_all().map_err(|_| WriteFailed)?;
        Ok(ours)
    }

    /// Publishes the file under a free name; the rename itself refuses to replace.
    pub fn publish(self, dest: &Dest, name: &str) -> Result<String, StoreError> {
        let name = names::sanitize(name);
        win::set_delete_on_close(&self.file, false).map_err(|_| WriteFailed)?;
        for n in 0..10_000 {
            let candidate = names::numbered(&name, n);
            let path = dest.path.join(&candidate);
            match win::rename_no_replace(&self.file, &path) {
                Ok(()) => {
                    drop(self.file);
                    mark_of_the_web(&path);
                    return Ok(candidate);
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                // A directory or a locked file with that name also reports "access denied".
                Err(e)
                    if e.kind() == io::ErrorKind::PermissionDenied
                        && path.symlink_metadata().is_ok() => {}
                Err(_) => break,
            }
        }
        let _ = win::set_delete_on_close(&self.file, true);
        Err(WriteFailed)
    }
}

/// Lets SmartScreen and Office treat the file as coming from another device.
/// Filesystems without named streams simply cannot store it.
fn mark_of_the_web(path: &Path) {
    let mut s = path.as_os_str().to_owned();
    s.push(":Zone.Identifier");
    let r = OpenOptions::new().write(true).create_new(true).open(s);
    if r.and_then(|mut f| f.write_all(b"[ZoneTransfer]\r\nZoneId=3\r\n"))
        .is_err()
    {
        tracing::info!("the destination does not store the Mark of the Web");
    }
}

/// Independent hash of a finished file, used by tests and tools.
pub fn hash_file(path: &Path) -> io::Result<String> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0; 1 << 20];
    loop {
        match f.read(&mut buf)? {
            0 => return Ok(sha256_hex(h)),
            n => h.update(&buf[..n]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new() -> Self {
            let p = std::env::temp_dir()
                .join(format!("packetlink-test-{}", crate::crypto::random_id()));
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn names(&self) -> Vec<String> {
            let mut v: Vec<_> = std::fs::read_dir(&self.0)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            v.sort();
            v
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn receive(dest: &Dest, name: &str, data: &[u8]) -> Result<String, StoreError> {
        let mut s = Sink::create(dest, data.len() as u64, 4)?;
        for (i, c) in data.chunks(4).enumerate() {
            s.write(i as u64, c)?;
        }
        s.verify(&sha256_hex(Sha256::new_with_prefix(data)))?;
        s.publish(dest, name)
    }

    #[test]
    fn never_overwrites_and_marks_the_file() {
        let t = Tmp::new();
        std::fs::write(t.0.join("a.txt"), "mine").unwrap();
        std::fs::create_dir(t.0.join("a (1).txt")).unwrap();
        let d = Dest::open(&t.0).unwrap();
        assert_eq!(receive(&d, "../a.txt", b"zz").unwrap(), ".._a.txt");
        assert_eq!(receive(&d, "a.txt", b"0123456789").unwrap(), "a (2).txt");
        assert_eq!(receive(&d, "A.TXT", b"").unwrap(), "A (3).TXT");
        assert_eq!(std::fs::read_to_string(t.0.join("a.txt")).unwrap(), "mine");
        assert_eq!(std::fs::read(t.0.join("a (2).txt")).unwrap(), b"0123456789");
        assert!(
            std::fs::read_to_string(t.0.join("a (2).txt:Zone.Identifier"))
                .unwrap()
                .contains("ZoneId=3")
        );
        assert!(!t.names().iter().any(|n| n.ends_with(".part")));
    }

    #[test]
    fn chunks_must_be_sequential_and_exact() {
        let t = Tmp::new();
        let d = Dest::open(&t.0).unwrap();
        let mut s = Sink::create(&d, 10, 4).unwrap();
        assert_eq!(s.write(1, b"4567"), Err(OutOfOrder));
        assert_eq!(s.write(u64::MAX, b"4567"), Err(OutOfOrder));
        assert_eq!(s.write(0, b"012"), Err(TooLong));
        assert_eq!(s.write(0, b"01234"), Err(TooLong));
        assert_eq!(s.write(0, b"0123"), Ok(4));
        assert_eq!(s.write(0, b"0123"), Ok(0)); // identical retry
        assert_eq!(s.write(0, b"XXXX"), Err(OutOfOrder)); // different content is not a retry
        assert_eq!(s.write(1, b"4567"), Ok(4));
        assert!(matches!(s.verify(""), Err(Incomplete)));
        assert_eq!(s.write(2, b"89AB"), Err(TooLong));
        assert_eq!(s.write(2, b"89"), Ok(2));
        assert_eq!(s.write(3, b""), Err(OutOfOrder));
        assert_eq!(s.verify(&"0".repeat(64)), Err(HashMismatch));
        drop(s);
        assert!(t.names().is_empty(), "an unfinished file must disappear");
    }

    #[test]
    fn destination_cannot_be_swapped_while_in_use() {
        let t = Tmp::new();
        let dir = t.0.join("in");
        let d = Dest::open(&dir).unwrap();
        assert!(std::fs::rename(&dir, t.0.join("moved")).is_err());
        assert!(std::fs::remove_dir(&dir).is_err());
        drop(d);
        std::fs::rename(&dir, t.0.join("moved")).unwrap();
    }

    #[test]
    fn network_paths_are_refused_without_contact() {
        for p in [
            r"\\server\share\f",
            r"\\?\UNC\server\share\f",
            "//server/share/f",
            r"\\.\pipe\x",
            "relative.txt",
        ] {
            assert!(
                matches!(Source::inspect(Path::new(p)), Err(NotLocal)),
                "{p}"
            );
            assert!(matches!(Dest::open(Path::new(p)), Err(NotLocal)), "{p}");
        }
    }

    #[test]
    fn source_is_locked_and_replacement_is_noticed() {
        let t = Tmp::new();
        let p = t.0.join("s.bin");
        std::fs::write(&p, "one").unwrap();
        let s = Source::inspect(&p).unwrap();
        let open = s.open().unwrap();
        assert!(
            std::fs::write(&p, "two").is_err(),
            "writers are locked out during a transfer"
        );
        assert!(std::fs::remove_file(&p).is_err());
        drop(open);
        std::fs::write(t.0.join("other"), "two").unwrap();
        std::fs::remove_file(&p).unwrap();
        assert!(matches!(s.open(), Err(Unreadable)));
        std::fs::rename(t.0.join("other"), &p).unwrap(); // same name and size, different file
        assert!(matches!(s.open(), Err(SourceChanged)));
    }

    #[test]
    fn zip_is_readable_with_safe_unique_names() {
        let t = Tmp::new();
        std::fs::write(t.0.join("x"), "hello").unwrap();
        let f = || Arc::new(File::open(t.0.join("x")).unwrap());
        let (z, len) = build_zip(
            &t.0.join("tmp"),
            &[
                ("d/ộ.txt".into(), f(), 5),
                ("d/ộ.txt".into(), f(), 5),
                ("../../e".into(), f(), 5),
            ],
            |_| true,
        )
        .unwrap();
        assert!(len > 15);
        let mut a = zip::ZipArchive::new(z).unwrap();
        let names: Vec<_> = (0..a.len())
            .map(|i| a.by_index(i).unwrap().name().unwrap().to_string())
            .collect();
        assert_eq!(names, ["d/ộ.txt", "d/ộ (1).txt", "file/file/e"]);
        let mut s = String::new();
        a.by_index(1).unwrap().read_to_string(&mut s).unwrap();
        assert_eq!(s, "hello");
        drop(a);
        assert_eq!(
            std::fs::read_dir(t.0.join("tmp")).unwrap().count(),
            0,
            "scratch files remove themselves"
        );
    }

    #[test]
    fn walk_ignores_junctions() {
        let t = Tmp::new();
        std::fs::create_dir_all(t.0.join("a/b")).unwrap();
        std::fs::create_dir_all(t.0.join("secret")).unwrap();
        std::fs::write(t.0.join("a/b/1.txt"), "").unwrap();
        std::fs::write(t.0.join("secret/no.txt"), "").unwrap();
        let st = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(t.0.join("a").join("link"))
            .arg(t.0.join("secret"))
            .output()
            .unwrap();
        assert!(st.status.success());
        let w = walk(&t.0.join("a"), 100).unwrap();
        assert_eq!(
            w.iter().map(|x| x.1.as_str()).collect::<Vec<_>>(),
            ["a/b/1.txt"]
        );
        assert!(matches!(walk(&t.0.join("a"), 0), Err(TooLong)));
        let _ = std::fs::remove_dir(t.0.join("a").join("link"));
    }
}
