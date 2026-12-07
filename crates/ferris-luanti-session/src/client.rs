//! A [`Client`] joins a [`Session`] to a [`UdpTransport`].
//!
//! The session decides what to say; the transport moves the bytes. `Client`
//! is the glue: it feeds each received payload to
//! [`Session::handle_payload`], sends each [`Outgoing`](crate::session::Outgoing)
//! with its channel and reliability, and runs the session's timers.
//!
//! ```no_run
//! # async fn demo() -> Result<(), Box<dyn std::error::Error>> {
//! use ferris_luanti_session::client::Client;
//! use ferris_luanti_session::session::{Config, Event};
//! use ferris_luanti_session::srp::SrpLogin;
//!
//! let mut client =
//!     Client::connect("127.0.0.1:30000", Config::new("alice"), SrpLogin::new("secret")).await?;
//! while let Some(event) = client.next_event().await? {
//!     if let Event::Authenticated { map_seed, .. } = event {
//!         println!("logged in, seed {map_seed}");
//!         break;
//!     }
//! }
//! client.disconnect().await?;
//! # Ok(())
//! # }
//! ```

use std::collections::VecDeque;
use std::fmt;

pub mod build;
pub mod pickup;

use ferris_luanti_proto::formspec::Submission;
use ferris_luanti_proto::message::DenyReason;
use tokio::net::ToSocketAddrs;
use tokio::time::{Instant, sleep_until, timeout_at};

use crate::command::{
    CommandInfo, CommandReply, HELP_FORMNAME, HelpError, ReplyTiming, help_description,
    help_entries, reply_line,
};
use crate::hostility::Hostility;
use crate::http_media::{self, Msg};
use crate::mods::ModError;
use crate::mods::armor::Armor;
use crate::mods::i3::I3;
use crate::mods::sbz_ui::SbzUi;
use crate::mods::unified_inventory::UnifiedInventory;
use crate::net::{TransportError, UdpTransport};
use crate::reconnect::{End, Reconnect, Tries};
use crate::session::{
    AuthProvider, ChatError, Config, DigError, Event, InteractError, RemoteMediaJob, Session,
    SessionError, State,
};
use crate::transport::connection::{CloseReason, State as ConnState};

/// Errors from [`Client`].
#[derive(Debug)]
#[non_exhaustive]
pub enum ClientError {
    /// The socket or connection failed.
    Transport(TransportError),
    /// The handshake failed, for example on a bad password exchange or an
    /// unsupported server.
    Session(SessionError),
    /// The connection closed before the join finished and without a denial,
    /// for example because the server kicked the client or went silent.
    ClosedDuringJoin(CloseReason),
    /// A chat message or command was not accepted for sending.
    Chat(ChatError),
    /// An interaction was not accepted for sending.
    Interact(InteractError),
    /// A dig could not be started.
    Dig(DigError),
    /// The server refused the login ([`Event::Denied`]).
    Denied {
        /// Why.
        reason: ferris_luanti_proto::message::DenyReason,
        /// Extra text, mainly for a custom reason.
        custom_reason: String,
    },
    /// The connection ended before the join finished, with no denial.
    Closed,
    /// The command list could not be read.
    Help(HelpError),
    /// A mod's form could not be used.
    Mod(ModError),
    /// Building, or walking to build, stopped. See [`build`].
    Build(build::BuildError),
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport(e) => e.fmt(f),
            Self::Session(e) => write!(f, "session error: {e}"),
            Self::Chat(e) => write!(f, "cannot send chat: {e}"),
            Self::Interact(e) => write!(f, "cannot interact: {e}"),
            Self::Dig(e) => write!(f, "cannot dig: {e}"),
            Self::Denied {
                reason,
                custom_reason,
            } => write!(
                f,
                "the server refused the login: {reason:?} {custom_reason}"
            ),
            Self::Closed => write!(f, "the connection ended before the join finished"),
            Self::Help(e) => write!(f, "cannot list commands: {e}"),
            Self::Mod(e) => write!(f, "cannot use the mod: {e}"),
            Self::Build(e) => write!(f, "cannot build: {e}"),
            Self::ClosedDuringJoin(reason) => {
                write!(f, "connection closed before the join finished: {reason:?}")
            }
        }
    }
}

impl std::error::Error for ClientError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Transport(e) => Some(e),
            Self::Session(e) => Some(e),
            Self::ClosedDuringJoin(_) => None,
            Self::Chat(e) => Some(e),
            Self::Interact(e) => Some(e),
            Self::Dig(e) => Some(e),
            Self::Help(e) => Some(e),
            Self::Mod(e) => Some(e),
            Self::Build(e) => Some(e),
            Self::Denied { .. } | Self::Closed => None,
        }
    }
}

impl From<TransportError> for ClientError {
    fn from(e: TransportError) -> Self {
        Self::Transport(e)
    }
}

impl From<ChatError> for ClientError {
    fn from(e: ChatError) -> Self {
        Self::Chat(e)
    }
}

impl From<InteractError> for ClientError {
    fn from(e: InteractError) -> Self {
        Self::Interact(e)
    }
}

impl From<ModError> for ClientError {
    fn from(e: ModError) -> Self {
        Self::Mod(e)
    }
}

impl From<HelpError> for ClientError {
    fn from(e: HelpError) -> Self {
        Self::Help(e)
    }
}

impl From<DigError> for ClientError {
    fn from(e: DigError) -> Self {
        Self::Dig(e)
    }
}

impl From<SessionError> for ClientError {
    fn from(e: SessionError) -> Self {
        Self::Session(e)
    }
}

/// A connection to one server: transport plus handshake [`Session`].
#[derive(Debug)]
pub struct Client<A> {
    transport: UdpTransport,
    session: Session<A>,
    start: Instant,
    /// Set once a fatal error has been returned and the link closed.
    closed: bool,
    /// The running remote (HTTP) media download, if any.
    http: Option<http_media::Handle>,
    /// Set by [`Client::set_reconnect`], until it gives up.
    retry: Option<Retry<A>>,
    /// Events read while collecting a command's answers, for
    /// [`Client::next_event`] to return first.
    held: VecDeque<Event>,
    /// Set by [`Client::set_observer`].
    observer: Option<Observer<A>>,
}

type Observing<A> = dyn FnMut(&Session<A>, &Event) + Send;

/// Called with each event as it is read from the connection.
struct Observer<A>(Box<Observing<A>>);

impl<A> fmt::Debug for Observer<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Observer")
    }
}

/// What reconnecting needs to keep.
struct Retry<A> {
    policy: Reconnect,
    auth: Box<dyn FnMut() -> A + Send>,
    tries: Tries,
    /// The denial that is ending the connection: reason, text, `reconnect`.
    denial: Option<(DenyReason, String, bool)>,
    /// An [`Event::Reconnecting`] not returned yet.
    announce: Option<Event>,
    /// When to connect again, if the connection is gone.
    due: Option<Instant>,
}

impl<A> fmt::Debug for Retry<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Retry")
            .field("policy", &self.policy)
            .field("tries", &self.tries)
            .field("due", &self.due)
            .finish_non_exhaustive()
    }
}

impl Client<crate::srp::SrpLogin> {
    /// Connects to `server` as `name` with a password and waits until the
    /// join is complete: the shortest way to a client that is ready to use.
    /// An account that does not exist is registered (see
    /// [`AuthIntent`](crate::session::AuthIntent) in [`Config`] to
    /// change that, and [`Client::connect`] to use your own [`Config`]).
    ///
    /// ```no_run
    /// # async fn demo() -> Result<(), Box<dyn std::error::Error>> {
    /// use ferris_luanti_session::client::Client;
    ///
    /// let mut bot = Client::login("127.0.0.1:30000", "alice", "secret").await?;
    /// bot.send_chat("hello").await?;
    /// bot.disconnect().await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn login(
        server: impl ToSocketAddrs,
        name: &str,
        password: impl Into<Vec<u8>>,
    ) -> Result<Self, ClientError> {
        let mut client = Self::connect(
            server,
            Config::new(name),
            crate::srp::SrpLogin::new(password),
        )
        .await?;
        client.wait_ready().await?;
        Ok(client)
    }
}

impl<A: AuthProvider> Client<A> {
    /// Reads events until the join is complete ([`Event::Ready`]), then
    /// returns. The state those events described is in [`session`](Self::session)
    /// as usual; the events themselves are dropped, so read events yourself
    /// ([`next_event`](Self::next_event)) if you want them. A denial is
    /// [`ClientError::Denied`], and a connection that ends first is
    /// [`ClientError::Closed`]. A denial or failure that
    /// [`set_reconnect`](Self::set_reconnect) covers is waited out instead.
    pub async fn wait_ready(&mut self) -> Result<(), ClientError> {
        loop {
            match self.next_event().await? {
                Some(Event::Ready) => return Ok(()),
                Some(Event::Denied {
                    reason,
                    custom_reason,
                    ..
                }) if !self.will_retry_denial() => {
                    return Err(ClientError::Denied {
                        reason,
                        custom_reason,
                    });
                }
                Some(_) => {}
                None => return Err(ClientError::Closed),
            }
        }
    }

    /// Connects to `server` and starts the join handshake.
    pub async fn connect(
        server: impl ToSocketAddrs,
        config: Config,
        auth: A,
    ) -> Result<Self, ClientError> {
        let start = Instant::now();
        let transport = UdpTransport::connect(server).await?;
        Ok(Self::with_transport(transport, config, auth, start)?)
    }

    /// Builds a client over an already-connected transport. `start` is the
    /// instant the session's clock counts from.
    pub fn with_transport(
        transport: UdpTransport,
        config: Config,
        auth: A,
        start: Instant,
    ) -> Result<Self, SessionError> {
        let session = Session::new(config, auth, start.elapsed())?;
        Ok(Self {
            transport,
            session,
            start,
            closed: false,
            http: None,
            retry: None,
            held: VecDeque::new(),
            observer: None,
        })
    }

