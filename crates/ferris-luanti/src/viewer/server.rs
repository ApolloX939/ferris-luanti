//! The bot's end of the link: accepting viewers and telling them what the
//! client holds.

use std::collections::{HashSet, VecDeque};
use std::io::{self, BufReader, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use ferris_luanti_proto::wire::V3s16;
use ferris_luanti_session::client::{Client, Notify, Watcher};
use ferris_luanti_session::media_cache::MediaCache;
use ferris_luanti_session::session::{AuthProvider, Event, Session, ShownForm, State};

use super::drive::{Deed, Drive, STEP, Wishes};
use super::hands::Hands;
use super::link::{Control, Dig, Hello, Menu, Status, ToBot, ToViewer, VERSION};
use super::seal::{self, SealedRead, SealedWrite};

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
    /// The form last said to be open.
    form: Option<Menu>,
    /// Which watcher speaks for the bot; an older one is not listened to.
    watch: u64,
    rule: Rule,
    /// What the viewer in control has asked, and which that is.
    wishes: Wishes,
    wisher: Option<u64>,
    /// The dig the viewers were last told of: its node and its start.
    digging: Option<(V3s16, Duration)>,
    /// The number the last viewer was given.
    viewers: u64,
    greeting: usize,
    closed: bool,
    /// The bot's media cache, and the files in it that are its server's.
    cache: Option<Arc<dyn MediaCache>>,
    files: HashSet<[u8; 20]>,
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

    /// Tells the viewers whose control has changed how it stands now.
    fn tell_control(&mut self) {
        let rule = self.rule;
        // what one asked is not done once control has left it
        if std::mem::replace(&mut self.wisher, rule.holder) != rule.holder {
            self.wishes = Wishes::default();
        }
        for viewers in [&mut self.waiting, &mut self.watching] {
            viewers.retain_mut(|viewer| {
                let control = rule.of(viewer.number, viewer.local);
                control == std::mem::replace(&mut viewer.told, control)
                    || viewer.send(&Arc::new(encode(&ToViewer::Control(control))))
            });
        }
    }

    /// Forgets a viewer that has gone.
    fn left(&mut self, number: u64) {
        self.waiting.retain(|viewer| viewer.number != number);
        self.watching.retain(|viewer| viewer.number != number);
        self.rule.give(number);
        self.tell_control();
    }

    fn set_status(&mut self, status: Status) {
        if status != self.status {
            self.status = status.clone();
            self.tell_all(&ToViewer::Status(status));
        }
    }
}

/// How many lines of chat may wait to be said.
const LINES: usize = 8;

/// The most moves and answers kept for the bot to get to, more than a drag
/// over a whole inventory makes.
const DEEDS: usize = 256;

/// Who may control the bot, and who does.
#[derive(Debug, Clone, Copy, Default)]
struct Rule {
    allowed: bool,
    /// Whether it ever was: off is not the same as never.
    once_allowed: bool,
    made_token: bool,
    /// The number of the viewer that has control.
    holder: Option<u64>,
}

impl Rule {
    /// How it stands for a viewer, `local` if it is on this computer.
    fn of(&self, number: u64, local: bool) -> Control {
        if !self.allowed {
            if self.once_allowed {
                Control::Off
            } else {
                Control::WatchOnly
            }
        } else if !local && !self.made_token {
            Control::NotFromHere
        } else {
            match self.holder {
                Some(holder) if holder == number => Control::Yours,
                Some(_) => Control::Taken,
                None => Control::Free,
            }
        }
    }

    fn allow(&mut self, allowed: bool) {
        self.allowed = allowed;
        self.once_allowed |= allowed;
        if !allowed {
            self.holder = None;
        }
    }

    fn take(&mut self, number: u64, local: bool) {
        if self.of(number, local) == Control::Free {
            self.holder = Some(number);
        }
    }

    fn give(&mut self, number: u64) {
        if self.holder == Some(number) {
            self.holder = None;
        }
    }
}

