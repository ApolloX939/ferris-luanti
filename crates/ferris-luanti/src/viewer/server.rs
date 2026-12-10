//! The bot's end of the link: accepting viewers and telling them what the
//! client holds.

use std::io::{self, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use ferris_luanti_session::client::{Client, Notify, Watcher};
use ferris_luanti_session::session::{AuthProvider, Event, Session, State};

use super::link::{Hello, Status, ToViewer, VERSION};

/// How long a connection may take to say its hello, and a viewer to take a
/// frame.
const PATIENCE: Duration = Duration::from_secs(10);

/// How many frames a viewer may fall behind before it is dropped.
const BACKLOG: usize = 4096;

/// How many connections may be saying hello at once.
const GREETINGS: usize = 16;

/// The media messages, which a viewer's copy has no use for.
const MEDIA: [[u8; 2]; 2] = [[0, 0x38], [0, 0x3c]];

/// Where viewers are accepted and what they must say.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Options {
    /// The address to listen at. The default takes viewers from this
    /// computer only, at a port the system picks.
    pub address: SocketAddr,
    /// The token a viewer must give; `None` has one made.
    pub token: Option<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            address: (Ipv4Addr::LOCALHOST, 0).into(),
            token: None,
        }
    }
}

/// The viewers of one bot. Dropping it closes them all and stops listening.
#[derive(Debug)]
pub struct Viewers {
    address: SocketAddr,
    shared: Arc<Shared>,
    accepting: Option<JoinHandle<()>>,
}

#[derive(Debug)]
struct Shared {
    token: String,
    hub: Mutex<Hub>,
    /// Rung when a viewer waits for its copy.
    wake: Arc<Notify>,
}

impl Shared {
    fn hub(&self) -> MutexGuard<'_, Hub> {
        // nothing is left half done by a panic that would matter to viewers
        self.hub.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Debug, Default)]
struct Hub {
    /// Let in, with no copy of the state yet.
    waiting: Vec<Viewer>,
    /// Told of what changes.
    watching: Vec<Viewer>,
    status: Status,
    activity: Option<String>,
    /// Where the bot was last said to be.
    player: Option<ToViewer>,
    /// Which watcher speaks for the bot; an older one is not listened to.
    watch: u64,
    greeting: usize,
    closed: bool,
}

impl Hub {
    /// Sends to every viewer, with a copy or not.
    fn tell_all(&mut self, frame: &ToViewer) {
        let bytes = Arc::new(encode(frame));
        self.waiting.retain(|viewer| viewer.send(&bytes));
        self.watching.retain(|viewer| viewer.send(&bytes));
    }

    /// Sends to the viewers that have a copy.
    fn tell_watching(&mut self, frame: &ToViewer) {
        let bytes = Arc::new(encode(frame));
        self.watching.retain(|viewer| viewer.send(&bytes));
    }

    fn set_status(&mut self, status: Status) {
        if status != self.status {
            self.status = status.clone();
            self.tell_all(&ToViewer::Status(status));
        }
    }
}

/// The queue of one viewer's thread. Dropping it ends the link once what is
/// queued has gone.
#[derive(Debug)]
struct Viewer(SyncSender<Arc<Vec<u8>>>);

impl Viewer {
    /// Whether the viewer is still there and keeping up.
    fn send(&self, bytes: &Arc<Vec<u8>>) -> bool {
        self.0.try_send(bytes.clone()).is_ok()
    }
}

/// The frame's bytes.
fn encode(frame: &ToViewer) -> Vec<u8> {
    let mut bytes = Vec::new();
    // a frame too long to say is left out
    if frame.write(&mut bytes).is_err() {
        bytes.clear();
    }
    bytes
}

impl Viewers {
    /// Starts accepting viewers.
    pub fn listen(options: Options) -> io::Result<Self> {
        let token = match options.token {
            Some(token) => token,
            None => new_token()?,
        };
        let listener = TcpListener::bind(options.address)?;
        let address = listener.local_addr()?;
        let shared = Arc::new(Shared {
            token,
            hub: Mutex::default(),
            wake: Arc::default(),
        });
        let accepting = thread::Builder::new().name("viewers".into()).spawn({
            let shared = shared.clone();
            move || accept(&listener, &shared)
        })?;
        Ok(Self {
            address,
            shared,
            accepting: Some(accepting),
        })
    }

    /// Where it listens.
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// What a viewer must give to be accepted.
    pub fn token(&self) -> &str {
        &self.shared.token
    }

