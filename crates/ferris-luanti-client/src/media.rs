//! The server's textures and models, fetched from the bot and kept in a
//! folder, so that they are only fetched once.

use std::collections::{HashMap, HashSet};
use std::env;
use std::path::PathBuf;

use ferris_luanti::media_cache::{DirMediaCache, MediaCache, sha1_of};
use ferris_luanti::viewer::link::{MAX_WANTED, ToBot};

use crate::xray;

/// What a viewer draws with. Sounds and translations are not fetched.
const DRAWABLE: [&str; 10] = [
    "png", "jpg", "jpeg", "tga", "bmp", "obj", "b3d", "gltf", "glb", "x",
];

fn drawable(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ending)| {
        DRAWABLE
            .iter()
            .any(|known| ending.eq_ignore_ascii_case(known))
    })
}

/// Where this system keeps what can be fetched again.
pub(crate) fn usual_folder() -> PathBuf {
    let set = |name| {
        env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let base = if cfg!(windows) {
        set("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        set("HOME").map(|home| home.join("Library/Caches"))
    } else {
        set("XDG_CACHE_HOME").or_else(|| set("HOME").map(|home| home.join(".cache")))
    };
    base.unwrap_or_else(env::temp_dir)
        .join("ferris-luanti")
        .join("media")
}

/// The files of one bot's server that a viewer wants.
#[derive(Debug, Clone)]
pub(crate) struct Pictures {
    pub(crate) cache: DirMediaCache,
    /// Each name with the SHA-1 of its contents.
    pub(crate) files: HashMap<String, [u8; 20]>,
    /// The hashes asked for that have not come.
    lacking: HashSet<[u8; 20]>,
}

impl Pictures {
    pub(crate) fn new(cache: DirMediaCache, listed: Vec<(String, [u8; 20])>) -> Self {
        let files: HashMap<_, _> = listed
            .into_iter()
            .filter(|(name, _)| drawable(name))
            .collect();
        let lacking = files
            .values()
            .filter(|sha1| cache.size(sha1).is_none())
            .copied()
            .collect();
        Self {
            cache,
            files,
            lacking,
        }
    }

    /// The file of this name, if it is here. The X-ray's outline is the
    /// viewer's own.
    pub(crate) fn get(&self, name: &str) -> Option<Vec<u8>> {
        if name == xray::OUTLINE {
            return Some(xray::outline());
        }
        self.cache.get(self.files.get(name)?)
    }

    /// What to ask the bot for.
    pub(crate) fn requests(&self) -> Vec<ToBot> {
        let lacking: Vec<_> = self.lacking.iter().copied().collect();
        lacking
            .chunks(MAX_WANTED)
            .map(|chunk| ToBot::Want(chunk.to_vec()))
            .collect()
    }

    /// Keeps a file that came, if it was asked for and is what was asked.
    /// Whether it was.
    pub(crate) fn keep(&mut self, sha1: [u8; 20], data: &[u8]) -> bool {
        let kept = sha1_of(data) == sha1 && self.lacking.remove(&sha1);
        if kept {
            self.cache.put(&sha1, data);
        }
        kept
    }

    /// How many of the files are here, and how many there are.
    pub(crate) fn count(&self) -> (usize, usize) {
        let here = self
            .files
            .values()
            .filter(|sha1| !self.lacking.contains(*sha1))
            .count();
        (here, self.files.len())
    }
}
