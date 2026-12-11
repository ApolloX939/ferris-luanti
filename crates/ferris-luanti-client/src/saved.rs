//! The options kept from one run to the next, in a small text file. Whether
//! X-ray is on is not one of them: it is off at every start.

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use ferris_luanti::screenshot::{Light, View};

use crate::keys::Keys;
use crate::xray::XRay;

/// The options kept.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Saved {
    pub(crate) view: View,
    pub(crate) light: Light,
    pub(crate) xray: XRay,
    pub(crate) keys: Keys,
}

impl Saved {
    /// What the file holds. A file that is not there, or a line that says
    /// nothing known, leaves the usual choice.
    pub(crate) fn read(file: &Path) -> Self {
        let mut saved = Self::default();
        let text = fs::read_to_string(file).unwrap_or_default();
        for line in text.lines() {
            match line.split_once('=') {
                Some(("view", "third")) => saved.view = View::ThirdPerson,
                Some(("light", "full")) => saved.light = Light::Full,
                Some(("xray_node", name)) => {
                    saved.xray.nodes.insert(name.to_string());
                }
                Some((word, name)) => {
                    if let Some(word) = word.strip_prefix("key.") {
                        saved.keys.read(word, name);
                    }
                }
                None => {}
            }
        }
        saved
    }

    pub(crate) fn write(&self, file: &Path) -> io::Result<()> {
        let view = match self.view {
            View::FirstPerson => "first",
            View::ThirdPerson => "third",
        };
        let light = match self.light {
            Light::Server => "server",
            Light::Full => "full",
        };
        let mut text = format!("view={view}\nlight={light}\n");
        // a name with a line break in it could not be read back
        for name in self.xray.nodes.iter().filter(|name| !name.contains('\n')) {
            text.push_str(&format!("xray_node={name}\n"));
        }
        text.push_str(&self.keys.lines());
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        fs::write(file, text)
    }
}

/// Where this system keeps a program's settings, if it says.
pub(crate) fn usual_file() -> Option<PathBuf> {
    let set = |name| {
        env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let base = if cfg!(windows) {
        set("APPDATA")
    } else if cfg!(target_os = "macos") {
        set("HOME").map(|home| home.join("Library/Application Support"))
    } else {
        set("XDG_CONFIG_HOME").or_else(|| set("HOME").map(|home| home.join(".config")))
    };
    Some(base?.join("ferris-luanti").join("viewer.txt"))
}