    /// Shows viewers what `client` holds from now on, in place of any
    /// watcher it had and any client watched before.
    pub fn watch<A: AuthProvider + 'static>(&self, client: &mut Client<A>) {
        client.set_watcher(self.watcher());
        // those already waiting are not left until something happens
        self.shared.wake.notify_one();
    }

    fn watcher(&self) -> Watch {
        let mut hub = self.shared.hub();
        hub.watch += 1;
        let number = hub.watch;
        let mut watching = std::mem::take(&mut hub.watching);
        hub.waiting.append(&mut watching);
        hub.player = None;
        hub.set_status(Status::Connecting);
        Watch {
            shared: self.shared.clone(),
            number,
        }
    }

    /// Tells viewers what the bot is doing, in the program's words.
    pub fn activity(&self, text: &str) {
        let mut hub = self.shared.hub();
        hub.activity = Some(text.into());
        hub.tell_all(&ToViewer::Activity(text.into()));
    }
}

impl Drop for Viewers {
    fn drop(&mut self) {
        {
            let mut hub = self.shared.hub();
            hub.closed = true;
            hub.waiting.clear();
            hub.watching.clear();
        }
        // the listener waits for a connection before it sees it is closed
        let mut to = self.address;
        if to.ip().is_unspecified() {
            to.set_ip(match to.ip() {
                IpAddr::V4(_) => Ipv4Addr::LOCALHOST.into(),
                IpAddr::V6(_) => Ipv6Addr::LOCALHOST.into(),
            });
        }
        if TcpStream::connect_timeout(&to, PATIENCE).is_ok()
            && let Some(accepting) = self.accepting.take()
        {
            let _ = accepting.join();
        }
    }
}

fn new_token() -> io::Result<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(io::Error::other)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Whether the two are the same, taking as long for a near miss as for a far
/// one.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0, |differ, (a, b)| differ | (a ^ b))
            == 0
}

fn accept(listener: &TcpListener, shared: &Arc<Shared>) {
    for stream in listener.incoming() {
        let mut hub = shared.hub();
        if hub.closed {
            return;
        }
        let Ok(stream) = stream else {
            drop(hub);
            thread::sleep(Duration::from_millis(100));
            continue;
        };
        if hub.greeting >= GREETINGS {
            continue;
        }
        hub.greeting += 1;
        drop(hub);
        let theirs = shared.clone();
        let spawned = thread::Builder::new()
            .name("viewer".into())
            .spawn(move || serve(stream, &theirs));
        if spawned.is_err() {
            shared.hub().greeting -= 1;
        }
    }
}