    /// Reconnects by itself when the connection ends in a way `policy`
    /// covers, to the same server with the same [`Config`]. `auth` is called
    /// for each try, as an [`AuthProvider`] serves one login:
    ///
    /// ```no_run
    /// # async fn demo() -> Result<(), Box<dyn std::error::Error>> {
    /// use ferris_luanti_session::client::Client;
    /// use ferris_luanti_session::reconnect::Reconnect;
    /// use ferris_luanti_session::session::Config;
    /// use ferris_luanti_session::srp::SrpLogin;
    ///
    /// let mut policy = Reconnect::new();
    /// policy.timed_out = true;
    /// let config = Config::new("alice");
    /// let mut bot = Client::connect("127.0.0.1:30000", config, SrpLogin::new("secret")).await?;
    /// bot.set_reconnect(policy, || SrpLogin::new("secret"));
    /// bot.wait_ready().await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// Set it before reading events, so that the first join is covered. It all
    /// happens inside [`next_event`](Self::next_event): each try is announced
    /// with [`Event::Reconnecting`]. Between tries the session takes no
    /// actions, and chat still queued is dropped. When the client gives up
    /// after having tried, the last failure is returned as an error, a denial
    /// as [`ClientError::Denied`].
    pub fn set_reconnect(&mut self, policy: Reconnect, auth: impl FnMut() -> A + Send + 'static) {
        self.retry = Some(Retry {
            policy,
            auth: Box::new(auth),
            tries: Tries::default(),
            denial: None,
            announce: None,
            due: None,
        });
    }

    /// Whether the denial just returned is going to be followed by a try.
    fn will_retry_denial(&self) -> bool {
        self.retry.as_ref().is_some_and(|retry| {
            retry
                .denial
                .as_ref()
                .is_some_and(|(reason, custom_reason, reconnect)| {
                    let mut tries = retry.tries;
                    let end = End::Denied {
                        reason: *reason,
                        custom_reason,
                        reconnect: *reconnect,
                    };
                    tries.next(&retry.policy, end).is_some()
                })
        })
    }

    /// Takes note of how a connection is going and, if it has ended in a way
    /// worth another try, arranges one.
    ///
    /// Returns what [`next_event`](Self::next_event) is to return, or `None`
    /// if a try has been arranged.
    fn watch(
        &mut self,
        outcome: Result<Option<Event>, ClientError>,
    ) -> Option<Result<Option<Event>, ClientError>> {
        let Some(retry) = self.retry.as_mut() else {
            return Some(outcome);
        };
        match &outcome {
            Ok(Some(Event::Ready)) => retry.tries.succeeded(),
            Ok(Some(Event::Denied {
                reason,
                custom_reason,
                reconnect,
            })) => retry.denial = Some((*reason, custom_reason.clone(), *reconnect)),
            Ok(Some(_)) => {}
            _ => return self.ended(outcome),
        }
        Some(outcome)
    }

    /// The connection is over with `outcome`. See [`watch`](Self::watch).
    fn ended(
        &mut self,
        outcome: Result<Option<Event>, ClientError>,
    ) -> Option<Result<Option<Event>, ClientError>> {
        let closed = match self.transport.connection().state() {
            ConnState::Closed(CloseReason::TimedOut) => Some(End::TimedOut),
            ConnState::Closed(CloseReason::Remote) => Some(End::Unexplained),
            _ => None,
        };
        let stalled = matches!(self.session.error(), Some(SessionError::JoinTimedOut(_)));
        let Some(retry) = self.retry.as_mut() else {
            return Some(outcome);
        };
        let denial = retry.denial.take();
        let end = match (&denial, &outcome) {
            (Some((reason, custom_reason, reconnect)), _) => Some(End::Denied {
                reason: *reason,
                custom_reason,
                reconnect: *reconnect,
            }),
            _ if stalled => Some(End::TimedOut),
            // any other session error is a protocol error: never retried
            (None, Err(ClientError::Session(_))) => None,
            (None, Err(ClientError::Transport(TransportError::Io(_)))) => {
                closed.or(Some(End::Unexplained))
            }
            (None, _) => closed,
        };
        let tried = retry.tries.retrying();
        let planned = end.and_then(|end| retry.tries.next(&retry.policy, end));
        let Some((cause, attempt)) = planned else {
            // a socket error that did not end the connection changes nothing
            let passing = closed.is_none()
                && retry.due.is_none()
                && matches!(outcome, Err(ClientError::Transport(_)));
            if !passing {
                self.retry = None;
            }
            return Some(match (denial, outcome) {
                (Some((reason, custom_reason, _)), Ok(_)) if tried => Err(ClientError::Denied {
                    reason,
                    custom_reason,
                }),
                (_, outcome) => outcome,
            });
        };
        retry.announce = Some(Event::Reconnecting {
            cause,
            attempt,
            attempts: retry.policy.attempts,
            delay: retry.policy.delay,
        });
        retry.due = Some(Instant::now() + retry.policy.delay);
        self.session.connection_lost();
        self.http = None;
        self.closed = false;
        None
    }

    /// Opens a new connection to the same server and starts a new session.
    async fn rejoin(&mut self) -> Result<(), ClientError> {
        let server = self.transport.peer_addr().map_err(TransportError::Io)?;
        let start = Instant::now();
        let transport = UdpTransport::connect(server).await?;
        // nothing is awaited from here on, so a dropped call loses nothing
        let config = self.session.config().clone();
        if let Some(retry) = self.retry.as_mut() {
            let mut session = Session::new(config, (retry.auth)(), start.elapsed())?;
            // what was learned about attackers is still true
            session.hostility = std::mem::take(&mut self.session.hostility);
            self.session = session;
            self.transport = transport;
            self.start = start;
            retry.due = None;
        }
        Ok(())
    }

    /// The handshake session.
    pub fn session(&self) -> &Session<A> {
        &self.session
    }

    /// To say what is known about which entities attack, or restore what was
    /// saved. It is kept across reconnects. See [`Session::hostility`].
    pub fn hostility_mut(&mut self) -> &mut Hostility {
        self.session.hostility_mut()
    }

    /// The transport.
    pub fn transport(&self) -> &UdpTransport {
        &self.transport
    }

    /// Closes the link after a fatal error and returns the error to report.
    async fn fatal(&mut self, error: SessionError) -> ClientError {
        self.closed = true;
        self.http = None;
        // best effort: the error is what matters
        let _ = self.transport.disconnect().await;
        error.into()
    }

    /// Starts the remote media download the session asked for, or tells the
    /// session at once that there will be none.
    fn start_remote_media(&mut self, job: RemoteMediaJob) -> Result<(), SessionError> {
        let referer = match self.transport.peer_addr() {
            Ok(addr) => format!("minetest://{addr}"),
            Err(_) => "minetest://".to_string(),
        };
        match http_media::spawn(job, referer) {
            Some(handle) => {
                self.http = Some(handle);
                Ok(())
            }
            None => self.session.remote_media_finished(),
        }
    }

    /// Handles one report from the remote media download.
    fn on_remote_media(&mut self, msg: Option<Msg>) -> Result<(), SessionError> {
        match msg {
            Some(Msg::File { name, data }) => {
                self.session.remote_media_fetched(&name, data)?;
                Ok(())
            }
            // finished, or the downloader died: either way fall back to the
            // Luanti protocol for whatever is missing
            Some(Msg::Done) | None => {
                self.http = None;
                self.session.remote_media_finished()
            }
        }
    }

    /// Sends everything the session has queued.
    async fn send_pending(&mut self) -> Result<(), TransportError> {
        while let Some(out) = self.session.poll_send() {
            self.transport
                .send(out.channel, &out.payload, out.reliable)
                .await?;
        }
        Ok(())
    }

    /// Runs the connection until the next [`Event`].
    ///
    /// Returns `Ok(None)` once there is nothing more to come: the server
    /// denied access (after the [`Event::Denied`] has been returned) or the
    /// connection closed. A handshake failure is returned once as
    /// [`ClientError::Session`], then `Ok(None)`.
    ///
    /// A connection that closes before the join finishes (and without a
    /// denial) is [`ClientError::ClosedDuringJoin`].
    ///
    /// A join that makes no progress for [`Config::join_timeout`] also fails,
    /// with [`SessionError::JoinTimedOut`], so a stalled server cannot hang
    /// the caller.
    ///
    /// A payload the session cannot decode or process is fatal: the error is
    /// returned, a disconnect is sent, and the stream ends. Luanti's own
    /// client rethrows such errors and stops (`Client::ReceiveAll`) rather
    /// than carrying on with a half-loaded world. Only datagrams that fail at
    /// the transport layer are skipped, as UDP can deliver junk.
    ///
    /// With [`set_reconnect`](Self::set_reconnect), a connection that ends in
    /// a way it covers does not end the stream: [`Event::Reconnecting`] comes
    /// instead, and the next call waits and connects again.
    ///
    /// Cancel-safe: dropping the future loses no events or payloads.
    pub async fn next_event(&mut self) -> Result<Option<Event>, ClientError> {
        if let Some(event) = self.held.pop_front() {
            return Ok(Some(event));
        }
        self.read_event().await
    }

    /// Has `observer` called with every event once, as it is read from the
    /// connection, with the session as it is then: before
    /// [`next_event`](Self::next_event) returns it, and also for events read
    /// while an action such as [`run_command`](Self::run_command) waits.
    /// It runs on the connection's task, so it should be quick. It replaces
    /// any observer set before. It is also told [`Event::Disconnecting`], by
    /// [`disconnect`](Self::disconnect) alone.
    pub fn set_observer(&mut self, observer: impl FnMut(&Session<A>, &Event) + Send + 'static) {
        self.observer = Some(Observer(Box::new(observer)));
    }

    /// The next event from the connection, past any held ones.
    async fn read_event(&mut self) -> Result<Option<Event>, ClientError> {
        let outcome = self.next_of_connection().await;
        if let (Ok(Some(event)), Some(observer)) = (&outcome, self.observer.as_mut()) {
            (observer.0)(&self.session, event);
        }
        outcome
    }

    /// [`read_event`](Self::read_event), before the observer sees it.
    async fn next_of_connection(&mut self) -> Result<Option<Event>, ClientError> {
        loop {
            if let Some(event) = self.retry.as_mut().and_then(|r| r.announce.take()) {
                return Ok(Some(event));
            }
            if let Some(due) = self.retry.as_ref().and_then(|r| r.due) {
                sleep_until(due).await;
                if let Err(error) = self.rejoin().await
                    && let Some(outcome) = self.ended(Err(error))
                {
                    return outcome;
                }
                continue;
            }
            let outcome = self.drive().await;
            if let Some(outcome) = self.watch(outcome) {
                return outcome;
            }
        }
    }

