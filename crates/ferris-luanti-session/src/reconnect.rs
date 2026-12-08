//! Automatic reconnecting: what ends of a connection are worth another try,
//! and how many.
//!
//! It is off unless asked for: set the flags of a [`Reconnect`] and hand it to
//! [`Client::set_reconnect`](crate::client::Client::set_reconnect). This module
//! only decides; the client does the waiting and the connecting.
//!
//! A ban is never retried. Luanti has no code for one, so it is known by the
//! text: Luanti's own IP ban (`Server::denyIfBanned`, verified against
//! 5.18.0), the messages of the `xban2` mod (its `init.lua`), and any
//! [`Reconnect::ban_phrases`].

use std::time::Duration;

use ferris_luanti_proto::message::DenyReason;

/// How many reconnect attempts are made unless [`Reconnect::attempts`] says
/// otherwise.
pub const DEFAULT_ATTEMPTS: u32 = 3;

/// How long to wait before each attempt unless [`Reconnect::delay`] says
/// otherwise.
pub const DEFAULT_DELAY: Duration = Duration::from_secs(5);

/// How a ban reads: Luanti's IP ban, then `xban2` at the join and when it
/// kicks a player who is online.
const BAN_PREFIXES: [&str; 3] = ["Your IP is banned.", "Banned: ", "Kicked: Banned: "];

/// Which ends of a connection to reconnect after. Everything is off by
/// default.
///
/// The count of attempts starts over each time the client gets all the way in
/// again. While reconnecting, an attempt that cannot reach the server counts
/// as one and the next follows, whichever flag started it. A refusal retries
/// only if a flag below covers it.
///
/// A server that still holds the old session refuses with "already
/// connected". With any flag on, that is retried without using up an attempt,
/// but only once: two in a row end it.
///
/// A wrong password, a bad name, a wrong version, a ban and a protocol error
/// are never retried.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default, deny_unknown_fields))]
pub struct Reconnect {
    /// The server asked the client to reconnect (the `reconnect` flag of a
    /// denial or kick).
    pub server_request: bool,
    /// The server stopped answering, or the join stalled.
    pub timed_out: bool,
    /// The connection closed, or the socket failed, with no reason given.
    pub unexplained: bool,
    /// The server shut down.
    pub shutdown: bool,
    /// The server crashed.
    pub crash: bool,
    /// The client was refused or kicked with a message of the server's own
    /// (which covers what mods do).
    pub kicked: bool,
    /// The server had no room.
    pub server_full: bool,
    /// How many times to try again. 0 turns reconnecting off.
    pub attempts: u32,
    /// How long to wait before each try.
    #[cfg_attr(feature = "serde", serde(with = "crate::seconds"))]
    pub delay: Duration,
    /// More text that marks a refusal as a ban, matched anywhere in the
    /// server's message, for ban mods other than `xban2`.
    pub ban_phrases: Vec<String>,
}

impl Default for Reconnect {
    fn default() -> Self {
        Self::new()
    }
}

impl Reconnect {
    /// Every flag off, [`DEFAULT_ATTEMPTS`] attempts, [`DEFAULT_DELAY`] apart.
    pub fn new() -> Self {
        Self {
            server_request: false,
            timed_out: false,
            unexplained: false,
            shutdown: false,
            crash: false,
            kicked: false,
            server_full: false,
            attempts: DEFAULT_ATTEMPTS,
            delay: DEFAULT_DELAY,
            ban_phrases: Vec::new(),
        }
    }
}

impl Reconnect {
    /// Whether any flag is on.
    fn any(&self) -> bool {
        self.server_request
            || self.timed_out
            || self.unexplained
            || self.shutdown
            || self.crash
            || self.kicked
            || self.server_full
    }

    fn is_ban(&self, message: &str) -> bool {
        BAN_PREFIXES.iter().any(|p| message.starts_with(p))
            || self
                .ban_phrases
                .iter()
                .any(|p| !p.is_empty() && message.contains(p.as_str()))
    }

    /// What `end` counts as, if it is to be retried at all.
    fn cause(&self, end: End<'_>, retrying: bool) -> Option<ReconnectCause> {
        use ReconnectCause as Cause;
        let (reason, custom_reason, reconnect) = match end {
            // once reconnecting, not reaching the server is a failed attempt
            End::TimedOut => return (self.timed_out || retrying).then_some(Cause::TimedOut),
            End::Unexplained => {
                return (self.unexplained || retrying).then_some(Cause::Unexplained);
            }
            End::Denied {
                reason,
                custom_reason,
                reconnect,
            } => (reason, custom_reason, reconnect),
        };
        match reason {
            DenyReason::WrongPassword
            | DenyReason::UnexpectedData
            | DenyReason::Singleplayer
            | DenyReason::WrongVersion
            | DenyReason::WrongCharsInName
            | DenyReason::WrongName
            | DenyReason::EmptyPassword => return None,
            DenyReason::CustomString if self.is_ban(custom_reason) => return None,
            DenyReason::AlreadyConnected if self.any() => return Some(Cause::AlreadyConnected),
            _ => {}
        }
        [
            (reconnect && self.server_request, Cause::ServerRequest),
            (
                reason == DenyReason::Shutdown && self.shutdown,
                Cause::Shutdown,
            ),
            (reason == DenyReason::Crash && self.crash, Cause::Crash),
            (
                reason == DenyReason::CustomString && self.kicked,
                Cause::Kicked,
            ),
            (
                reason == DenyReason::TooManyUsers && self.server_full,
                Cause::ServerFull,
            ),
        ]
        .into_iter()
        .find_map(|(applies, cause)| applies.then_some(cause))
    }
}