/// One connection, from its hello to its end.
fn serve(mut stream: TcpStream, shared: &Shared) {
    let queue = greet(&mut stream, shared);
    shared.hub().greeting -= 1;
    if let Ok(Some(queue)) = queue {
        for bytes in queue {
            if stream.write_all(&bytes).is_err() {
                break;
            }
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
}

/// Takes the hello and, if it will do, puts the viewer among those waiting.
fn greet(stream: &mut TcpStream, shared: &Shared) -> io::Result<Option<Receiver<Arc<Vec<u8>>>>> {
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    stream.set_nodelay(true)?;
    let hello = Hello::read(stream)?;
    let refused = if hello.version != VERSION {
        Some("the viewer and the bot are of different versions")
    } else if !same(&hello.token, &shared.token) {
        Some("wrong token")
    } else {
        None
    };
    if let Some(why) = refused {
        ToViewer::Refused(why.into()).write(stream)?;
        return Ok(None);
    }
    let (to, queue) = sync_channel(BACKLOG);
    let viewer = Viewer(to);
    let mut hub = shared.hub();
    if hub.closed {
        return Ok(None);
    }
    viewer.send(&Arc::new(encode(&ToViewer::Status(hub.status.clone()))));
    if let Some(activity) = &hub.activity {
        viewer.send(&Arc::new(encode(&ToViewer::Activity(activity.clone()))));
    }
    hub.waiting.push(viewer);
    drop(hub);
    shared.wake.notify_one();
    Ok(Some(queue))
}

/// What the client calls.
struct Watch {
    shared: Arc<Shared>,
    number: u64,
}

impl Watch {
    /// The hub, unless another watcher has taken over.
    fn hub(&self) -> Option<MutexGuard<'_, Hub>> {
        Some(self.shared.hub()).filter(|hub| hub.watch == self.number)
    }

    fn over(&self) {
        if let Some(mut hub) = self.hub()
            && !matches!(hub.status, Status::Denied(_))
        {
            hub.set_status(Status::Closed);
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // the client is gone
        self.over();
    }
}

/// Where the bot is, as a viewer is told.
fn player<A: AuthProvider>(session: &Session<A>) -> Option<ToViewer> {
    let player = session.player();
    let position = player.position()?;
    Some(ToViewer::Player {
        position: [position.x, position.y, position.z],
        pitch: player.pitch(),
        yaw: player.yaw(),
        wield_index: player.wield_index(),
    })
}

/// The frames that give a viewer the state as it is, if there is one to
/// give.
fn copy<A: AuthProvider>(session: &Session<A>, now: Duration) -> Option<Vec<u8>> {
    if !matches!(session.state(), State::Joining | State::Ready) {
        return None;
    }
    let mut bytes = encode(&ToViewer::Welcome {
        player_name: session.player_name().into(),
        protocol: session.server_protocol()?,
    });
    for message in session.snapshot(now) {
        // what cannot be written is left out
        if let Ok(message) = message.encode() {
            bytes.extend(encode(&ToViewer::Message(message)));
        }
    }
    if let Some(player) = player(session) {
        bytes.extend(encode(&player));
    }
    Some(bytes)
}

impl<A: AuthProvider> Watcher<A> for Watch {
    fn restarted(&mut self) {
        if let Some(mut hub) = self.hub() {
            let mut watching = std::mem::take(&mut hub.watching);
            hub.waiting.append(&mut watching);
            hub.player = None;
        }
    }

    fn received(&mut self, _: &Session<A>, payload: &[u8]) {
        if MEDIA.iter().any(|command| payload.starts_with(command)) {
            return;
        }
        if let Some(mut hub) = self.hub()
            && !hub.watching.is_empty()
        {
            hub.tell_watching(&ToViewer::Payload(payload.to_vec()));
        }
    }

    fn event(&mut self, _: &Session<A>, event: &Event) {
        let Some(mut hub) = self.hub() else {
            return;
        };
        let status = match event {
            Event::Ready => Status::Playing,
            Event::Died => Status::Died,
            Event::HealthChanged { hp, .. } if *hp > 0 && hub.status == Status::Died => {
                Status::Playing
            }
            Event::Reconnecting { .. } => Status::Reconnecting,
            Event::Denied {
                reason,
                custom_reason,
                ..
            } => Status::Denied(if custom_reason.is_empty() {
                format!("{reason:?}")
            } else {
                custom_reason.clone()
            }),
            Event::Disconnecting => Status::Closed,
            _ => return,
        };
        hub.set_status(status);
    }

    fn changed(&mut self, session: &Session<A>, now: Duration) {
        let Some(mut hub) = self.hub() else {
            return;
        };
        // a client watched after its join never says it became ready
        if hub.status == Status::Connecting && session.state() == State::Ready {
            hub.set_status(if session.player().hp() == Some(0) {
                Status::Died
            } else {
                Status::Playing
            });
        }
        let here = player(session);
        if here != hub.player {
            if let Some(here) = &here {
                hub.tell_watching(here);
            }
            hub.player = here;
        }
        if !hub.waiting.is_empty()
            && let Some(bytes) = copy(session, now)
        {
            let bytes = Arc::new(bytes);
            let mut waiting = std::mem::take(&mut hub.waiting);
            waiting.retain(|viewer| viewer.send(&bytes));
            hub.watching.append(&mut waiting);
        }
    }

    fn ended(&mut self) {
        self.over();
    }

    fn wake(&self) -> Arc<Notify> {
        self.shared.wake.clone()
    }
}

#[cfg(test)]
mod tests {
    use ferris_luanti_proto::message::ToClient;
    use ferris_luanti_proto::wire::V3f;
    use ferris_luanti_session::session::{Mirror, NoLogin};

    use super::*;
    use crate::viewer::link::{Status, ToViewer};
    use crate::viewer::{Incoming, connect};

    const NOW: Duration = Duration::ZERO;

    /// A session to be watched: a mirror's, which needs no server.
    fn bot() -> Mirror {
        let mut bot = Mirror::new("ada", 51, NOW).unwrap();
        bot.apply(ToClient::Breath(7), NOW).unwrap();
        bot.place(
            V3f {
                x: 1.0,
                y: 2.0,
                z: 3.0,
            },
            0.0,
            90.0,
            0,
        );
        bot
    }

    fn listen() -> Viewers {
        Viewers::listen(Options::default()).unwrap()
    }

    fn next(from: &mut Incoming) -> ToViewer {
        from.next_frame().unwrap()
    }

    /// A viewer that has been let in and has heard the status.
    fn viewer(viewers: &Viewers) -> Incoming {
        let mut viewer = connect(viewers.address(), viewers.token()).unwrap();
        assert_eq!(next(&mut viewer), ToViewer::Status(Status::Connecting));
        viewer
    }

    fn look(watch: &mut Watch, bot: &Mirror) {
        Watcher::<NoLogin>::changed(watch, bot.session(), NOW);
    }

    /// Reads the copy a viewer is given at the start, down to the position.
    fn copy(viewer: &mut Incoming) -> Vec<ToClient> {
        assert_eq!(
            next(viewer),
            ToViewer::Welcome {
                player_name: "ada".into(),
                protocol: 51
            }
        );
        let mut messages = Vec::new();
        loop {
            match next(viewer) {
                ToViewer::Message(bytes) => messages.push(ToClient::decode(&bytes).unwrap()),
                ToViewer::Player { yaw, .. } => {
                    assert_eq!(yaw, 90.0);
                    return messages;
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn by_default_only_this_computer_gets_in_with_a_made_token() {
        let (a, b) = (listen(), listen());
        assert!(a.address().ip().is_loopback());
        assert_ne!(a.address().port(), 0);
        assert!(a.token().len() >= 32, "{}", a.token());
        assert_ne!(a.token(), b.token());
        let chosen = Viewers::listen(Options {
            token: Some("mine".into()),
            ..Options::default()
        })
        .unwrap();
        assert_eq!(chosen.token(), "mine");
    }

    #[test]
    fn a_wrong_token_is_refused() {
        let viewers = listen();
        let mut stranger = connect(viewers.address(), "guess").unwrap();
        assert!(matches!(next(&mut stranger), ToViewer::Refused(_)));
        assert!(stranger.next_frame().is_err());
    }

    #[test]
    fn a_viewer_gets_the_state_as_it_is_and_then_what_changes() {
        let viewers = listen();
        let mut watch = viewers.watcher();
        let mut bot = bot();
        viewers.activity("resting");
        let mut first = viewer(&viewers);
        assert_eq!(next(&mut first), ToViewer::Activity("resting".into()));
        look(&mut watch, &bot);
        assert!(copy(&mut first).contains(&ToClient::Breath(7)));

        // the server's messages go on as they came, but not the media
        let hp = ToClient::Breath(3).encode().unwrap();
        Watcher::<NoLogin>::received(&mut watch, bot.session(), &[0, 0x38, 0]);
        Watcher::<NoLogin>::received(&mut watch, bot.session(), &hp);
        assert_eq!(next(&mut first), ToViewer::Payload(hp));
        // the bot's own moves are sent when they happen, once
        look(&mut watch, &bot);
        bot.place(V3f::default(), 5.0, 90.0, 2);
        look(&mut watch, &bot);
        look(&mut watch, &bot);
        viewers.activity("walking");
        assert!(matches!(
            next(&mut first),
            ToViewer::Player { wield_index: 2, .. }
        ));
        assert_eq!(next(&mut first), ToViewer::Activity("walking".into()));

        // a second viewer gets the state of now
        let mut second = viewer(&viewers);
        assert_eq!(next(&mut second), ToViewer::Activity("walking".into()));
        look(&mut watch, &bot);
        copy(&mut second);
    }

    #[test]
    fn viewers_hear_how_the_connection_is_and_start_over_with_a_new_one() {
        let viewers = listen();
        let mut watch = viewers.watcher();
        let bot = bot();
        let mut viewer = viewer(&viewers);
        look(&mut watch, &bot);
        copy(&mut viewer);
        let mut tell = |event: Event| {
            Watcher::<NoLogin>::event(&mut watch, bot.session(), &event);
        };
        tell(Event::Ready);
        tell(Event::Died);
        tell(Event::HealthChanged {
            hp: 20,
            damage_effect: false,
        });
        for status in [Status::Playing, Status::Died, Status::Playing] {
            assert_eq!(next(&mut viewer), ToViewer::Status(status));
        }
        Watcher::<NoLogin>::restarted(&mut watch);
        look(&mut watch, &bot);
        copy(&mut viewer);
        Watcher::<NoLogin>::ended(&mut watch);
        assert_eq!(next(&mut viewer), ToViewer::Status(Status::Closed));
    }

    #[test]
    fn a_bot_that_had_joined_before_it_was_watched_is_playing() {
        let viewers = listen();
        let mut watch = viewers.watcher();
        let mut bot = bot();
        // everything a join waits for
        for message in [
            ToClient::ItemDef {
                data: vec![0, 0, 0, 0, 0],
            },
            ToClient::NodeDef {
                data: vec![1, 0, 0, 0, 0, 0, 0],
            },
            ToClient::AnnounceMedia {
                files: Vec::new(),
                remote_servers: String::new(),
            },
        ] {
            bot.apply(message, NOW).unwrap();
        }
        let mut viewer = viewer(&viewers);
        look(&mut watch, &bot);
        assert_eq!(next(&mut viewer), ToViewer::Status(Status::Playing));
        copy(&mut viewer);
    }

    #[test]
    fn dropping_the_viewers_closes_them_and_stops_listening() {
        let viewers = listen();
        let mut viewer = viewer(&viewers);
        let address = viewers.address();
        drop(viewers);
        assert!(viewer.next_frame().is_err());
        assert!(connect(address, "").is_err());
    }
}