    /// [`next_event`](Self::next_event) for the connection there is now.
    async fn drive(&mut self) -> Result<Option<Event>, ClientError> {
        loop {
            if self.closed {
                return Ok(None);
            }
            self.send_pending().await?;
            if let Some(event) = self.session.poll_event() {
                return Ok(Some(event));
            }
            if self.session.state() == State::Failed {
                return Ok(None);
            }
            if self.session.state() == State::Denied {
                return Ok(None);
            }

            let wake = self.session.next_timeout().map(|t| self.start + t);
            tokio::select! {
                incoming = self.transport.next() => {
                    let Some(incoming) = incoming? else {
                        // A close before `Ready` that the server did not
                        // explain with a denial is an error, not a quiet end.
                        let unfinished = !matches!(
                            self.session.state(),
                            State::Ready | State::Denied | State::Failed
                        );
                        if let (true, ConnState::Closed(reason)) =
                            (unfinished, self.transport.connection().state())
                        {
                            self.closed = true;
                            return Err(ClientError::ClosedDuringJoin(reason));
                        }
                        return Ok(None);
                    };
                    let handled = self
                        .session
                        .handle_payload(&incoming.data, self.start.elapsed())
                        .and_then(|()| match self.session.take_remote_media_job() {
                            Some(job) => self.start_remote_media(job),
                            None => Ok(()),
                        });
                    if let Err(error) = handled {
                        return Err(self.fatal(error).await);
                    }
                }
                msg = async {
                    match self.http.as_mut() {
                        Some(handle) => handle.recv().await,
                        None => std::future::pending().await,
                    }
                } => {
                    if let Err(error) = self.on_remote_media(msg) {
                        return Err(self.fatal(error).await);
                    }
                }
                () = async {
                    match wake {
                        Some(at) => sleep_until(at).await,
                        None => std::future::pending().await,
                    }
                } => {
                    self.session.handle_timeout(self.start.elapsed());
                    if self.session.state() == State::Failed {
                        // the join stalled (`SessionError::JoinTimedOut`)
                        let error = self.session.error().cloned();
                        self.closed = true;
                        self.http = None;
                        let _ = self.transport.disconnect().await;
                        return match error {
                            Some(error) => Err(error.into()),
                            None => Ok(None),
                        };
                    }
                }
            }
        }
    }

    /// Sends a line of chat, once the join is complete. See
    /// [`Session::send_chat`]: it is paced by [`Config::chat`], so it may
    /// wait in a queue, and goes out as [`next_event`](Self::next_event) runs.
    pub async fn send_chat(&mut self, text: &str) -> Result<(), ClientError> {
        self.session.send_chat(text, self.start.elapsed())?;
        self.send_pending().await?;
        Ok(())
    }

    /// Runs a server chat command, such as `send_command("status", "")` for
    /// `/status`. See [`Session::send_command`]; the answer arrives as an
    /// [`Event::Chat`].
    pub async fn send_command(&mut self, command: &str, args: &str) -> Result<(), ClientError> {
        self.session
            .send_command(command, args, self.start.elapsed())?;
        self.send_pending().await?;
        Ok(())
    }

    /// Sends a command and collects what the server says in answer, until it
    /// has been quiet for [`ReplyTiming::quiet`] or [`ReplyTiming::limit`]
    /// passes. A reply that is empty means the server said nothing in time.
    ///
    /// Nothing links a chat line to a command, so other server messages that
    /// arrive meanwhile are in the reply too. No event is lost: all of them,
    /// the chat lines included, still come from
    /// [`next_event`](Self::next_event).
    pub async fn run_command(
        &mut self,
        command: &str,
        args: &str,
        timing: ReplyTiming,
    ) -> Result<CommandReply, ClientError> {
        self.hold_waiting_events();
        self.send_command(command, args).await?;
        let limit = Instant::now() + timing.limit;
        let mut until = limit;
        let mut reply = CommandReply::default();
        while let Ok(read) = timeout_at(until, self.read_event()).await {
            let Some(event) = read? else {
                break;
            };
            if let Event::Chat {
                kind,
                sender,
                message,
                ..
            } = &event
                && let Some(line) = reply_line(*kind, sender, message)
            {
                reply.push(line);
                until = limit.min(Instant::now() + timing.quiet);
            }
            self.held.push_back(event);
        }
        Ok(reply)
    }

    /// Every command the server's `/help` form lists, with its description:
    /// the form is opened, each row is selected in turn as a player would
    /// click it, and the form is closed. That is one round trip per command.
    /// Each wait is at most [`ReplyTiming::limit`].
    ///
    /// Luanti does not log this at its default log level (a `verbose` server
    /// logs the `/help` itself, and a mod may log anything). The walk stops
    /// with [`HelpError::Interrupted`] if any other form appears, since
    /// answering a form the server no longer shows is logged as a possible
    /// exploit.
    pub async fn list_commands(
        &mut self,
        timing: ReplyTiming,
    ) -> Result<Vec<CommandInfo>, ClientError> {
        self.hold_waiting_events();
        self.send_command("help", "").await?;
        let form = self.help_form(timing).await?;
        let entries = help_entries(&form).ok_or(HelpError::NoForm)?;
        let mut commands = Vec::with_capacity(entries.len());
        for (row, mut info) in entries {
            let click = format!("CHG:{row}:1");
            self.answer_help("list", &click).await?;
            let form = self.help_form(timing).await?;
            info.description = help_description(&form).ok_or(HelpError::NoForm)?;
            commands.push(info);
        }
        self.answer_help("quit", "true").await?;
        Ok(commands)
    }

