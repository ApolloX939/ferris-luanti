//! JSON over stdio access to ferris-luanti, for other languages.
//!
//! The `ferris-luanti-ipc` program is one client, which another program starts
//! and talks to: one JSON message a line, in on its standard input and out on
//! its standard output. The password goes the same way, not in the program's
//! arguments.
//!
//! It first says `{"hello": {"version": "0.1.0", "protocol": 1}}`. Then:
//!
//! - `{"login": {"id": 1, "login": {...}}}` joins, as a
//!   [`Login`] says.
//! - `{"request": {"id": 2, "request": "State"}}` does a
//!   [`Request`].
//!
//! - `{"ignore_events": {"id": 3, "kinds": ["ObjectMoved"]}}` leaves events
//!   out, and `{"dropped_events": {"id": 4}}` says how many were dropped
//!   because too many were waiting.
//!
//! Each of those is answered by `{"answer": {"id": 2, "ok": ...}}`, or with
//! `error` (a message and what to match on) in the place of `ok`. Two messages
//! have no answer of their own:
//!
//! - `{"cancel": {"id": 2}}` gives up the request with that id, which is then
//!   answered as canceled. This is the way to cancel one: the ids of a
//!   `Cancel` request are not the ids here.
//! - `{"events": {"count": 64}}` asks for that many more events, which come as
//!   `{"event": ...}` as they happen. The rest wait, so a slow reader loses
//!   the oldest (and learns how many) instead of piling them up. After the
//!   last one comes `{"ended": null}`, or why the connection ended.
//!
//! When the input ends, the client leaves the server and the program ends.

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use ferris_luanti_bindings::{Failure, Login, Next, Request, Worker};
use serde::Deserialize;
use serde_json::{Value, json};

/// The version of the messages, for the other side to check.
pub const PROTOCOL: u32 = 1;

/// Told what a request comes to.
pub type Answer = Box<dyn FnOnce(Result<Value, Failure>) + Send>;

/// What the helper needs of a client, as [`Worker`] gives it.
pub trait Bot: Send + Sync + 'static {
    /// Asks without waiting; the id is for [`Request::Cancel`].
    fn request_with(&self, request: Request, answer: Answer) -> u64;
    /// The next thing that happened, waiting up to `limit`.
    fn next_event(&self, limit: Duration) -> Next;
    /// Leaves out events of these kinds.
    fn ignore_events(&self, kinds: Vec<String>);
    /// How many events were dropped because too many were waiting.
    fn dropped_events(&self) -> u64;
}

impl Bot for Worker {
    fn request_with(&self, request: Request, answer: Answer) -> u64 {
        Worker::request_with(self, request, answer)
    }

    fn next_event(&self, limit: Duration) -> Next {
        Worker::next_event(self, limit)
    }

    fn ignore_events(&self, kinds: Vec<String>) {
        Worker::ignore_events(self, kinds);
    }

    fn dropped_events(&self) -> u64 {
        Worker::dropped_events(self)
    }
}

/// A line from the other side. What it carries is read separately, so that
/// what cannot be read is still answered.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Message {
    Login { id: u64, login: Value },
    Request { id: u64, request: Value },
    Cancel { id: u64 },
    Events { count: u64 },
    IgnoreEvents { id: u64, kinds: Vec<String> },
    DroppedEvents { id: u64 },
}

fn answer(out: &Sender<Value>, id: u64, result: Result<Value, Failure>) {
    let answer = match result {
        Ok(value) => json!({"id": id, "ok": value}),
        Err(failure) => json!({"id": id, "error": failure.to_json()}),
    };
    // nobody hears once the output has failed
    let _ = out.send(json!({"answer": answer}));
}

