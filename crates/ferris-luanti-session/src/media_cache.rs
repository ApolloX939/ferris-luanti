//! Caches of media files, keyed by SHA-1.
//!
//! A server announces every media file with its SHA-1. A session given a
//! [`MediaCache`] (see [`Config::media_cache`](crate::session::Config::media_cache))
//! looks each announced file up first and only requests the ones it does not
//! have, and stores every file that arrives intact. Luanti's own client does
//! the same (`ClientMediaDownloader::step`, `checkAndLoad` in
//! `clientmedia.cpp`).
//!
//! The cache is best effort: a failed read is a miss and a failed write is
//! ignored. Anything a cache returns is checked against the SHA-1 it was
//! asked for, so a corrupt or tampered entry cannot be used.
//!
//! The methods are synchronous. [`DirMediaCache`] does blocking file I/O on
//! the calling thread, which for media files is brief, but is worth knowing
//! if the caller is latency sensitive.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use sha1::{Digest, Sha1};

/// A SHA-1 digest.
pub type Sha1Digest = [u8; 20];

/// A store of media files by content hash.
pub trait MediaCache: fmt::Debug + Send + Sync {
    /// Returns the file with this hash, if cached. The session verifies the
    /// result, so an implementation need not.
    fn get(&self, sha1: &Sha1Digest) -> Option<Vec<u8>>;

    /// The size of the cached file with this hash, if there is one, without
    /// reading it. A session that is not asked to deliver file contents
    /// uses this to skip a file it already has, so implementations should
    /// make it cheaper than [`get`](Self::get). The default calls `get`.
    ///
    /// It does not check the contents; [`get`](Self::get) does.
    fn size(&self, sha1: &Sha1Digest) -> Option<u64> {
        self.get(sha1).map(|data| data.len() as u64)
    }

    /// Stores a file whose hash is `sha1`. Errors should be swallowed.
    fn put(&self, sha1: &Sha1Digest, data: &[u8]);
}

/// A cache held in memory, for tests and short-lived programs.
#[derive(Debug, Default)]
pub struct MemoryMediaCache {
    files: Mutex<HashMap<Sha1Digest, Vec<u8>>>,
}

impl MemoryMediaCache {
    /// An empty cache.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of files held.
    pub fn len(&self) -> usize {
        self.files.lock().map_or(0, |f| f.len())
    }

    /// Whether it holds nothing.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl MediaCache for MemoryMediaCache {
    fn get(&self, sha1: &Sha1Digest) -> Option<Vec<u8>> {
        self.files.lock().ok()?.get(sha1).cloned()
    }

    fn size(&self, sha1: &Sha1Digest) -> Option<u64> {
        Some(self.files.lock().ok()?.get(sha1)?.len() as u64)
    }

    fn put(&self, sha1: &Sha1Digest, data: &[u8]) {
        if let Ok(mut files) = self.files.lock() {
            files.insert(*sha1, data.to_vec());
        }
    }
}

/// A cache in a directory, one file per entry named by the lowercase hex of
/// its SHA-1.
#[derive(Debug, Clone)]
pub struct DirMediaCache {
    dir: PathBuf,
}

impl DirMediaCache {
    /// Uses `dir`, creating it if needed.
    pub fn new(dir: impl Into<PathBuf>) -> io::Result<Self> {
        let dir = dir.into();
        fs::create_dir_all(&dir)?;
        Ok(Self { dir })
    }

    /// The directory in use.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn path_for(&self, sha1: &Sha1Digest) -> PathBuf {
        self.dir.join(hex(sha1))
    }
}

impl MediaCache for DirMediaCache {
    fn get(&self, sha1: &Sha1Digest) -> Option<Vec<u8>> {
        // A file in a shared or old directory may be damaged or replaced, so
        // its contents are checked against the name it was stored under.
        let data = fs::read(self.path_for(sha1)).ok()?;
        (sha1_of(&data) == *sha1).then_some(data)
    }

    fn size(&self, sha1: &Sha1Digest) -> Option<u64> {
        let meta = fs::metadata(self.path_for(sha1)).ok()?;
        meta.is_file().then_some(meta.len())
    }

    fn put(&self, sha1: &Sha1Digest, data: &[u8]) {
        let path = self.path_for(sha1);
        if path.exists() {
            return;
        }
        // Write beside the final name and rename, so a crash or a second
        // process never leaves a half-written entry under the real name.
        let temp = self
            .dir
            .join(format!("{}.part{}", hex(sha1), std::process::id()));
        if fs::write(&temp, data).is_err() || fs::rename(&temp, &path).is_err() {
            let _ = fs::remove_file(&temp);
        }
    }
}

/// Lowercase hex of a digest.
pub fn hex(digest: &Sha1Digest) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// The SHA-1 of `data`.
pub fn sha1_of(data: &[u8]) -> Sha1Digest {
    Sha1::digest(data).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        std::env::temp_dir().join(format!(
            "ferris-luanti-cache-{tag}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn hex_is_lowercase_and_40_chars() {
        let digest = sha1_of(b"abc");
        // the standard SHA-1 test vector
        assert_eq!(hex(&digest), "a9993e364706816aba3e25717850c26c9cd0d89d");
    }

    #[test]
    fn memory_cache_stores_and_returns() {
        let cache = MemoryMediaCache::new();
        assert!(cache.is_empty());
        let key = sha1_of(b"data");
        assert_eq!(cache.get(&key), None);
        cache.put(&key, b"data");
        assert_eq!(cache.get(&key), Some(b"data".to_vec()));
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn dir_cache_round_trips_and_names_files_by_hash() {
        let dir = temp_dir("rt");
        let cache = DirMediaCache::new(&dir).unwrap();
        let key = sha1_of(b"hello");
        assert_eq!(cache.get(&key), None);
        cache.put(&key, b"hello");
        assert_eq!(cache.get(&key), Some(b"hello".to_vec()));
        assert_eq!(
            fs::read(dir.join("aaf4c61ddcc5e8a2dabede0f3b482cd9aea9434d")).unwrap(),
            b"hello"
        );
        // a second put does not rewrite or leave temporary files behind
        cache.put(&key, b"hello");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn dir_cache_survives_an_unwritable_location() {
        let dir = temp_dir("bad");
        let cache = DirMediaCache::new(&dir).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        // the directory is gone: put is silently dropped, get misses
        let key = sha1_of(b"x");
        cache.put(&key, b"x");
        assert_eq!(cache.get(&key), None);
    }
}
