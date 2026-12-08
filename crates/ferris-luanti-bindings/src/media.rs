//! The media the server has announced, and where the cache keeps it.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use ferris_luanti::media_cache::{DirMediaCache, Sha1Digest};
use ferris_luanti::session::Event;
use serde_json::{Value, json};

use crate::worker::Answer;
use crate::{Failure, Request};

/// The media files that have arrived, by name. Clones share them.
#[derive(Clone, Default)]
pub(crate) struct Media {
    cache: Option<DirMediaCache>,
    arrived: Arc<Mutex<BTreeMap<String, Sha1Digest>>>,
}

impl Media {
    /// Media kept in `folder`, if one is given.
    pub(crate) fn open(folder: Option<&Path>) -> Result<Self, Failure> {
        let cache = folder
            .map(DirMediaCache::new)
            .transpose()
            .map_err(|e| Failure::Invalid(format!("media cache folder: {e}")))?;
        Ok(Self {
            cache,
            ..Self::default()
        })
    }

    /// What the session is to look in and store to.
    pub(crate) fn cache(&self) -> Option<DirMediaCache> {
        self.cache.clone()
    }

    /// Takes note of a file that an event says is there.
    pub(crate) fn note(&self, event: &Event) {
        if let Event::MediaReceived { name, sha1, .. } = event {
            let mut arrived = self.arrived.lock().unwrap_or_else(PoisonError::into_inner);
            arrived.insert(name.clone(), *sha1);
        }
    }

    /// Answers a request about media.
    pub(crate) fn read(&self, request: Request) -> Answer {
        let arrived = self.arrived.lock().unwrap_or_else(PoisonError::into_inner);
        match request {
            Request::MediaNames => Ok(arrived.keys().map(String::as_str).collect()),
            Request::Media { name } => Ok(arrived.get(&name).map_or(Value::Null, |sha1| {
                let hex = sha1.iter().fold(String::new(), |mut hex, byte| {
                    // writing to a string cannot fail
                    let _ = write!(hex, "{byte:02x}");
                    hex
                });
                // the cache names each file by its hash
                let path = self.cache.as_ref().map(|c| c.dir().join(&hex));
                json!({"sha1": hex, "path": path})
            })),
            other => Err(Failure::Invalid(format!("{other:?} is not about media"))),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::time::{SystemTime, UNIX_EPOCH};

    use serde_json::{Value, json};

    use crate::Worker;
    use crate::testing::{Fake, StubAuth};
    use crate::worker::tests::{ask, joined, login};

    /// The SHA-1 of `abc`.
    const SHA1: [u8; 20] = [
        0xa9, 0x99, 0x3e, 0x36, 0x47, 0x06, 0x81, 0x6a, 0xba, 0x3e, 0x25, 0x71, 0x78, 0x50, 0xc2,
        0x6c, 0x9c, 0xd0, 0xd8, 0x9d,
    ];
    const HEX: &str = "a9993e364706816aba3e25717850c26c9cd0d89d";

    #[test]
    fn a_cached_file_is_found_by_its_name() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let folder = std::env::temp_dir().join(format!("ferris-luanti-media-{nanos}"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(HEX), b"abc").unwrap();

        let server = Fake::with_media("a.png", SHA1);
        let mut login = login(&server);
        login.media_cache = Some(folder.clone());
        let worker = Worker::login_with(login, || StubAuth).unwrap();
        let read = |request| ask(&worker, request).unwrap();

        assert_eq!(read(json!("MediaNames")), json!(["a.png"]));
        let file = read(json!({"Media": {"name": "a.png"}}));
        assert_eq!(file["sha1"], HEX);
        let path = file["path"].as_str().unwrap();
        assert_eq!(std::fs::read(path).unwrap(), b"abc");
        let none = read(json!({"Media": {"name": "b.png"}}));
        assert_eq!(none, Value::Null);
    }

    #[test]
    fn without_a_cache_a_file_has_no_path() {
        let server = Fake::start();
        let worker = joined(&server);
        assert_eq!(ask(&worker, json!("MediaNames")).unwrap(), json!([]));
    }
}