fn read<T: for<'a> Deserialize<'a>>(value: Value) -> Result<T, Failure> {
    serde_json::from_value(value).map_err(|e| Failure::Invalid(e.to_string()))
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // a panic elsewhere must not take everything else down with it
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// How many events the other side has asked for and not had.
#[derive(Default)]
struct Asked {
    waiting: Mutex<(u64, bool)>,
    changed: Condvar,
}

impl Asked {
    fn more(&self, count: u64) {
        let mut waiting = locked(&self.waiting);
        waiting.0 = waiting.0.saturating_add(count);
        self.changed.notify_all();
    }

    fn stop(&self) {
        locked(&self.waiting).1 = true;
        self.changed.notify_all();
    }

    /// Waits until one is wanted; false once no more will be.
    fn wanted(&self) -> bool {
        let waiting = locked(&self.waiting);
        let waiting = self
            .changed
            .wait_while(waiting, |(count, stopped)| *count == 0 && !*stopped)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        !waiting.1
    }

    fn sent(&self) {
        let mut waiting = locked(&self.waiting);
        waiting.0 = waiting.0.saturating_sub(1);
    }
}

/// Sends events as they are asked for, until the last one.
fn pump<B: Bot>(bot: &B, asked: &Asked, out: &Sender<Value>) {
    while asked.wanted() {
        match bot.next_event(Duration::from_millis(100)) {
            Next::Event(event) => {
                asked.sent();
                let _ = out.send(json!({ "event": event }));
            }
            Next::Ended(why) => {
                let _ = out.send(json!({ "ended": why }));
                return;
            }
            Next::Timeout => {}
        }
    }
}

/// A joined client and what the other side has under way with it.
struct Session<B: Bot> {
    bot: Arc<B>,
    /// The requests not answered yet: the bot's id for each of ours.
    under_way: Arc<Mutex<HashMap<u64, Option<u64>>>>,
    events: JoinHandle<()>,
}

impl<B: Bot> Session<B> {
    fn new(bot: B, asked: &Arc<Asked>, out: &Sender<Value>) -> Self {
        let bot = Arc::new(bot);
        let events = std::thread::spawn({
            let (bot, asked, out) = (Arc::clone(&bot), Arc::clone(asked), out.clone());
            move || pump(&*bot, &asked, &out)
        });
        Self {
            bot,
            under_way: Arc::default(),
            events,
        }
    }

    fn request(&self, id: u64, request: Request, out: &Sender<Value>) {
        // noted first, since the answer can come before the bot's id does
        locked(&self.under_way).insert(id, None);
        let (out, under_way) = (out.clone(), Arc::clone(&self.under_way));
        let theirs = self.bot.request_with(
            request,
            Box::new(move |result| {
                locked(&under_way).remove(&id);
                answer(&out, id, result);
            }),
        );
        if let Some(slot) = locked(&self.under_way).get_mut(&id) {
            *slot = Some(theirs);
        }
    }

    fn cancel(&self, id: u64) {
        let theirs = locked(&self.under_way).get(&id).copied().flatten();
        if let Some(theirs) = theirs {
            let cancel = Request::Cancel { id: Some(theirs) };
            self.bot.request_with(cancel, Box::new(|_| {}));
        }
    }

    /// Lets go of the client, which leaves the server.
    fn end(self, asked: &Asked) {
        asked.stop();
        let _ = self.events.join();
        drop(self.bot);
    }
}

/// Serves one client until `input` ends. `login` joins it.
pub fn serve<B: Bot>(
    input: impl BufRead,
    mut output: impl Write + Send + 'static,
    login: impl FnOnce(Login) -> Result<B, Failure>,
) {
    // one thread writes, so that nothing waits for the other side to read
    let (out, lines) = channel::<Value>();
    let writer = std::thread::spawn(move || {
        for line in lines {
            if writeln!(output, "{line}")
                .and_then(|()| output.flush())
                .is_err()
            {
                return;
            }
        }
    });
    let hello = json!({"version": env!("CARGO_PKG_VERSION"), "protocol": PROTOCOL});
    let _ = out.send(json!({ "hello": hello }));

    let mut login = Some(login);
    let asked = Arc::new(Asked::default());
    let mut session: Option<Session<B>> = None;
    for line in input.lines() {
        let Ok(line) = line else { break };
        match serde_json::from_str(&line) {
            Ok(Message::Login { id, login: how }) => {
                // only once
                let result = match login.take() {
                    Some(join) => read(how).and_then(join).map(|bot| {
                        session = Some(Session::new(bot, &asked, &out));
                        Value::Null
                    }),
                    None => Err(Failure::Invalid("already logged in".into())),
                };
                answer(&out, id, result);
            }
            Ok(Message::Request { id, request }) => match (&session, read(request)) {
                (Some(session), Ok(request)) => session.request(id, request, &out),
                (None, _) => answer(&out, id, Err(Failure::Closed)),
                (_, Err(failure)) => answer(&out, id, Err(failure)),
            },
            Ok(Message::Cancel { id }) => {
                if let Some(session) = &session {
                    session.cancel(id);
                }
            }
            Ok(Message::Events { count }) => asked.more(count),
            Ok(Message::IgnoreEvents { id, kinds }) => {
                let result = session.as_ref().ok_or(Failure::Closed).map(|session| {
                    session.bot.ignore_events(kinds);
                    Value::Null
                });
                answer(&out, id, result);
            }
            Ok(Message::DroppedEvents { id }) => {
                let result = session.as_ref().ok_or(Failure::Closed);
                answer(
                    &out,
                    id,
                    result.map(|session| session.bot.dropped_events().into()),
                );
            }
            // stderr is for people; the line is not quoted, it may be secret
            Err(e) => eprintln!("ferris-luanti-ipc: not a message: {e}"),
        }
    }
    if let Some(session) = session {
        session.end(&asked);
    }
    drop(out);
    let _ = writer.join();
}
