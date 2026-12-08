//! How to join.

use std::fmt;
use std::path::PathBuf;

use ferris_luanti::Config;
use ferris_luanti::reconnect::Reconnect;
use serde::Deserialize;

/// How to join a server.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct Login {
    /// The server's `host:port`.
    pub server: String,
    /// The account's password; it is registered if the name is free (see
    /// [`Config::intent`]).
    pub password: String,
    /// The session's settings.
    pub config: Config,
    /// Whether and how to come back when the connection is lost.
    #[serde(default)]
    pub reconnect: Option<Reconnect>,
    /// Long-term memory: where to keep what the client sees. None keeps
    /// nothing.
    #[serde(default)]
    pub memory: Option<MemorySettings>,
    /// A folder to keep the server's media files in, so that they are only
    /// downloaded once. Several clients may share one.
    #[serde(default)]
    pub media_cache: Option<PathBuf>,
    /// Whether the `BlocksForgotten` event carries the blocks' contents, not
    /// only their positions.
    #[serde(default)]
    pub forgotten_block_contents: bool,
}

impl Login {
    /// A login with everything else as the default has it.
    pub fn new(server: impl Into<String>, password: impl Into<String>, config: Config) -> Self {
        Self {
            server: server.into(),
            password: password.into(),
            config,
            reconnect: None,
            memory: None,
            media_cache: None,
            forgotten_block_contents: false,
        }
    }
}

impl fmt::Debug for Login {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Login")
            .field("server", &self.server)
            .field("config", &self.config)
            .field("reconnect", &self.reconnect)
            .field("memory", &self.memory)
            .field("media_cache", &self.media_cache)
            .field("forgotten_block_contents", &self.forgotten_block_contents)
            .finish_non_exhaustive()
    }
}

/// Where long-term memory is kept. See
/// [`Memory`](ferris_luanti::storage::memory::Memory).
#[derive(Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct MemorySettings {
    /// `sqlite:PATH`, for a file, or a `postgres://` URL.
    pub url: String,
    /// What to call the server: what is remembered is kept under this name.
    pub name: String,
    /// The seconds a changed block waits before it is saved, 15 unless set.
    #[serde(default)]
    pub save_changes_every: Option<f64>,
}

impl MemorySettings {
    /// Memory kept at `url` for the server called `name`.
    pub fn new(url: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            name: name.into(),
            save_changes_every: None,
        }
    }
}

impl fmt::Debug for MemorySettings {
    // the URL may hold a password, so it is left out
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemorySettings")
            .field("name", &self.name)
            .field("save_changes_every", &self.save_changes_every)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn a_login_needs_only_where_who_and_the_password() {
        let login: Login = serde_json::from_str(
            r#"{"server": "host:30000", "password": "hunter2",
                "config": {"player_name": "bot"}}"#,
        )
        .unwrap();
        assert_eq!(login.config.player_name, "bot");
        assert!(login.reconnect.is_none() && !login.forgotten_block_contents);
        // a password is not for logs
        assert!(!format!("{login:?}").contains("hunter2"));
        let typo = serde_json::from_str::<Login>(r#"{"sever": "x"}"#);
        assert!(typo.unwrap_err().to_string().contains("sever"));
    }
}