    /// What the `unified_inventory` mod offers. See
    /// [`mods::unified_inventory`](crate::mods::unified_inventory).
    pub fn unified_inventory(&mut self) -> UnifiedInventory<'_, A> {
        UnifiedInventory::new(self)
    }

    /// What the `i3` mod offers. See [`mods::i3`](crate::mods::i3). The
    /// server only shows its forms to a client that reads formspec version 6
    /// or newer, which [`Config::formspec_version`] is unless set lower.
    pub fn i3(&mut self) -> I3<'_, A> {
        I3::new(self)
    }

    /// What the `logistica` mod's machines offer. See
    /// [`mods::logistica`](crate::mods::logistica).
    pub fn logistica(&mut self) -> crate::mods::logistica::Logistica<'_, A> {
        crate::mods::logistica::Logistica::new(self)
    }

    /// What the `techage` modpack's machines offer. See
    /// [`mods::techage`](crate::mods::techage).
    pub fn techage(&mut self) -> crate::mods::techage::Techage<'_, A> {
        crate::mods::techage::Techage::new(self)
    }

    /// What the `technic` modpack's machines offer. See
    /// [`mods::technic`](crate::mods::technic).
    pub fn technic(&mut self) -> crate::mods::technic::Technic<'_, A> {
        crate::mods::technic::Technic::new(self)
    }

    /// What the inventory of Skyblock: Zero offers. See
    /// [`mods::sbz_ui`](crate::mods::sbz_ui).
    pub fn sbz_ui(&mut self) -> SbzUi<'_, A> {
        SbzUi::new(self)
    }

    /// What the `3d_armor` mod offers. See
    /// [`mods::armor`](crate::mods::armor).
    pub fn armor(&mut self) -> Armor<'_, A> {
        Armor::new(self)
    }

    /// Reads events, which are kept for [`next_event`](Self::next_event),
    /// until the session is as `done` wants, or [`ModError::NoAnswer`] once
    /// `limit` has passed.
    pub(crate) async fn wait_until(
        &mut self,
        limit: std::time::Duration,
        done: impl Fn(&Session<A>) -> bool,
    ) -> Result<(), ClientError> {
        self.hold_waiting_events();
        let limit = Instant::now() + limit;
        while !done(&self.session) {
            let read = timeout_at(limit, self.read_event()).await;
            let Some(event) = read.map_err(|_| ModError::NoAnswer)?? else {
                return Err(ModError::NoAnswer.into());
            };
            self.held.push_back(event);
        }
        Ok(())
    }

    /// The inventory form once `done` accepts it: as it is, or after
    /// answering it with `fields` and waiting for the server's new one.
    pub(crate) async fn inventory_form_after(
        &mut self,
        fields: &[(&str, &str)],
        timing: ReplyTiming,
        done: impl Fn(&str) -> bool,
    ) -> Result<String, ClientError> {
        self.hold_waiting_events();
        if let Some(form) = self.session.inventory_formspec().filter(|f| done(f)) {
            return Ok(form.to_string());
        }
        self.send_inventory_fields(fields).await?;
        let limit = Instant::now() + timing.limit;
        loop {
            let read = timeout_at(limit, self.read_event()).await;
            let Some(event) = read.map_err(|_| ModError::NoAnswer)?? else {
                return Err(ModError::NoAnswer.into());
            };
            let changed = event == Event::InventoryFormspecChanged;
            self.held.push_back(event);
            if changed && let Some(form) = self.session.inventory_formspec().filter(|f| done(f)) {
                return Ok(form.to_string());
            }
        }
    }

    /// Reads events until the server shows a form named `formname` that
    /// `done` accepts, and returns it. Every event read, the form included,
    /// still comes from [`next_event`](Self::next_event). Call it after
    /// whatever makes the server show the form.
    pub(crate) async fn shown_form(
        &mut self,
        formname: &str,
        timing: ReplyTiming,
        done: impl Fn(&str) -> bool,
    ) -> Result<String, ClientError> {
        self.event_answer(timing, |event| match event {
            Event::ShowFormspec {
                formname: name,
                formspec,
            } if name == formname && done(formspec) => Some(formspec.clone()),
            _ => None,
        })
        .await
    }

    /// Reads events until a chat message comes that `read` makes something
    /// of, and returns that. Every event read, the message included, still
    /// comes from [`next_event`](Self::next_event). Call it after whatever
    /// makes the server answer in chat.
    pub(crate) async fn chat_answer<T>(
        &mut self,
        timing: ReplyTiming,
        read: impl Fn(&str) -> Option<T>,
    ) -> Result<T, ClientError> {
        self.event_answer(timing, |event| match event {
            Event::Chat { message, .. } => read(message),
            _ => None,
        })
        .await
    }

    /// Reads events until one comes that `read` makes something of, and
    /// returns that. Every event read, that one included, still comes from
    /// [`next_event`](Self::next_event). Call it after whatever makes the
    /// server send the event.
    pub(crate) async fn event_answer<T>(
        &mut self,
        timing: ReplyTiming,
        read: impl Fn(&Event) -> Option<T>,
    ) -> Result<T, ClientError> {
        let limit = Instant::now() + timing.limit;
        loop {
            // reading takes what the session has already first
            let event = timeout_at(limit, self.read_event()).await;
            let Some(event) = event.map_err(|_| ModError::NoAnswer)?? else {
                return Err(ModError::NoAnswer.into());
            };
            let found = read(&event);
            self.held.push_back(event);
            if let Some(found) = found {
                return Ok(found);
            }
        }
    }

    /// Reads events until one comes that `matches`, then until
    /// [`ReplyTiming::quiet`] passes with no other that does: for a change
    /// the server may send in parts, or after an older copy of the same
    /// thing. Every event read still comes from
    /// [`next_event`](Self::next_event). [`ModError::NoAnswer`] if none comes
    /// within [`ReplyTiming::limit`].
    pub(crate) async fn settled(
        &mut self,
        timing: ReplyTiming,
        matches: impl Fn(&Event) -> bool,
    ) -> Result<(), ClientError> {
        self.event_answer(timing, |e| matches(e).then_some(()))
            .await?;
        let limit = Instant::now() + timing.limit;
        let mut quiet = Instant::now() + timing.quiet;
        loop {
            let Ok(event) = timeout_at(quiet.min(limit), self.read_event()).await else {
                return Ok(());
            };
            let Some(event) = event? else {
                return Err(ModError::NoAnswer.into());
            };
            if matches(&event) {
                quiet = Instant::now() + timing.quiet;
            }
            self.held.push_back(event);
            if Instant::now() >= limit {
                return Ok(());
            }
        }
    }

    /// Answers the inventory form.
    pub(crate) async fn send_inventory_fields(
        &mut self,
        fields: &[(&str, &str)],
    ) -> Result<(), ClientError> {
        let fields = fields
            .iter()
            .map(|&(name, value)| (name.to_string(), value.to_string()))
            .collect();
        self.send_form_fields("", &Submission { fields }).await
    }

    /// Gives an event the client makes itself to the observer, and holds it
    /// for [`next_event`](Self::next_event).
    pub(crate) fn announce(&mut self, event: Event) {
        if let Some(observer) = self.observer.as_mut() {
            (observer.0)(&self.session, &event);
        }
        self.held.push_back(event);
    }

    /// Moves the events the session already has out of the way.
    fn hold_waiting_events(&mut self) {
        while let Some(event) = self.session.poll_event() {
            self.held.push_back(event);
        }
    }

    /// Waits for the server to show the help form.
    async fn help_form(&mut self, timing: ReplyTiming) -> Result<String, ClientError> {
        let limit = Instant::now() + timing.limit;
        loop {
            let read = timeout_at(limit, self.read_event()).await;
            let Some(event) = read.map_err(|_| HelpError::NoForm)?? else {
                return Err(HelpError::NoForm.into());
            };
            match event {
                Event::ShowFormspec { formname, formspec }
                    if formname == HELP_FORMNAME && !formspec.is_empty() =>
                {
                    return Ok(formspec);
                }
                Event::ShowFormspec { .. } => {
                    self.held.push_back(event);
                    return Err(HelpError::Interrupted.into());
                }
                other => self.held.push_back(other),
            }
        }
    }

    async fn answer_help(&mut self, field: &str, value: &str) -> Result<(), ClientError> {
        let fields = [(field.to_string(), value.to_string())].into();
        self.send_form_fields(HELP_FORMNAME, &Submission { fields })
            .await
    }

    /// Sets where the player is, in nodes; the next
    /// [`next_event`](Self::next_event) reports it to the server. See
    /// [`Session::set_position`].
    pub fn set_position(&mut self, position: ferris_luanti_proto::wire::V3f) {
        self.session.set_position(position);
    }

    /// Walks the player for `dt` seconds with gravity and collision. See
    /// [`Session::walk`]; call it about every tenth of a second between
    /// [`next_event`](Self::next_event)s.
    pub fn walk(
        &mut self,
        input: crate::physics::WalkInput,
        dt: f32,
    ) -> Result<(), crate::session::WalkError> {
        self.session.walk(input, dt)
    }

    /// Finds a way on foot to the node `to`. See [`Session::find_path`] and
    /// [`path`](crate::path).
    pub fn find_path(
        &mut self,
        to: ferris_luanti_proto::wire::V3s16,
        options: &crate::path::PathOptions,
    ) -> Result<Vec<ferris_luanti_proto::wire::V3s16>, crate::path::PathError> {
        self.session.find_path(to, options)
    }

    /// A way going by remembered blocks too. See [`Session::find_path_with`].
    pub fn find_path_with(
        &mut self,
        to: ferris_luanti_proto::wire::V3s16,
        options: &crate::path::PathOptions,
        remembered: &std::collections::HashMap<
            ferris_luanti_proto::wire::V3s16,
            ferris_luanti_proto::map::MapBlock,
        >,
    ) -> Result<Vec<ferris_luanti_proto::wire::V3s16>, crate::path::PathError> {
        self.session.find_path_with(to, options, remembered)
    }

    /// Changes how many blocks around the player the server sends. See
    /// [`Session::set_view_range`].
    pub fn set_view_range(&mut self, blocks: u8) {
        self.session.set_view_range(blocks);
    }

    /// Holds `keys`, which the server is told with every report. See
    /// [`Session::set_held_keys`].
    pub fn set_held_keys(&mut self, keys: crate::session::Keys) {
        self.session.set_held_keys(keys);
    }

    /// Sets which way the player looks. See [`Session::set_look`].
    pub fn set_look(&mut self, pitch: f32, yaw: f32) {
        self.session.set_look(pitch, yaw);
    }

    /// Selects a hotbar slot. See [`Session::set_wield_index`].
    pub async fn set_wield_index(&mut self, slot: u16) -> Result<(), ClientError> {
        self.session.set_wield_index(slot)?;
        self.send_pending().await?;
        Ok(())
    }

    /// Sends an interaction (dig, punch, place, use). See
    /// [`Session::interact`]. The common cases have their own methods:
    /// [`start_digging`](Self::start_digging),
    /// [`finish_digging`](Self::finish_digging), [`place`](Self::place) and
    /// [`punch`](Self::punch).
    pub async fn interact(
        &mut self,
        action: ferris_luanti_proto::message::InteractAction,
        pointed: ferris_luanti_proto::message::PointedThing,
    ) -> Result<(), ClientError> {
        self.session.interact(action, pointed)?;
        self.send_pending().await?;
        Ok(())
    }

    /// Digs a node the way a player would: checks the wielded tool can dig
    /// it and that it is in reach, starts digging, and finishes after the
    /// dig time. See [`Session::dig`]. This returns as soon as the dig has
    /// started; keep calling [`next_event`](Self::next_event), which sends
    /// the finish on time and reports [`Event::DigFinishSent`], then
    /// [`Event::NodeChanged`] if the server agreed.
    pub async fn dig(
        &mut self,
        pos: ferris_luanti_proto::wire::V3s16,
    ) -> Result<ferris_luanti_proto::dig::DigParams, ClientError> {
        let params = self.session.dig(pos, self.start.elapsed())?;
        self.send_pending().await?;
        Ok(params)
    }

    /// Starts digging a node. See [`Session::start_digging`].
    pub async fn start_digging(
        &mut self,
        pos: ferris_luanti_proto::wire::V3s16,
        above: ferris_luanti_proto::wire::V3s16,
    ) -> Result<(), ClientError> {
        self.session.start_digging(pos, above)?;
        self.send_pending().await?;
        Ok(())
    }

    /// Finishes digging a node. See [`Session::finish_digging`].
    pub async fn finish_digging(
        &mut self,
        pos: ferris_luanti_proto::wire::V3s16,
        above: ferris_luanti_proto::wire::V3s16,
    ) -> Result<(), ClientError> {
        self.session.finish_digging(pos, above)?;
        self.send_pending().await?;
        Ok(())
    }

    /// Places the wielded item. See [`Session::place`].
    pub async fn place(
        &mut self,
        under: ferris_luanti_proto::wire::V3s16,
        above: ferris_luanti_proto::wire::V3s16,
    ) -> Result<(), ClientError> {
        self.session.place(under, above)?;
        self.send_pending().await?;
        Ok(())
    }

    /// Punches an object. See [`Session::punch`].
    pub async fn punch(&mut self, object_id: u16) -> Result<(), ClientError> {
        self.session.punch(object_id)?;
        self.send_pending().await?;
        Ok(())
    }

    /// Asks the server to change an inventory. See
    /// [`Session::inventory_action`]; the answer arrives as an
    /// [`Event::InventoryChanged`].
    pub async fn inventory_action(
        &mut self,
        action: ferris_luanti_proto::inventory::InventoryAction,
    ) -> Result<(), ClientError> {
        self.session.inventory_action(action)?;
        self.send_pending().await?;
        Ok(())
    }

    /// Moves items between slots of the player's own lists. See
    /// [`Session::move_items`].
    pub async fn move_items(
        &mut self,
        count: u16,
        from_list: &str,
        from_index: u32,
        to_list: &str,
        to_index: u32,
    ) -> Result<(), ClientError> {
        self.session
            .move_items(count, from_list, from_index, to_list, to_index)?;
        self.send_pending().await?;
        Ok(())
    }

    /// Throws items into the world. See [`Session::drop_items`].
    pub async fn drop_items(
        &mut self,
        count: u16,
        from_list: &str,
        from_index: u32,
    ) -> Result<(), ClientError> {
        self.session.drop_items(count, from_list, from_index)?;
        self.send_pending().await?;
        Ok(())
    }

    /// Crafts from the `craft` list. See [`Session::craft`].
    pub async fn craft(&mut self, count: u16) -> Result<(), ClientError> {
        self.session.craft(count)?;
        self.send_pending().await?;
        Ok(())
    }

    /// Right-clicks an object. See [`Session::interact_object`].
    pub async fn interact_object(&mut self, object_id: u16) -> Result<(), ClientError> {
        self.session.interact_object(object_id)?;
        self.send_pending().await?;
        Ok(())
    }

    /// Uses the wielded item. See [`Session::use_item`].
    pub async fn use_item(
        &mut self,
        pointed: ferris_luanti_proto::message::PointedThing,
    ) -> Result<(), ClientError> {
        self.session.use_item(pointed)?;
        self.send_pending().await?;
        Ok(())
    }

    /// Uses the wielded item on what is pointed at while sneaking, as many
    /// items do something else for (a pad that syncs, a drill that changes
    /// mode). The keys held before are held again after.
    pub async fn use_item_sneaking(
        &mut self,
        pointed: ferris_luanti_proto::message::PointedThing,
    ) -> Result<(), ClientError> {
        let held = self.session.held_keys();
        self.set_held_keys(crate::session::Keys {
            sneak: true,
            ..held
        });
        let used = self.use_item(pointed).await;
        self.set_held_keys(held);
        used
    }

    /// [`place`](Self::place) while sneaking, as a player places against a
    /// node that would otherwise do something of its own when
    /// right-clicked (open a form, say).
    pub async fn place_sneaking(
        &mut self,
        under: ferris_luanti_proto::wire::V3s16,
        above: ferris_luanti_proto::wire::V3s16,
    ) -> Result<(), ClientError> {
        let held = self.session.held_keys();
        self.set_held_keys(crate::session::Keys {
            sneak: true,
            ..held
        });
        let placed = self.place(under, above).await;
        self.set_held_keys(held);
        placed
    }

    /// Uses the wielded item on nothing, as a right click on the air does.
    /// See [`Session::activate`].
    pub async fn activate(&mut self) -> Result<(), ClientError> {
        self.session.activate()?;
        self.send_pending().await?;
        Ok(())
    }

    /// Comes back to life after dying. See [`Session::respawn`].
    pub async fn respawn(&mut self) -> Result<(), ClientError> {
        self.session.respawn()?;
        self.send_pending().await?;
        Ok(())
    }

    /// Sends the answer to a form the server showed. See
    /// [`Session::send_form_fields`].
    pub async fn send_form_fields(
        &mut self,
        formname: &str,
        answer: &ferris_luanti_proto::formspec::Submission,
    ) -> Result<(), ClientError> {
        self.session.send_form_fields(formname, answer)?;
        self.send_pending().await?;
        Ok(())
    }

    /// Sends the answer to a node's form. See [`Session::send_node_fields`].
    pub async fn send_node_fields(
        &mut self,
        pos: ferris_luanti_proto::wire::V3s16,
        formname: &str,
        answer: &ferris_luanti_proto::formspec::Submission,
    ) -> Result<(), ClientError> {
        self.session.send_node_fields(pos, formname, answer)?;
        self.send_pending().await?;
        Ok(())
    }

    /// Sends a disconnect and closes the connection.
    pub async fn disconnect(&mut self) -> Result<(), ClientError> {
        // leaving on purpose: nothing is to be tried again
        self.retry = None;
        if let Some(observer) = self.observer.as_mut() {
            (observer.0)(&self.session, &Event::Disconnecting);
        }
        self.transport.disconnect().await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::CommandFailure;
    use crate::mods::ModError;
    use crate::session::{AuthError, Mechanism};
    use ferris_luanti_proto::message::{LoginBase, ToServer};
    use std::time::Duration;
    use tokio::net::UdpSocket;
    use tokio::time::timeout;

    const LIMIT: Duration = Duration::from_secs(10);

    struct StubAuth;

    impl AuthProvider for StubAuth {
        fn start(&mut self, _m: Mechanism, _name: &str) -> Result<ToServer, AuthError> {
            Ok(ToServer::SrpBytesA {
                bytes_a: vec![0xa],
                based_on: LoginBase::Password,
            })
        }

        fn challenge(&mut self, _salt: &[u8], _b: &[u8]) -> Result<ToServer, AuthError> {
            Ok(ToServer::SrpBytesM { bytes_m: vec![0xc] })
        }
    }

    // Server payloads, laid out as in PROTOCOL.md.
    fn hello(methods: u32) -> Vec<u8> {
        let mut v = vec![0x00, 0x02, 29, 0, 0, 0, 54];
        v.extend_from_slice(&methods.to_be_bytes());
        v.extend_from_slice(&[0, 0]);
        v
    }

    fn srp_s_b() -> Vec<u8> {
        vec![0x00, 0x60, 0, 2, 0xaa, 0xbb, 0, 1, 0xcc]
    }

    fn auth_accept() -> Vec<u8> {
        let mut v = vec![0x00, 0x03];
        v.extend_from_slice(&[0; 12]);
        v.extend_from_slice(&7u64.to_be_bytes());
        v.extend_from_slice(&0.09f32.to_be_bytes());
        v.extend_from_slice(&2u32.to_be_bytes());
        v
    }

    fn access_denied() -> Vec<u8> {
        vec![0x00, 0x0a, 0, 0, 0, 0]
    }

    /// A client and a hand-driven server transport joined over loopback.
    async fn pair() -> (Client<StubAuth>, UdpTransport) {
        let a = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let b = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        a.connect(b.local_addr().unwrap()).await.unwrap();
        b.connect(a.local_addr().unwrap()).await.unwrap();
        let mut transport = UdpTransport::from_socket(a);
        transport.handshake().await.unwrap();
        let mut config = Config::new("alice");
        config.deliver_media = true;
        let client = Client::with_transport(transport, config, StubAuth, Instant::now()).unwrap();
        (client, UdpTransport::from_socket(b))
    }

    /// Next non-empty payload the server receives.
    async fn server_recv(server: &mut UdpTransport) -> Vec<u8> {
        loop {
            let i = server.next().await.unwrap().expect("closed");
            if !i.data.is_empty() {
                return i.data;
            }
        }
    }

    #[tokio::test]
    async fn joins_end_to_end_over_loopback() {
        let (mut client, mut server) = pair().await;
        let server_task = tokio::spawn(async move {
            // Init (command 0x02), then walk through the handshake
            assert_eq!(server_recv(&mut server).await[..2], [0x00, 0x02]);
            server.send(0, &hello(2), true).await.unwrap();
            assert_eq!(server_recv(&mut server).await[..2], [0x00, 0x51]);
            server.send(0, &srp_s_b(), true).await.unwrap();
            assert_eq!(server_recv(&mut server).await[..2], [0x00, 0x52]);
            server.send(0, &auth_accept(), true).await.unwrap();
            // Init2 (command 0x11)
            assert_eq!(server_recv(&mut server).await[..2], [0x00, 0x11]);
            server
        });

        let event = timeout(LIMIT, client.next_event()).await.unwrap().unwrap();
        assert!(
            matches!(event, Some(Event::Authenticated { map_seed: 7, .. })),
            "{event:?}"
        );
        assert_eq!(client.session().state(), State::Joining);
        // let Init2 reach the server before the test ends
        let _server = timeout(LIMIT, server_task).await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn denial_is_an_event_then_the_stream_ends() {
        let (mut client, mut server) = pair().await;
        tokio::spawn(async move {
            server_recv(&mut server).await;
            server.send(0, &access_denied(), true).await.unwrap();
            // keep the link up so the client sees denial, not a close
            while server.next().await.is_ok_and(|i| i.is_some()) {}
        });

        let event = timeout(LIMIT, client.next_event()).await.unwrap().unwrap();
        assert!(matches!(event, Some(Event::Denied { .. })), "{event:?}");
        assert!(client.next_event().await.unwrap().is_none());
        assert_eq!(client.session().state(), State::Denied);
    }

    #[tokio::test]
    async fn no_supported_mechanism_is_reported_once() {
        let (mut client, mut server) = pair().await;
        tokio::spawn(async move {
            server_recv(&mut server).await;
            server.send(0, &hello(0), true).await.unwrap();
            while server.next().await.is_ok_and(|i| i.is_some()) {}
        });

        let err = timeout(LIMIT, client.next_event())
            .await
            .unwrap()
            .unwrap_err();
        assert!(
            matches!(err, ClientError::Session(SessionError::NoAuthMechanism)),
            "{err:?}"
        );
        assert!(client.next_event().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn an_undecodable_payload_is_fatal_and_disconnects() {
        let (mut client, mut server) = pair().await;
        let server_task = tokio::spawn(async move {
            server_recv(&mut server).await;
            // a truncated Hello
            server.send(0, &[0x00, 0x02, 29], true).await.unwrap();
            // the client must hang up on us
            while server.next().await.is_ok_and(|i| i.is_some()) {}
            server.connection().state()
        });

        let err = timeout(LIMIT, client.next_event())
            .await
            .unwrap()
            .unwrap_err();
        assert!(
            matches!(err, ClientError::Session(SessionError::Wire(_))),
            "{err:?}"
        );
        assert!(client.next_event().await.unwrap().is_none());
        let state = timeout(LIMIT, server_task).await.unwrap().unwrap();
        assert!(matches!(
            state,
            crate::transport::connection::State::Closed(_)
        ));
    }

    #[tokio::test]
    async fn a_corrupt_definitions_payload_while_joining_is_fatal() {
        let (mut client, mut server) = pair().await;
        tokio::spawn(async move {
            server_recv(&mut server).await;
            server.send(0, &hello(2), true).await.unwrap();
            server_recv(&mut server).await;
            server.send(0, &srp_s_b(), true).await.unwrap();
            server_recv(&mut server).await;
            server.send(0, &auth_accept(), true).await.unwrap();
            // ITEMDEF whose body is not zstd
            let mut bad = vec![0x00, 0x3d, 0, 0, 0, 4];
            bad.extend_from_slice(b"nope");
            server.send(0, &bad, true).await.unwrap();
            while server.next().await.is_ok_and(|i| i.is_some()) {}
        });

        let first = timeout(LIMIT, client.next_event()).await.unwrap().unwrap();
        assert!(matches!(first, Some(Event::Authenticated { .. })));
        let err = timeout(LIMIT, client.next_event())
            .await
            .unwrap()
            .unwrap_err();
        assert!(matches!(err, ClientError::Session(_)), "{err:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn init_is_resent_while_the_server_is_silent() {
        let silent = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        // shorter than the transport's own 30s timeout, so this one wins
        let mut config = Config::new("alice");
        config.join_timeout = Some(Duration::from_secs(10));
        let mut client = Client::connect(silent.local_addr().unwrap(), config, StubAuth)
            .await
            .unwrap();
        // nothing ever answers, so the join times out
        let err = client.next_event().await.unwrap_err();
        assert!(
            matches!(err, ClientError::Session(SessionError::JoinTimedOut(_))),
            "{err:?}"
        );
        assert!(client.next_event().await.unwrap().is_none());
        let mut inits = 0;
        let mut buf = [0u8; 256];
        while let Ok(Ok(n)) = timeout(Duration::from_millis(1), silent.recv(&mut buf)).await {
            // Init carries command 0x02 after the 4 byte header + reliable
            // and split framing; just count datagrams that mention the name.
            if buf[..n].windows(5).any(|w| w == b"alice") {
                inits += 1;
            }
        }
        assert!(inits >= 2, "Init was sent {inits} times");
    }

    #[tokio::test(start_paused = true)]
    async fn a_stalled_join_times_out_and_disconnects() {
        let (mut client, mut server) = pair().await;
        let server_task = tokio::spawn(async move {
            server_recv(&mut server).await;
            server.send(0, &hello(2), true).await.unwrap();
            server_recv(&mut server).await;
            server.send(0, &srp_s_b(), true).await.unwrap();
            server_recv(&mut server).await;
            server.send(0, &auth_accept(), true).await.unwrap();
            // ...and then nothing: no definitions, no media. The link stays
            // up (pings are answered) until the client hangs up.
            while server.next().await.is_ok_and(|i| i.is_some()) {}
            server.connection().state()
        });

        let first = client.next_event().await.unwrap();
        assert!(matches!(first, Some(Event::Authenticated { .. })));
        let err = client.next_event().await.unwrap_err();
        match err {
            ClientError::Session(SessionError::JoinTimedOut(w)) => {
                assert_eq!(
                    w,
                    "item definitions, node definitions, the media announcement"
                );
            }
            other => panic!("{other:?}"),
        }
        assert!(client.next_event().await.unwrap().is_none());
        let state = server_task.await.unwrap();
        assert!(matches!(
            state,
            crate::transport::connection::State::Closed(_)
        ));
    }

    #[tokio::test]
    async fn a_server_hanging_up_mid_join_is_an_error() {
        let (mut client, mut server) = pair().await;
        tokio::spawn(async move {
            server_recv(&mut server).await;
            server.send(0, &hello(2), true).await.unwrap();
            server_recv(&mut server).await;
            server.disconnect().await.unwrap();
        });
        let err = timeout(LIMIT, client.next_event())
            .await
            .unwrap()
            .unwrap_err();
        assert!(
            matches!(err, ClientError::ClosedDuringJoin(CloseReason::Remote)),
            "{err:?}"
        );
        assert!(client.next_event().await.unwrap().is_none());
    }

    // ---- reconnecting ------------------------------------------------------

    use crate::hostility::{Subject, Verdict};
    use crate::reconnect::{Reconnect, ReconnectCause};
    use std::net::SocketAddr;

    const DELAY: Duration = Duration::from_millis(300);

    fn refusal(reason: u8, reconnect: bool) -> Vec<u8> {
        vec![0x00, 0x0a, reason, 0, 0, u8::from(reconnect)]
    }

    /// A server that takes one connection at a time on one port.
    struct Rejoinable {
        addr: SocketAddr,
        socket: Option<UdpSocket>,
        seen: Vec<SocketAddr>,
    }

    impl Rejoinable {
        async fn new() -> Self {
            let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            Self {
                addr: socket.local_addr().unwrap(),
                socket: Some(socket),
                seen: Vec::new(),
            }
        }

        /// The next new client. It sends only while the client is running,
        /// so call this alongside [`event`].
        async fn accept(&mut self) -> UdpTransport {
            let socket = match self.socket.take() {
                Some(socket) => socket,
                None => UdpSocket::bind(self.addr).await.unwrap(),
            };
            let mut buf = [0u8; 1500];
            loop {
                // late datagrams from an earlier connection are dropped
                let Ok((_, peer)) = socket.peek_from(&mut buf).await else {
                    continue;
                };
                if !self.seen.contains(&peer) {
                    self.seen.push(peer);
                    socket.connect(peer).await.unwrap();
                    break;
                }
                let _ = socket.recv_from(&mut buf).await;
            }
            UdpTransport::from_socket(socket)
        }

        /// Takes the next client, waits for its `Init` and answers `payload`.
        async fn answer(&mut self, payload: &[u8]) -> UdpTransport {
            let mut link = self.accept().await;
            server_recv(&mut link).await;
            link.send(0, payload, true).await.unwrap();
            link
        }

        /// Takes the next client and hangs up on it.
        async fn hang_up(&mut self) {
            let mut link = self.accept().await;
            server_recv(&mut link).await;
            link.disconnect().await.unwrap();
        }

        async fn client(&self, policy: Reconnect) -> Client<StubAuth> {
            let mut client = Client::connect(self.addr, Config::new("alice"), StubAuth)
                .await
                .unwrap();
            client.set_reconnect(policy, || StubAuth);
            client
        }
    }

    fn on_request(attempts: u32) -> Reconnect {
        let mut policy = Reconnect::new();
        policy.server_request = true;
        policy.attempts = attempts;
        policy.delay = DELAY;
        policy
    }

    async fn event(client: &mut Client<StubAuth>) -> Result<Option<Event>, ClientError> {
        timeout(LIMIT, client.next_event()).await.unwrap()
    }

    fn reconnecting(cause: ReconnectCause, attempt: u32, attempts: u32) -> Event {
        Event::Reconnecting {
            cause,
            attempt,
            attempts,
            delay: DELAY,
        }
    }

    #[tokio::test]
    async fn what_was_learned_about_hostiles_survives_a_reconnect() {
        let server = Rejoinable::new().await;
        let mut client = server.client(on_request(1)).await;
        let zombie = Subject::Entity("mobs:zombie".into());
        client
            .hostility_mut()
            .mark(zombie.clone(), Verdict::Hostile);
        client.rejoin().await.unwrap();
        assert!(client.session().hostility().is_hostile(&zombie));
    }

    #[tokio::test]
    async fn a_requested_reconnect_joins_again_after_the_delay() {
        let mut server = Rejoinable::new().await;
        let mut client = server.client(on_request(3)).await;
        let asked = refusal(11, true);
        let (got, first) = tokio::join!(event(&mut client), server.answer(&asked));
        let got = got.unwrap();
        assert!(matches!(got, Some(Event::Denied { .. })), "{got:?}");
        assert_eq!(
            event(&mut client).await.unwrap(),
            Some(reconnecting(ReconnectCause::ServerRequest, 1, 3))
        );
        // nothing can be said while there is no connection
        assert!(client.send_chat("hello").await.is_err());
        drop(first);

        let started = Instant::now();
        let second = async {
            let mut second = server.accept().await;
            let waited = started.elapsed();
            server_recv(&mut second).await;
            second.send(0, &hello(2), true).await.unwrap();
            server_recv(&mut second).await;
            second.send(0, &srp_s_b(), true).await.unwrap();
            server_recv(&mut second).await;
            second.send(0, &auth_accept(), true).await.unwrap();
            server_recv(&mut second).await;
            (second, waited)
        };
        let (got, (_second, waited)) = tokio::join!(event(&mut client), second);
        assert!(
            matches!(got, Ok(Some(Event::Authenticated { .. }))),
            "{got:?}"
        );
        assert!(waited >= DELAY, "{waited:?}");
        assert_eq!(client.session().state(), State::Joining);
    }

    #[tokio::test]
    async fn the_last_failure_is_returned_when_attempts_run_out() {
        let mut server = Rejoinable::new().await;
        let mut policy = on_request(2);
        policy.server_request = false;
        policy.unexplained = true;
        let mut client = server.client(policy).await;

        for attempt in 1..=2 {
            let (got, ()) = tokio::join!(event(&mut client), server.hang_up());
            assert_eq!(
                got.unwrap(),
                Some(reconnecting(ReconnectCause::Unexplained, attempt, 2))
            );
        }
        let (got, ()) = tokio::join!(event(&mut client), server.hang_up());
        assert!(
            matches!(got, Err(ClientError::ClosedDuringJoin(CloseReason::Remote))),
            "{got:?}"
        );
        assert!(event(&mut client).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn wait_ready_rides_out_a_reconnect_and_reports_the_last_denial() {
        let mut server = Rejoinable::new().await;
        let mut client = server.client(on_request(1)).await;
        let refusals = async {
            for _ in 0..2 {
                let mut link = server.answer(&refusal(11, true)).await;
                link.disconnect().await.unwrap();
            }
        };
        let (got, ()) = tokio::join!(timeout(LIMIT, client.wait_ready()), refusals);
        assert!(
            matches!(got, Ok(Err(ClientError::Denied { .. }))),
            "{got:?}"
        );
    }

    #[tokio::test]
    async fn a_denial_after_a_retry_ends_with_the_error() {
        let mut server = Rejoinable::new().await;
        let mut client = server.client(on_request(3)).await;
        let asked = refusal(11, true);
        let (got, first) = tokio::join!(event(&mut client), server.answer(&asked));
        got.unwrap(); // Denied
        event(&mut client).await.unwrap(); // Reconnecting
        drop(first);

        // a wrong password is not retried
        let wrong = refusal(0, false);
        let (got, _second) = tokio::join!(event(&mut client), server.answer(&wrong));
        assert!(matches!(got, Ok(Some(Event::Denied { .. }))), "{got:?}");
        let got = event(&mut client).await;
        assert!(matches!(got, Err(ClientError::Denied { .. })), "{got:?}");
        assert!(event(&mut client).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn the_observer_is_told_of_a_disconnect_with_the_session_still_there() {
        let (mut client, _server) = pair().await;
        let told = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = told.clone();
        client.set_observer(move |session, event| {
            log.lock().unwrap().push((event.clone(), session.state()));
        });
        client.disconnect().await.unwrap();
        let states: Vec<_> = told.lock().unwrap().drain(..).collect();
        assert_eq!(states.len(), 1);
        assert_eq!(states[0].0, Event::Disconnecting);
        // the observer's alone: it is not an event to read
        let next = timeout(LIMIT, client.next_event()).await.unwrap();
        assert!(!matches!(next, Ok(Some(Event::Disconnecting))));
    }

    #[tokio::test]
    async fn disconnecting_while_waiting_stops_the_reconnect() {
        let mut server = Rejoinable::new().await;
        let mut client = server.client(on_request(3)).await;
        let asked = refusal(11, true);
        let (got, _first) = tokio::join!(event(&mut client), server.answer(&asked));
        got.unwrap(); // Denied
        event(&mut client).await.unwrap(); // Reconnecting
        client.disconnect().await.unwrap();
        assert!(event(&mut client).await.unwrap().is_none());
    }

    // ---- remote media, end to end -----------------------------------------

    #[cfg(feature = "http-media")]
    mod remote_media {
        use super::*;
        use crate::http_media::test_server::{routes, serve};
        use crate::media_cache::sha1_of;
        use crate::session::MediaSource;
        use ferris_luanti_proto::compress::zstd_compress;

        fn long(bytes: &[u8]) -> Vec<u8> {
            let mut v = (bytes.len() as u32).to_be_bytes().to_vec();
            v.extend_from_slice(bytes);
            v
        }

        fn empty_defs(cmd: u8, body: &[u8]) -> Vec<u8> {
            let mut v = vec![0x00, cmd];
            v.extend(long(&zstd_compress(body)));
            v
        }

        fn announce(files: &[(&str, &[u8])], remote: &str) -> Vec<u8> {
            let mut table = (files.len() as u32).to_be_bytes().to_vec();
            for (n, _) in files {
                table.extend_from_slice(&(n.len() as u16).to_be_bytes());
            }
            for (n, _) in files {
                table.extend_from_slice(n.as_bytes());
            }
            let mut v = vec![0x00, 0x3c];
            v.extend(long(&zstd_compress(&table)));
            for (_, data) in files {
                v.extend_from_slice(&sha1_of(data));
            }
            v.extend_from_slice(&(remote.len() as u16).to_be_bytes());
            v.extend_from_slice(remote.as_bytes());
            v
        }

        fn media(files: &[(&str, &[u8])]) -> Vec<u8> {
            let mut v = vec![0x00, 0x38, 0, 1, 0, 0];
            v.extend_from_slice(&(files.len() as u32).to_be_bytes());
            for (n, data) in files {
                v.extend_from_slice(&(n.len() as u16).to_be_bytes());
                v.extend_from_slice(n.as_bytes());
                v.extend(long(&zstd_compress(data)));
            }
            v
        }

        /// Names in a `REQUEST_MEDIA` payload.
        fn requested(payload: &[u8]) -> Vec<String> {
            let mut r = ferris_luanti_proto::wire::Reader::new(payload);
            assert_eq!(r.u16().unwrap(), 0x40);
            let count = r.u16().unwrap();
            (0..count).map(|_| r.text().unwrap()).collect()
        }

        #[tokio::test]
        async fn files_come_over_http_and_the_rest_over_the_protocol() {
            // the HTTP server has a and b; c exists only on the game server
            let base = serve(routes(&[b"AAA", b"BBBB"])).await;
            let (mut client, mut server) = pair().await;
            let server_task = tokio::spawn(async move {
                server_recv(&mut server).await;
                server.send(0, &hello(2), true).await.unwrap();
                server_recv(&mut server).await;
                server.send(0, &srp_s_b(), true).await.unwrap();
                server_recv(&mut server).await;
                server.send(0, &auth_accept(), true).await.unwrap();
                server_recv(&mut server).await; // Init2
                server
                    .send(0, &empty_defs(0x3d, &[0, 0, 0, 0, 0]), true)
                    .await
                    .unwrap();
                server
                    .send(0, &empty_defs(0x3a, &[1, 0, 0, 0, 0, 0, 0]), true)
                    .await
                    .unwrap();
                let files: [(&str, &[u8]); 3] = [("a", b"AAA"), ("b", b"BBBB"), ("c", b"CCCCC")];
                server
                    .send(0, &announce(&files, &base), true)
                    .await
                    .unwrap();

                // only c is asked for: a and b were fetched over HTTP
                let request = requested(&server_recv(&mut server).await);
                server
                    .send(0, &media(&[("c", b"CCCCC")]), true)
                    .await
                    .unwrap();
                // then CLIENT_READY
                let ready = server_recv(&mut server).await;
                assert_eq!(ready[..2], [0x00, 0x43]);
                request
            });

            let mut received = Vec::new();
            let finished = timeout(LIMIT, async {
                while let Some(event) = client.next_event().await.unwrap() {
                    match event {
                        Event::MediaReceived {
                            name,
                            data: Some(data),
                            ..
                        } => {
                            received.push((name, data));
                        }
                        Event::Ready => return true,
                        _ => {}
                    }
                }
                false
            })
            .await;
            assert_eq!(finished, Ok(true));
            received.sort();
            assert_eq!(
                received,
                vec![
                    ("a".to_string(), b"AAA".to_vec()),
                    ("b".to_string(), b"BBBB".to_vec()),
                    ("c".to_string(), b"CCCCC".to_vec()),
                ]
            );
            let request = timeout(LIMIT, server_task).await.unwrap().unwrap();
            assert_eq!(request, vec!["c".to_string()]);
        }

        #[tokio::test]
        async fn an_unreachable_remote_server_falls_back_to_the_protocol() {
            // nothing listens on this address
            let dead = {
                let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                format!("http://{}/", l.local_addr().unwrap())
            };
            let (mut client, mut server) = pair().await;
            let server_task = tokio::spawn(async move {
                server_recv(&mut server).await;
                server.send(0, &hello(2), true).await.unwrap();
                server_recv(&mut server).await;
                server.send(0, &srp_s_b(), true).await.unwrap();
                server_recv(&mut server).await;
                server.send(0, &auth_accept(), true).await.unwrap();
                server_recv(&mut server).await;
                server
                    .send(0, &announce(&[("a", b"AAA")], &dead), true)
                    .await
                    .unwrap();
                let request = requested(&server_recv(&mut server).await);
                server
                    .send(0, &media(&[("a", b"AAA")]), true)
                    .await
                    .unwrap();
                request
            });
            let got = timeout(LIMIT, async {
                while let Some(event) = client.next_event().await.unwrap() {
                    if let Event::MediaReceived {
                        name,
                        source: MediaSource::Server,
                        ..
                    } = event
                    {
                        return Some(name);
                    }
                }
                None
            })
            .await;
            assert_eq!(got, Ok(Some("a".to_string())));
            let request = timeout(LIMIT, server_task).await.unwrap().unwrap();
            assert_eq!(request, vec!["a".to_string()]);
        }
    }

    // ---- chat over the wire -------------------------------------------------

    /// The server's side of a join, up to the client being ready.
    async fn serve_join(server: &mut UdpTransport) {
        server_recv(server).await;
        server.send(0, &hello(2), true).await.unwrap();
        server_recv(server).await;
        server.send(0, &srp_s_b(), true).await.unwrap();
        server_recv(server).await;
        server.send(0, &auth_accept(), true).await.unwrap();
        server_recv(server).await; // Init2
        let empty_items = [0, 0, 0, 0, 0];
        let empty_nodes = [1, 0, 0, 0, 0, 0, 0];
        for (cmd, body) in [(0x3d, &empty_items[..]), (0x3a, &empty_nodes[..])] {
            let mut p = vec![0x00, cmd];
            let packed = ferris_luanti_proto::compress::zstd_compress(body);
            p.extend((packed.len() as u32).to_be_bytes());
            p.extend(packed);
            server.send(0, &p, true).await.unwrap();
        }
        // an announcement of no files
        let table = ferris_luanti_proto::compress::zstd_compress(&[0, 0, 0, 0]);
        let mut p = vec![0x00, 0x3c];
        p.extend((table.len() as u32).to_be_bytes());
        p.extend(table);
        p.extend([0, 0]);
        server.send(0, &p, true).await.unwrap();
        assert_eq!(server_recv(server).await[..2], [0x00, 0x43]); // CLIENT_READY
    }

    async fn server_says(server: &mut UdpTransport, message: &str) {
        let message = ferris_luanti_proto::message::ToClient::ChatMessage {
            kind: ferris_luanti_proto::message::ChatKind::Raw,
            sender: String::new(),
            message: message.into(),
            timestamp: 1,
        };
        server
            .send(0, &message.encode().unwrap(), true)
            .await
            .unwrap();
    }

    async fn server_shows(server: &mut UdpTransport, formname: &str, formspec: &str) {
        let message = ferris_luanti_proto::message::ToClient::ShowFormspec {
            formname: formname.into(),
            formspec: formspec.into(),
        };
        server
            .send(0, &message.encode().unwrap(), true)
            .await
            .unwrap();
    }

    /// The form name and the fields of the client's next form answer.
    async fn server_gets_fields(server: &mut UdpTransport) -> (String, Vec<(String, String)>) {
        let payload = server_recv(server).await;
        let mut r = ferris_luanti_proto::wire::Reader::new(&payload);
        assert_eq!(r.u16().unwrap(), 0x3c);
        let formname = r.text().unwrap();
        let fields = (0..r.u16().unwrap())
            .map(|_| {
                let name = r.text().unwrap();
                let value = String::from_utf8(r.long_string().unwrap().to_vec()).unwrap();
                (name, value)
            })
            .collect();
        (formname, fields)
    }

    fn quick() -> ReplyTiming {
        ReplyTiming {
            quiet: Duration::from_millis(200),
            limit: Duration::from_secs(5),
        }
    }

    #[tokio::test]
    async fn a_commands_replies_are_collected_and_no_event_is_lost() {
        let (mut client, mut server) = pair().await;
        let server_task = tokio::spawn(async move {
            serve_join(&mut server).await;
            assert_eq!(server_recv(&mut server).await[..2], [0x00, 0x32]);
            server_says(&mut server, "first").await;
            server_says(&mut server, "<bob> hi").await;
            server_says(&mut server, "-!- Invalid command usage.").await;
            server
        });
        client.wait_ready().await.unwrap();

        let reply = client.run_command("thing", "", quick()).await.unwrap();
        assert_eq!(reply.lines, ["first", "-!- Invalid command usage."]);
        assert_eq!(reply.failure, Some(CommandFailure::BadUsage));

        // every chat line is still there to be read, the player's too
        let mut seen = Vec::new();
        while seen.len() < 3 {
            if let Some(Event::Chat { message, .. }) = client.next_event().await.unwrap() {
                seen.push(message);
            }
        }
        assert_eq!(seen, ["first", "<bob> hi", "-!- Invalid command usage."]);
        server_task.await.unwrap();
    }

    const HELP: &str = "tablecolumns[color;tree;text;text]\
        table[0,0;9,9;list;#FFF,0,Command,Parameters,#7AF,0,*builtin*,,\
        #7F7,1,help,all,#BBB,1,ban,name;0]";

    #[tokio::test]
    async fn an_observer_sees_every_event_once_as_it_is_read() {
        let (mut client, mut server) = pair().await;
        let server_task = tokio::spawn(async move {
            serve_join(&mut server).await;
            assert_eq!(server_recv(&mut server).await[..2], [0x00, 0x32]);
            server_says(&mut server, "noted").await;
            server
        });
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let into = seen.clone();
        client.set_observer(move |session, event| {
            if let Event::Chat { message, .. } = event {
                into.lock()
                    .unwrap()
                    .push((session.state(), message.clone()));
            }
        });
        client.wait_ready().await.unwrap();
        client.run_command("thing", "", quick()).await.unwrap();
        // the line was held by run_command, and is read again here
        loop {
            if let Some(Event::Chat { .. }) = client.next_event().await.unwrap() {
                break;
            }
        }
        assert_eq!(*seen.lock().unwrap(), [(State::Ready, "noted".to_string())]);
        server_task.await.unwrap();
    }

    #[tokio::test]
    async fn searching_the_inventory_mod_reads_every_page() {
        use ferris_luanti_proto::message::ToClient;
        // page `n` of 2 of a search for "pick", with one item on it
        fn page(n: u32, item: &str) -> Vec<u8> {
            let formspec = format!(
                "label[0,0;Filter: pick]image_button[0,1;1,1;x.png;searchbutton;]\
                 image_button[0,2;1,1;;page_number;Page: {n} of 2;false;false;]\
                 item_image_button[0,3;1,1;{item};item_button_{item};]"
            );
            ToClient::InventoryFormspec(formspec).encode().unwrap()
        }
        let (mut client, mut server) = pair().await;
        let server_task = tokio::spawn(async move {
            serve_join(&mut server).await;
            let start =
                ToClient::InventoryFormspec("image_button[0,1;1,1;x.png;searchbutton;]".into());
            server
                .send(0, &start.encode().unwrap(), true)
                .await
                .unwrap();
            server_says(&mut server, "ready to search").await;
            let (formname, fields) = server_gets_fields(&mut server).await;
            assert_eq!(formname, "");
            assert_eq!(fields[0], ("searchbox".into(), "pick".into()));
            assert_eq!(fields[1].0, "searchbutton");
            server.send(0, &page(1, "stone"), true).await.unwrap();
            let (_, fields) = server_gets_fields(&mut server).await;
            assert_eq!(fields[0].0, "forward1");
            server.send(0, &page(2, "wood"), true).await.unwrap();
        });
        client.wait_ready().await.unwrap();
        while !matches!(client.next_event().await.unwrap(), Some(Event::Chat { .. })) {}

        let found = client
            .unified_inventory()
            .search_items("pick", quick())
            .await
            .unwrap();
        assert_eq!(found, ["stone", "wood"]);
        server_task.await.unwrap();
    }

    #[tokio::test]
    async fn a_server_without_the_inventory_mod_is_told_apart() {
        let (mut client, mut server) = pair().await;
        let server_task = tokio::spawn(async move {
            serve_join(&mut server).await;
            server
        });
        client.wait_ready().await.unwrap();
        let error = client
            .unified_inventory()
            .search_items("pick", quick())
            .await
            .unwrap_err();
        assert!(matches!(error, ClientError::Mod(ModError::NotAvailable)));
        server_task.await.unwrap();
    }

    #[tokio::test]
    async fn a_craft_page_without_the_plus_buttons_is_told_apart() {
        use ferris_luanti_proto::message::ToClient;
        let (mut client, mut server) = pair().await;
        let server_task = tokio::spawn(async move {
            serve_join(&mut server).await;
            // the inventory mod's craft page alone
            let page = ToClient::InventoryFormspec(
                "list[current_player;craft;0,0;3,3;]image_button[0,1;1,1;x.png;searchbutton;]"
                    .into(),
            );
            server.send(0, &page.encode().unwrap(), true).await.unwrap();
            server_says(&mut server, "go").await;
            server
        });
        client.wait_ready().await.unwrap();
        while !matches!(client.next_event().await.unwrap(), Some(Event::Chat { .. })) {}
        let error = client
            .unified_inventory()
            .craft_all(quick())
            .await
            .unwrap_err();
        assert!(matches!(error, ClientError::Mod(ModError::NotAvailable)));
        server_task.await.unwrap();
    }

    #[tokio::test]
    async fn recipes_that_are_read_are_announced_and_usages_are_not() {
        use ferris_luanti_proto::message::ToClient;
        fn page(role: &str) -> Vec<u8> {
            let formspec = format!(
                "image_button[0,1;1,1;x.png;searchbutton;]label[0,0;Crafting Guide]\
                 image[7,1;1,1;ui_crafting_arrow.png]\
                 textarea[0,0;9,1;;{role}: Stick (default:stick);]\
                 item_image_button[8,1;1,1;default:stick 4;81_item_button_default_58_stick;]\
                 textarea[7,2;3,1;;;Crafting]\
                 item_image_button[5,1;1,1;default:wood;51_item_button_group_58_wood;G]"
            );
            ToClient::InventoryFormspec(formspec).encode().unwrap()
        }
        let (mut client, mut server) = pair().await;
        let server_task = tokio::spawn(async move {
            serve_join(&mut server).await;
            server.send(0, &page("Result"), true).await.unwrap();
            server_says(&mut server, "go").await;
            // the usages: the page is turned round
            server_gets_fields(&mut server).await;
            server.send(0, &page("Ingredient"), true).await.unwrap();
        });
        let announced = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let into = announced.clone();
        client.set_observer(move |_, event| {
            if let Event::RecipesRead { item, recipes } = event {
                into.lock().unwrap().push((item.clone(), recipes.len()));
            }
        });
        client.wait_ready().await.unwrap();
        while !matches!(client.next_event().await.unwrap(), Some(Event::Chat { .. })) {}

        let mut inventory = client.unified_inventory();
        let recipes = inventory.recipes("default:stick", quick()).await.unwrap();
        inventory.usages("default:stick", quick()).await.unwrap();
        assert_eq!(
            *announced.lock().unwrap(),
            [("default:stick".to_string(), 1)]
        );
        loop {
            if let Some(Event::RecipesRead { recipes: read, .. }) =
                client.next_event().await.unwrap()
            {
                assert_eq!(read, recipes);
                break;
            }
        }
        server_task.await.unwrap();
    }

    #[tokio::test]
    async fn listing_commands_walks_every_row_of_the_help_form() {
        let (mut client, mut server) = pair().await;
        let server_task = tokio::spawn(async move {
            serve_join(&mut server).await;
            assert_eq!(server_recv(&mut server).await[..2], [0x00, 0x32]);
            server_shows(&mut server, HELP_FORMNAME, HELP).await;
            for (row, text) in [("CHG:3:1", "Get help"), ("CHG:4:1", "Ban")] {
                let (formname, fields) = server_gets_fields(&mut server).await;
                assert_eq!(formname, HELP_FORMNAME);
                assert_eq!(fields, [("list".to_string(), row.to_string())]);
                let shown = format!("{HELP}textarea[0,9;9,1;;;{text}]");
                server_shows(&mut server, HELP_FORMNAME, &shown).await;
            }
            // and the form is closed, as a player would
            let (_, fields) = server_gets_fields(&mut server).await;
            assert_eq!(fields, [("quit".to_string(), "true".to_string())]);
        });
        client.wait_ready().await.unwrap();

        let commands = client.list_commands(quick()).await.unwrap();
        let seen: Vec<_> = commands
            .iter()
            .map(|c| (c.name.as_str(), c.allowed, c.description.as_str()))
            .collect();
        assert_eq!(seen, [("help", true, "Get help"), ("ban", false, "Ban")]);
        server_task.await.unwrap();
    }

    #[tokio::test]
    async fn the_walk_stops_when_the_server_shows_something_else() {
        let (mut client, mut server) = pair().await;
        let server_task = tokio::spawn(async move {
            serve_join(&mut server).await;
            server_recv(&mut server).await;
            server_shows(&mut server, HELP_FORMNAME, HELP).await;
            server_gets_fields(&mut server).await;
            server_shows(&mut server, "mod:shop", "size[4,4]").await;
            // nothing more is sent for a form the server no longer shows
            let more = tokio::time::timeout(Duration::from_millis(500), server_recv(&mut server));
            assert!(more.await.is_err());
        });
        client.wait_ready().await.unwrap();

        let error = client.list_commands(quick()).await.unwrap_err();
        assert!(matches!(error, ClientError::Help(HelpError::Interrupted)));
        loop {
            if let Some(Event::ShowFormspec { formname, .. }) = client.next_event().await.unwrap() {
                assert_eq!(formname, "mod:shop");
                break;
            }
        }
        server_task.await.unwrap();
    }

    #[tokio::test]
    async fn chat_goes_out_and_comes_in() {
        use ferris_luanti_proto::message::{ChatKind, ToClient};

        let (mut client, mut server) = pair().await;
        let server_task = tokio::spawn(async move {
            serve_join(&mut server).await;

            // the client's chat: a line, then a command
            let mut got = Vec::new();
            for _ in 0..2 {
                let payload = server_recv(&mut server).await;
                let mut r = ferris_luanti_proto::wire::Reader::new(&payload);
                assert_eq!(r.u16().unwrap(), 0x32);
                got.push(r.wide_string().unwrap());
            }
            // and one back, the way the server broadcasts: raw, no sender
            let reply = ToClient::ChatMessage {
                kind: ChatKind::Raw,
                sender: String::new(),
                message: "<alice> hello".into(),
                timestamp: 99,
            };
            server
                .send(0, &reply.encode().unwrap(), true)
                .await
                .unwrap();
            while server.next().await.is_ok_and(|i| i.is_some()) {}
            got
        });

        // join, then chat
        timeout(LIMIT, async {
            while let Some(event) = client.next_event().await.unwrap() {
                if matches!(event, Event::Ready) {
                    break;
                }
            }
        })
        .await
        .unwrap();
        client.send_chat("hello").await.unwrap();
        client.send_command("status", "").await.unwrap();
        assert!(matches!(
            client.send_chat("two\nlines").await,
            Err(ClientError::Chat(ChatError::Newline))
        ));

        let heard = timeout(LIMIT, async {
            while let Some(event) = client.next_event().await.unwrap() {
                if let Event::Chat { message, kind, .. } = event {
                    return Some((kind, message));
                }
            }
            None
        })
        .await
        .unwrap();
        assert_eq!(heard, Some((ChatKind::Raw, "<alice> hello".to_string())));
        client.disconnect().await.unwrap();
        let sent = timeout(LIMIT, server_task).await.unwrap().unwrap();
        assert_eq!(sent, vec!["hello".to_string(), "/status".to_string()]);
    }
}