/// Why the client is reconnecting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ReconnectCause {
    /// [`Reconnect::server_request`].
    ServerRequest,
    /// [`Reconnect::timed_out`].
    TimedOut,
    /// [`Reconnect::unexplained`].
    Unexplained,
    /// [`Reconnect::shutdown`].
    Shutdown,
    /// [`Reconnect::crash`].
    Crash,
    /// [`Reconnect::kicked`].
    Kicked,
    /// [`Reconnect::server_full`].
    ServerFull,
    /// The server still holds an earlier session of this player.
    AlreadyConnected,
}

/// How a connection ended.
#[derive(Debug, Clone, Copy)]
pub(crate) enum End<'a> {
    Denied {
        reason: DenyReason,
        custom_reason: &'a str,
        reconnect: bool,
    },
    TimedOut,
    Unexplained,
}

/// What has been tried since the client was last all the way in.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Tries {
    used: u32,
    already_connected: bool,
}

impl Tries {
    /// The client is all the way in: start the count over.
    pub(crate) fn succeeded(&mut self) {
        *self = Self::default();
    }

    /// Whether reconnecting is under way.
    pub(crate) fn retrying(&self) -> bool {
        self.used > 0 || self.already_connected
    }

    /// Whether to try again after `end`. `Some` is the cause and the number
    /// of the attempt to make.
    pub(crate) fn next(
        &mut self,
        policy: &Reconnect,
        end: End<'_>,
    ) -> Option<(ReconnectCause, u32)> {
        if policy.attempts == 0 {
            return None;
        }
        let cause = policy.cause(end, self.retrying())?;
        if cause == ReconnectCause::AlreadyConnected {
            // free once: it does not use up an attempt
            if self.already_connected {
                return None;
            }
            self.already_connected = true;
            return Some((cause, self.used.max(1)));
        }
        if self.used >= policy.attempts {
            return None;
        }
        self.already_connected = false;
        self.used += 1;
        Some((cause, self.used))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ReconnectCause as Cause;

    fn all() -> Reconnect {
        Reconnect {
            server_request: true,
            timed_out: true,
            unexplained: true,
            shutdown: true,
            crash: true,
            kicked: true,
            server_full: true,
            ..Reconnect::new()
        }
    }

    fn denied(reason: DenyReason, custom_reason: &str, reconnect: bool) -> End<'_> {
        End::Denied {
            reason,
            custom_reason,
            reconnect,
        }
    }

    /// What the first try after `end` would be.
    fn first(policy: &Reconnect, end: End<'_>) -> Option<Cause> {
        Tries::default().next(policy, end).map(|(cause, _)| cause)
    }

    #[test]
    fn nothing_is_retried_by_default() {
        let policy = Reconnect::default();
        assert_eq!((policy.attempts, policy.delay), (3, Duration::from_secs(5)));
        for end in [
            denied(DenyReason::Shutdown, "", true),
            denied(DenyReason::Crash, "", false),
            denied(DenyReason::CustomString, "Kicked.", false),
            denied(DenyReason::TooManyUsers, "", false),
            denied(DenyReason::AlreadyConnected, "", false),
            End::TimedOut,
            End::Unexplained,
        ] {
            assert_eq!(first(&policy, end), None, "{end:?}");
        }
    }

    #[test]
    fn each_flag_covers_its_own_end_and_no_other() {
        let ends = [
            (
                denied(DenyReason::ServerFail, "", true),
                Cause::ServerRequest,
            ),
            (End::TimedOut, Cause::TimedOut),
            (End::Unexplained, Cause::Unexplained),
            (denied(DenyReason::Shutdown, "", false), Cause::Shutdown),
            (denied(DenyReason::Crash, "", false), Cause::Crash),
            (
                denied(DenyReason::CustomString, "Kicked.", false),
                Cause::Kicked,
            ),
            (
                denied(DenyReason::TooManyUsers, "", false),
                Cause::ServerFull,
            ),
        ];
        let flags: [fn(&mut Reconnect); 7] = [
            |r| r.server_request = true,
            |r| r.timed_out = true,
            |r| r.unexplained = true,
            |r| r.shutdown = true,
            |r| r.crash = true,
            |r| r.kicked = true,
            |r| r.server_full = true,
        ];
        for (i, set) in flags.iter().enumerate() {
            let mut policy = Reconnect::new();
            set(&mut policy);
            for (j, (end, cause)) in ends.iter().enumerate() {
                let expected = (i == j).then_some(*cause);
                assert_eq!(first(&policy, *end), expected, "flag {i}, {end:?}");
            }
        }
    }