/// What a viewer's thread is given to do.
#[derive(Debug)]
enum Out {
    /// Frames to send.
    Frames(Arc<Vec<u8>>),
    /// Files the viewer asked for.
    Files(Vec<[u8; 20]>),
}

/// The queue of one viewer's thread. Dropping it ends the link once what is
/// queued has gone; the thread that reads the viewer's requests holds it only
/// weakly.
#[derive(Debug)]
struct Viewer {
    queue: Arc<SyncSender<Out>>,
    number: u64,
    /// Whether it is on this computer.
    local: bool,
    /// How it was last told control stands.
    told: Control,
}

impl Viewer {
    /// Whether the viewer is still there and keeping up.
    fn send(&self, bytes: &Arc<Vec<u8>>) -> bool {
        self.queue.try_send(Out::Frames(bytes.clone())).is_ok()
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
        let made_token = options.token.is_none();
        let token = match options.token {
            Some(token) => token,
            None => new_token()?,
        };
        let listener = TcpListener::bind(options.address)?;
        let address = listener.local_addr()?;
        let shared = Arc::new(Shared {
            token,
            hub: Mutex::new(Hub {
                rule: Rule {
                    made_token,
                    ..Rule::default()
                },
                ..Hub::default()
            }),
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
        let server = client.transport().peer_addr().ok();
        client.set_watcher(self.watcher(server.map(|at| at.to_string())));
        // those already waiting are not left until something happens
        self.shared.wake.notify_one();
    }

    fn watcher(&self, server: Option<String>) -> Watch {
        let mut hub = self.shared.hub();
        hub.watch += 1;
        let number = hub.watch;
        let mut watching = std::mem::take(&mut hub.watching);
        hub.waiting.append(&mut watching);
        hub.player = None;
        hub.form = None;
        hub.set_status(Status::Connecting);
        Watch {
            shared: self.shared.clone(),
            number,
            server,
            drive: Drive::default(),
            hands: Hands::default(),
        }
    }

    /// Allows a viewer to take control of the bot, or turns that off, which
    /// takes it from whoever has it. It is off until allowed. A viewer on
    /// another computer may only take it if the library made the token.
    pub fn allow_control(&self, allowed: bool) {
        let mut hub = self.shared.hub();
        hub.rule.allow(allowed);
        hub.tell_control();
        drop(hub);
        self.shared.wake.notify_one();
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
fn serve(mut stream: TcpStream, shared: &Arc<Shared>) {
    let queue = greet(&mut stream, shared);
    shared.hub().greeting -= 1;
    if let Ok(Some(mut viewer)) = queue
        && listen_to(viewer.from, viewer.requests, viewer.number, shared.clone()).is_ok()
    {
        let _ = send(&mut viewer.to, &viewer.queue, shared);
    }
    // ends the thread that listens, too
    let _ = stream.shutdown(Shutdown::Both);
}

/// Passes on what the viewer asks, on a thread of its own: it may ask while
/// it is being sent to.
fn listen_to(
    mut from: From,
    to: Weak<SyncSender<Out>>,
    number: u64,
    shared: Arc<Shared>,
) -> io::Result<()> {
    // a viewer that has nothing to ask says nothing
    from.get_ref().get_ref().set_read_timeout(None)?;
    thread::Builder::new()
        .name("viewer requests".into())
        .spawn(move || {
            while let Ok(request) = ToBot::read(&mut from) {
                match request {
                    ToBot::Want(files) => match to.upgrade() {
                        Some(to) if to.send(Out::Files(files)).is_ok() => {}
                        _ => break,
                    },
                    ToBot::Control(take) => ask_control(&shared, number, take),
                    ToBot::Look { pitch, yaw } if pitch.is_finite() && yaw.is_finite() => {
                        wish(&shared, number, |wishes| wishes.look = Some((pitch, yaw)));
                    }
                    ToBot::Look { .. } => {}
                    ToBot::Move(moves) => wish(&shared, number, |wishes| wishes.moves = moves),
                    ToBot::Buttons { dig, place } => wish(&shared, number, |wishes| {
                        // a press is kept until acted on, however short
                        let buttons = &mut wishes.buttons;
                        buttons.dig_pressed |= dig && !buttons.dig;
                        buttons.place_pressed |= place && !buttons.place;
                        (buttons.dig, buttons.place) = (dig, place);
                    }),
                    ToBot::Wield(slot) => {
                        wish(&shared, number, |wishes| wishes.wield = Some(slot));
                    }
                    ToBot::Inventory(action) => wish(&shared, number, |wishes| {
                        queue(wishes, Deed::Inventory(action));
                    }),
                    ToBot::Answer { form, fields } => wish(&shared, number, |wishes| {
                        queue(wishes, Deed::Answer { form, fields });
                    }),
                    ToBot::Chat(line) => wish(&shared, number, |wishes| {
                        if wishes.chat.len() < LINES {
                            wishes.chat.push_back(line);
                        }
                    }),
                }
            }
            shared.hub().left(number);
            shared.wake.notify_one();
        })?;
    Ok(())
}

/// Gives a viewer control if it may have it, or takes it back.
fn ask_control(shared: &Shared, number: u64, take: bool) {
    let mut hub = shared.hub();
    let viewer = hub.waiting.iter().chain(&hub.watching);
    let Some(local) = viewer
        .filter(|viewer| viewer.number == number)
        .map(|viewer| viewer.local)
        .next()
    else {
        return;
    };
    if take {
        hub.rule.take(number, local);
    } else {
        hub.rule.give(number);
    }
    hub.tell_control();
    drop(hub);
    // the keys may have been let go
    shared.wake.notify_one();
}

/// Puts by what is to be done with items or a form, up to a limit.
fn queue(wishes: &mut Wishes, deed: Deed) {
    if wishes.deeds.len() < DEEDS {
        wishes.deeds.push_back(deed);
    }
}

/// Takes note of what the viewer asks of the bot, if it has control.
fn wish(shared: &Shared, number: u64, note: impl FnOnce(&mut Wishes)) {
    let mut hub = shared.hub();
    if hub.rule.holder == Some(number) {
        note(&mut hub.wishes);
        drop(hub);
        shared.wake.notify_one();
    }
}

/// Sends what is queued, and between that the files asked for, one at a time.
fn send(to: &mut To, queue: &Receiver<Out>, shared: &Shared) -> io::Result<()> {
    let mut wanted = VecDeque::new();
    loop {
        let next = match queue.try_recv() {
            Ok(next) => Some(next),
            Err(TryRecvError::Disconnected) => return Ok(()),
            Err(TryRecvError::Empty) if wanted.is_empty() => match queue.recv() {
                Ok(next) => Some(next),
                Err(_) => return Ok(()),
            },
            Err(TryRecvError::Empty) => None,
        };
        match next {
            Some(Out::Frames(bytes)) => to.write_all(&bytes)?,
            Some(Out::Files(files)) => wanted.extend(files),
            None => {
                if let Some(file) = wanted.pop_front().and_then(|sha1| file(shared, sha1)) {
                    to.write_all(&encode(&file))?;
                }
            }
        }
    }
}

/// The file with this hash, if it is the server's and still in the cache.
fn file(shared: &Shared, sha1: [u8; 20]) -> Option<ToViewer> {
    let cache = {
        let hub = shared.hub();
        hub.files.contains(&sha1).then(|| hub.cache.clone())??
    };
    // read with the hub free: the disk may be slow
    let data = cache.get(&sha1)?;
    Some(ToViewer::File { sha1, data })
}

/// What comes from a viewer, and what goes to it.
type From = SealedRead<BufReader<TcpStream>>;
type To = SealedWrite<TcpStream>;

/// What a viewer that has been let in is served from.
struct LetIn {
    /// What to send.
    queue: Receiver<Out>,
    /// A way to add to it.
    requests: Weak<SyncSender<Out>>,
    number: u64,
    from: From,
    to: To,
}

/// Greets a viewer and, if it will do, puts it among those waiting.
fn greet(stream: &mut TcpStream, shared: &Shared) -> io::Result<Option<LetIn>> {
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    stream.set_nodelay(true)?;
    let local = stream.peer_addr()?.ip().to_canonical().is_loopback();
    let Some(keys) = seal::answer(&mut &*stream, &mut &*stream, &shared.token)? else {
        return Ok(None);
    };
    let (mut from, to) = keys.split(BufReader::new(stream.try_clone()?), stream.try_clone()?);
    // a greeting alone may be an old one sent again: only one with the token
    // can seal this
    if Hello::read(&mut from)?.version != VERSION {
        return Ok(None);
    }
    let (sender, queue) = sync_channel(BACKLOG);
    let mut hub = shared.hub();
    if hub.closed {
        return Ok(None);
    }
    hub.viewers += 1;
    let number = hub.viewers;
    let viewer = Viewer {
        queue: Arc::new(sender),
        number,
        local,
        told: Control::default(),
    };
    let requests = Arc::downgrade(&viewer.queue);
    viewer.send(&Arc::new(encode(&ToViewer::Status(hub.status.clone()))));
    if let Some(activity) = &hub.activity {
        viewer.send(&Arc::new(encode(&ToViewer::Activity(activity.clone()))));
    }
    hub.waiting.push(viewer);
    hub.tell_control();
    drop(hub);
    shared.wake.notify_one();
    Ok(Some(LetIn {
        queue,
        requests,
        number,
        from,
        to,
    }))
}

/// What the client calls.
struct Watch {
    shared: Arc<Shared>,
    number: u64,
    /// The address of the watched client's server.
    server: Option<String>,
    /// The walking a viewer has the bot do.
    drive: Drive,
    /// What its mouse buttons have it do.
    hands: Hands,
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
        noclip: session.noclip(),
    })
}

/// The dig a bot has under way, as a viewer is told.
fn dig<A: AuthProvider>(session: &Session<A>, now: Duration) -> Option<Dig> {
    let dig = session.digging()?;
    Some(Dig {
        position: [dig.pos.x, dig.pos.y, dig.pos.z],
        so_far: now.saturating_sub(dig.started).as_secs_f32(),
        takes: dig.takes.as_secs_f32(),
    })
}

/// The form a bot has open, as a viewer is told.
fn menu<A: AuthProvider>(session: &Session<A>) -> Option<Menu> {
    Some(match session.shown_form()? {
        ShownForm::Server { formname, formspec } => Menu::Server {
            formname: formname.clone(),
            formspec: formspec.clone(),
        },
        ShownForm::Node { pos } => Menu::Node {
            position: [pos.x, pos.y, pos.z],
        },
    })
}

/// The frames that give a viewer the state as it is, if there is one to
/// give.
fn copy<A: AuthProvider>(
    session: &Session<A>,
    server: Option<&str>,
    now: Duration,
) -> Option<Vec<u8>> {
    // once the join is over, every file the server has is known
    if session.state() != State::Ready {
        return None;
    }
    let mut bytes = encode(&ToViewer::Welcome {
        player_name: session.player_name().into(),
        protocol: session.server_protocol()?,
        server: server.map(String::from),
    });
    let files = session.media_cache().map(|_| {
        session
            .media_files()
            .iter()
            .map(|(name, sha1)| (name.clone(), *sha1))
            .collect()
    });
    bytes.extend(encode(&ToViewer::Media(files)));
    for message in session.snapshot(now) {
        // what cannot be written is left out
        if let Ok(message) = message.encode() {
            bytes.extend(encode(&ToViewer::Message(message)));
        }
    }
    if let Some(player) = player(session) {
        bytes.extend(encode(&player));
    }
    if let Some(form) = menu(session) {
        bytes.extend(encode(&ToViewer::Form(Some(form))));
    }
    if let Some(dig) = dig(session, now) {
        bytes.extend(encode(&ToViewer::Digging(Some(dig))));
    }
    Some(bytes)
}

impl<A: AuthProvider> Watcher<A> for Watch {
    fn restarted(&mut self) {
        self.drive = Drive::default();
        if let Some(mut hub) = self.hub() {
            let mut watching = std::mem::take(&mut hub.watching);
            hub.waiting.append(&mut watching);
            hub.player = None;
            hub.form = None;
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
        let form = menu(session);
        if form != hub.form {
            hub.tell_watching(&ToViewer::Form(form.clone()));
            hub.form = form;
        }
        if !hub.waiting.is_empty()
            && let Some(bytes) = copy(session, self.server.as_deref(), now)
        {
            hub.cache = session.media_cache().cloned();
            hub.files = session.media_files().values().copied().collect();
            let bytes = Arc::new(bytes);
            let mut waiting = std::mem::take(&mut hub.waiting);
            waiting.retain(|viewer| viewer.send(&bytes));
            hub.watching.append(&mut waiting);
        }
    }

    fn ended(&mut self) {
        self.over();
    }

    fn act(&mut self, session: &mut Session<A>, now: Duration) -> Option<Duration> {
        let mut wishes = {
            let mut hub = self.hub()?;
            let wishes = Wishes {
                moves: hub.wishes.moves,
                look: hub.wishes.look.take(),
                chat: std::mem::take(&mut hub.wishes.chat),
                buttons: hub.wishes.buttons,
                wield: hub.wishes.wield.take(),
                deeds: std::mem::take(&mut hub.wishes.deeds),
                controlled: hub.rule.holder.is_some(),
            };
            let buttons = &mut hub.wishes.buttons;
            (buttons.dig_pressed, buttons.place_pressed) = (false, false);
            wishes
        };
        // with the hub free: viewers are not to wait for the bot's physics
        let walk = self.drive.act(session, &mut wishes, now);
        if let Some(slot) = wishes.wield {
            self.hands.let_go(session);
            // a slot the hotbar does not have is not taken
            let _ = session.set_wield_index(slot);
        }
        // after the head and the feet, which move what is pointed at
        let busy = self.hands.act(session, wishes.buttons, now);
        // the program's digs as much as the viewer's
        let under_way = session.digging().map(|dig| (dig.pos, dig.started));
        if let Some(mut hub) = self.hub()
            && hub.digging != under_way
        {
            hub.digging = under_way;
            hub.tell_watching(&ToViewer::Digging(dig(session, now)));
        }
        walk.into_iter().chain(busy.then(|| now + STEP)).min()
    }

    fn wake(&self) -> Arc<Notify> {
        self.shared.wake.clone()
    }
}

#[cfg(test)]
mod tests {
    use ferris_luanti_proto::message::{
        AuthMethods, LATEST_PROTOCOL_VERSION, MediaAnnouncement, ToClient, ToServer,
    };
    use ferris_luanti_proto::wire::V3f;
    use ferris_luanti_session::media_cache::{MediaCache, MemoryMediaCache, sha1_of};
    use ferris_luanti_session::session::{AuthError, Config, Mechanism, Mirror, NoLogin};

    use std::io::Read;

    use super::*;
    use crate::viewer::link::{Control, Menu, Moves, Status, ToBot, ToViewer};
    use crate::viewer::{Incoming, connect};

    const NOW: Duration = Duration::ZERO;

    /// A session to be watched: a mirror's, which needs no server.
    fn bot() -> Mirror {
        let mut bot = Mirror::new("ada", 51, NOW).unwrap();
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
            ToClient::Breath(7),
        ] {
            bot.apply(message, NOW).unwrap();
        }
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
        assert!(matches!(next(&mut viewer), ToViewer::Status(_)));
        viewer
    }

    fn look(watch: &mut Watch, bot: &Mirror) {
        Watcher::<NoLogin>::changed(watch, bot.session(), NOW);
    }

    /// Reads the copy a viewer is given at the start, down to the position.
    fn copy(viewer: &mut Incoming) -> Vec<ToClient> {
        let mut first = next(viewer);
        if first == ToViewer::Status(Status::Playing) {
            first = next(viewer);
        }
        assert_eq!(
            first,
            ToViewer::Welcome {
                player_name: "ada".into(),
                protocol: 51,
                server: None,
            }
        );
        // a mirror's session keeps no media
        assert_eq!(next(viewer), ToViewer::Media(None));
        let mut messages = Vec::new();
        loop {
            match next(viewer) {
                ToViewer::Message(bytes) => messages.push(ToClient::decode(&bytes).unwrap()),
                ToViewer::Form(_) => {}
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

    fn heard(viewer: &mut Incoming, control: Control) {
        assert_eq!(next(viewer), ToViewer::Control(control));
    }

    #[test]
    fn one_viewer_at_a_time_has_control_once_the_program_allows_it() {
        let viewers = listen();
        let mut a = viewer(&viewers);
        let mut b = viewer(&viewers);
        viewers.allow_control(true);
        heard(&mut a, Control::Free);
        heard(&mut b, Control::Free);
        a.ask(&ToBot::Control(true)).unwrap();
        heard(&mut a, Control::Yours);
        heard(&mut b, Control::Taken);
        a.ask(&ToBot::Control(false)).unwrap();
        heard(&mut a, Control::Free);
        heard(&mut b, Control::Free);
        a.ask(&ToBot::Control(true)).unwrap();
        heard(&mut b, Control::Taken);
        // one that leaves gives it up
        drop(a);
        heard(&mut b, Control::Free);
        b.ask(&ToBot::Control(true)).unwrap();
        heard(&mut b, Control::Yours);
        viewers.allow_control(false);
        heard(&mut b, Control::Off);
        // and does not have it back when it is on again
        viewers.allow_control(true);
        heard(&mut b, Control::Free);
    }

    #[test]
    fn a_viewer_that_joins_hears_how_control_stands() {
        let viewers = listen();
        viewers.allow_control(true);
        let mut a = viewer(&viewers);
        heard(&mut a, Control::Free);
        a.ask(&ToBot::Control(true)).unwrap();
        heard(&mut a, Control::Yours);
        heard(&mut viewer(&viewers), Control::Taken);
    }

    /// Waits for the hub to be so.
    #[track_caller]
    fn until(viewers: &Viewers, so: impl Fn(&Hub) -> bool) {
        for _ in 0..500 {
            if so(&viewers.shared.hub()) {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("not so");
    }

    #[test]
    fn only_the_viewer_in_control_is_heeded() {
        let viewers = listen();
        viewers.allow_control(true);
        let mut a = viewer(&viewers);
        heard(&mut a, Control::Free);
        let mut b = viewer(&viewers);
        heard(&mut b, Control::Free);
        a.ask(&ToBot::Control(true)).unwrap();
        heard(&mut b, Control::Taken);
        let forward = Moves {
            forward: true,
            ..Moves::default()
        };
        let back = Moves {
            back: true,
            ..Moves::default()
        };
        // what the other says is read before it is seen to be gone
        b.ask(&ToBot::Move(back)).unwrap();
        b.ask(&ToBot::Chat("not me".into())).unwrap();
        a.ask(&ToBot::Move(forward)).unwrap();
        a.ask(&ToBot::Look {
            pitch: 5.0,
            yaw: 90.0,
        })
        .unwrap();
        a.ask(&ToBot::Chat("/status".into())).unwrap();
        until(&viewers, |hub| !hub.wishes.chat.is_empty());
        {
            let hub = viewers.shared.hub();
            assert_eq!(hub.wishes.moves, forward);
            assert_eq!(hub.wishes.look, Some((5.0, 90.0)));
            assert_eq!(hub.wishes.chat, ["/status"]);
        }
        // a click is kept however soon the button is let go
        for dig in [true, false] {
            a.ask(&ToBot::Buttons { dig, place: false }).unwrap();
        }
        a.ask(&ToBot::Wield(3)).unwrap();
        until(&viewers, |hub| hub.wishes.wield == Some(3));
        {
            let buttons = viewers.shared.hub().wishes.buttons;
            assert_eq!((buttons.dig, buttons.dig_pressed), (false, true));
        }
        // keys are let go with control
        viewers.allow_control(false);
        let hub = viewers.shared.hub();
        assert_eq!(hub.wishes.moves, Moves::default());
        assert!(hub.wishes.chat.is_empty());
    }

    #[test]
    fn who_may_have_control() {
        let mut rule = Rule {
            made_token: true,
            ..Rule::default()
        };
        assert_eq!(rule.of(1, true), Control::WatchOnly);
        rule.take(1, true);
        assert_eq!(rule.of(1, true), Control::WatchOnly);
        rule.allow(true);
        rule.take(1, true);
        // a second is refused
        rule.take(2, true);
        assert_eq!(rule.of(1, true), Control::Yours);
        assert_eq!(rule.of(2, true), Control::Taken);
        rule.give(2);
        assert_eq!(rule.of(1, true), Control::Yours);
        rule.allow(false);
        assert_eq!(rule.of(1, true), Control::Off);
        rule.allow(true);
        assert_eq!(rule.of(1, true), Control::Free);
        // from another computer, with the library's token
        rule.take(3, false);
        assert_eq!(rule.of(3, false), Control::Yours);
        rule.give(3);
        // and with one the program picked
        rule.made_token = false;
        assert_eq!(rule.of(3, false), Control::NotFromHere);
        rule.take(3, false);
        assert_eq!(rule.of(1, true), Control::Free);
    }

    #[test]
    fn a_greeting_alone_lets_nobody_in() {
        let viewers = listen();
        let mut watch = viewers.watcher(None);
        let bot = bot();
        // as one would who sends again what was heard before
        let mut stream = TcpStream::connect(viewers.address()).unwrap();
        let greeting = seal::greet(&mut stream, viewers.token()).unwrap();
        assert!(greeting.finish(&mut stream).unwrap().is_ok());
        stream.write_all(&[0, 20]).unwrap();
        stream.write_all(&[7; 20]).unwrap();
        // the bot closes it
        assert_eq!(stream.read(&mut [0; 1]).unwrap_or(0), 0);
        look(&mut watch, &bot);
        let hub = viewers.shared.hub();
        assert!(hub.waiting.is_empty() && hub.watching.is_empty());
    }

    #[test]
    fn a_viewer_gets_the_state_as_it_is_and_then_what_changes() {
        let viewers = listen();
        let mut watch = viewers.watcher(None);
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
    fn viewers_are_told_which_form_is_open() {
        let viewers = listen();
        let mut watch = viewers.watcher(None);
        let mut bot = bot();
        let show = |bot: &mut Mirror, formspec: &str| {
            let message = ToClient::ShowFormspec {
                formname: "chest".into(),
                formspec: formspec.into(),
            };
            bot.apply(message, NOW).unwrap();
        };
        let open = ToViewer::Form(Some(Menu::Server {
            formname: "chest".into(),
            formspec: "size[1,1]".into(),
        }));
        show(&mut bot, "size[1,1]");
        // one who comes with a form already open hears of it with the copy
        let mut viewer = viewer(&viewers);
        look(&mut watch, &bot);
        copy(&mut viewer);
        assert_eq!(next(&mut viewer), open);
        // once for each change
        look(&mut watch, &bot);
        show(&mut bot, "");
        look(&mut watch, &bot);
        look(&mut watch, &bot);
        assert_eq!(next(&mut viewer), ToViewer::Form(None));
        show(&mut bot, "size[1,1]");
        look(&mut watch, &bot);
        assert_eq!(next(&mut viewer), open);
    }

    #[test]
    fn viewers_hear_how_the_connection_is_and_start_over_with_a_new_one() {
        let viewers = listen();
        let mut watch = viewers.watcher(None);
        let bot = bot();
        let mut viewer = viewer(&viewers);
        look(&mut watch, &bot);
        copy(&mut viewer);
        let mut tell = |event: Event| {
            Watcher::<NoLogin>::event(&mut watch, bot.session(), &event);
        };
        tell(Event::Died);
        tell(Event::HealthChanged {
            hp: 20,
            damage_effect: false,
        });
        for status in [Status::Died, Status::Playing] {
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
        let mut watch = viewers.watcher(None);
        let bot = bot();
        let mut viewer = viewer(&viewers);
        look(&mut watch, &bot);
        assert_eq!(next(&mut viewer), ToViewer::Status(Status::Playing));
        copy(&mut viewer);
    }

    /// A login that goes through the motions.
    struct Nobody;

    impl AuthProvider for Nobody {
        fn start(&mut self, _: Mechanism, _: &str) -> Result<ToServer, AuthError> {
            Ok(ToServer::SrpBytesM { bytes_m: vec![0] })
        }

        fn challenge(&mut self, _: &[u8], _: &[u8]) -> Result<ToServer, AuthError> {
            Ok(ToServer::SrpBytesM { bytes_m: vec![0] })
        }
    }

    /// A session logged in to a made-up server, short of the media.
    fn joining(cache: &Arc<MemoryMediaCache>) -> Session<Nobody> {
        let mut config = Config::new("ada");
        config.media_cache = Some(cache.clone());
        config.remote_media = false;
        let mut session = Session::new(config, Nobody, NOW).unwrap();
        for message in [
            ToClient::Hello {
                serialization_version: 29,
                protocol_version: LATEST_PROTOCOL_VERSION,
                auth_methods: AuthMethods::SRP,
            },
            ToClient::SrpBytesSB {
                bytes_s: vec![0],
                bytes_b: vec![0],
            },
            ToClient::AuthAccept {
                map_seed: 0,
                send_interval: 0.1,
                sudo_auth_methods: AuthMethods::NONE,
            },
            ToClient::ItemDef {
                data: vec![0, 0, 0, 0, 0],
            },
            ToClient::NodeDef {
                data: vec![1, 0, 0, 0, 0, 0, 0],
            },
        ] {
            say(&mut session, &message);
        }
        session
    }

    fn say(session: &mut Session<Nobody>, message: &ToClient) {
        session
            .handle_payload(&message.encode().unwrap(), NOW)
            .unwrap();
    }

    fn announcement(files: &[(&str, &[u8])]) -> ToClient {
        ToClient::AnnounceMedia {
            files: files
                .iter()
                .map(|(name, data)| MediaAnnouncement {
                    name: (*name).into(),
                    sha1: sha1_of(data),
                })
                .collect(),
            remote_servers: String::new(),
        }
    }

    #[test]
    fn a_viewer_is_told_the_files_and_gets_those_it_asks_for() {
        let cache = Arc::new(MemoryMediaCache::new());
        for data in [b"AAA", b"BBB", b"ELS"] {
            cache.put(&sha1_of(data), data);
        }
        let viewers = listen();
        let mut watch = viewers.watcher(None);
        let mut session = joining(&cache);
        let mut viewer = viewer(&viewers);
        // no copy before the join is over, which is when the files are known
        Watcher::<Nobody>::changed(&mut watch, &session, NOW);
        viewers.activity("joining");
        assert_eq!(next(&mut viewer), ToViewer::Activity("joining".into()));

        say(&mut session, &announcement(&[("a", b"AAA"), ("b", b"BBB")]));
        Watcher::<Nobody>::changed(&mut watch, &session, NOW);
        assert_eq!(next(&mut viewer), ToViewer::Status(Status::Playing));
        assert!(matches!(next(&mut viewer), ToViewer::Welcome { .. }));
        let files = vec![("a".into(), sha1_of(b"AAA")), ("b".into(), sha1_of(b"BBB"))];
        assert_eq!(next(&mut viewer), ToViewer::Media(Some(files)));

        // one that is not the server's is not handed out, though it is cached
        let wanted = vec![sha1_of(b"ELS"), sha1_of(b"BBB"), sha1_of(b"AAA")];
        viewer.ask(&ToBot::Want(wanted)).unwrap();
        let mut got = Vec::new();
        while got.len() < 2 {
            if let ToViewer::File { sha1, data } = next(&mut viewer) {
                assert_eq!(sha1, sha1_of(&data));
                got.push(data);
            }
        }
        got.sort();
        assert_eq!(got, [b"AAA".to_vec(), b"BBB".to_vec()]);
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
