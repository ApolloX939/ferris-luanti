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
//! Each is answered by `{"answer": {"id": 2, "ok": ...}}`, or with `error`
//! (a message and what to match on) in the place of `ok`. When the input ends,
//! the client leaves the server and the program ends.

use std::io::{BufRead, Write};
use std::sync::mpsc::{Sender, channel};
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
    let mut bot = None;
    for line in input.lines() {
        let Ok(line) = line else { break };
        match serde_json::from_str(&line) {
            Ok(Message::Login { id, login: how }) => {
                // only once
                let result = match login.take() {
                    Some(join) => read(how).and_then(join).map(|joined| {
                        bot = Some(joined);
                        Value::Null
                    }),
                    None => Err(Failure::Invalid("already logged in".into())),
                };
                answer(&out, id, result);
            }
            Ok(Message::Request { id, request }) => match (&bot, read(request)) {
                (Some(bot), Ok(request)) => {
                    let out = out.clone();
                    bot.request_with(request, Box::new(move |result| answer(&out, id, result)));
                }
                (None, _) => answer(&out, id, Err(Failure::Closed)),
                (_, Err(failure)) => answer(&out, id, Err(failure)),
            },
            // stderr is for people; the line is not quoted, it may be secret
            Err(e) => eprintln!("ferris-luanti-ipc: not a message: {e}"),
        }
    }
    drop(bot);
    drop(out);
    let _ = writer.join();
}