    #[test]
    fn what_cannot_succeed_is_never_retried() {
        for reason in [
            DenyReason::WrongPassword,
            DenyReason::UnexpectedData,
            DenyReason::Singleplayer,
            DenyReason::WrongVersion,
            DenyReason::WrongCharsInName,
            DenyReason::WrongName,
            DenyReason::EmptyPassword,
        ] {
            // not even when the server asks for it
            assert_eq!(first(&all(), denied(reason, "", true)), None, "{reason:?}");
        }
    }

    #[test]
    fn a_ban_is_never_retried() {
        let mut policy = all();
        policy.ban_phrases = vec!["is not welcome".into(), String::new()];
        for text in [
            "Your IP is banned. Banned name was bot",
            "Banned: Expires: the end of time, Reason: spam",
            "Kicked: Banned: Reason: spam",
            "Sorry, bot is not welcome here",
        ] {
            for reconnect in [false, true] {
                let end = denied(DenyReason::CustomString, text, reconnect);
                assert_eq!(first(&policy, end), None, "{text}");
            }
        }
        // an ordinary kick that only mentions banning, and an empty phrase
        let end = denied(DenyReason::CustomString, "Kicked: stop or be banned", false);
        assert_eq!(first(&policy, end), Some(Cause::Kicked));
    }

    #[test]
    fn attempts_run_out_and_start_over_after_success() {
        let mut policy = all();
        policy.attempts = 2;
        let mut tries = Tries::default();
        assert!(!tries.retrying());
        assert_eq!(
            tries.next(&policy, End::TimedOut),
            Some((Cause::TimedOut, 1))
        );
        assert!(tries.retrying());
        assert_eq!(
            tries.next(&policy, End::TimedOut),
            Some((Cause::TimedOut, 2))
        );
        assert_eq!(tries.next(&policy, End::TimedOut), None);
        tries.succeeded();
        assert!(!tries.retrying());
        assert_eq!(
            tries.next(&policy, End::TimedOut),
            Some((Cause::TimedOut, 1))
        );
        policy.attempts = 0;
        assert_eq!(first(&policy, End::TimedOut), None);
        let in_use = denied(DenyReason::AlreadyConnected, "", false);
        assert_eq!(first(&policy, in_use), None);
    }

    #[test]
    fn not_reaching_the_server_while_reconnecting_uses_the_next_attempt() {
        let mut policy = Reconnect::new();
        policy.server_request = true;
        let mut tries = Tries::default();
        let asked = denied(DenyReason::Shutdown, "", true);
        assert_eq!(tries.next(&policy, asked), Some((Cause::ServerRequest, 1)));
        // the server is still down: neither of these flags is on
        assert_eq!(
            tries.next(&policy, End::TimedOut),
            Some((Cause::TimedOut, 2))
        );
        assert_eq!(
            tries.next(&policy, End::Unexplained),
            Some((Cause::Unexplained, 3))
        );
        assert_eq!(tries.next(&policy, End::TimedOut), None);
        // but a refusal still needs a flag
        tries.succeeded();
        tries.next(&policy, asked);
        let kick = denied(DenyReason::CustomString, "Kicked.", false);
        assert_eq!(tries.next(&policy, kick), None);
    }

    #[test]
    fn already_connected_is_free_once_and_two_in_a_row_stop() {
        let mut policy = Reconnect::new();
        policy.timed_out = true;
        let in_use = denied(DenyReason::AlreadyConnected, "", false);

        // on a first join, with nothing used yet
        let mut tries = Tries::default();
        assert_eq!(
            tries.next(&policy, in_use),
            Some((Cause::AlreadyConnected, 1))
        );
        assert!(tries.retrying());
        assert_eq!(tries.next(&policy, in_use), None);

        // while reconnecting it does not use up an attempt, even the last
        let mut tries = Tries::default();
        for attempt in 1..=3 {
            assert_eq!(
                tries.next(&policy, End::TimedOut),
                Some((Cause::TimedOut, attempt))
            );
        }
        assert_eq!(
            tries.next(&policy, in_use),
            Some((Cause::AlreadyConnected, 3))
        );
        assert_eq!(tries.next(&policy, in_use), None);

        // another failure in between makes the next one free again
        let mut tries = Tries::default();
        tries.next(&policy, End::TimedOut);
        assert_eq!(
            tries.next(&policy, in_use),
            Some((Cause::AlreadyConnected, 1))
        );
        assert_eq!(
            tries.next(&policy, End::TimedOut),
            Some((Cause::TimedOut, 2))
        );
        assert_eq!(
            tries.next(&policy, in_use),
            Some((Cause::AlreadyConnected, 2))
        );
    }
}
