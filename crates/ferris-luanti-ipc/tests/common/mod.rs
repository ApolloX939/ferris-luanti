//! A made-up bot, and the other end of the helper's pipes.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, PipeWriter, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use ferris_luanti_bindings::{Failure, Next, Request};
use ferris_luanti_ipc::{Answer, Bot, serve};
use serde_json::{Value, json};

#[derive(Default)]
struct State {
    name: Mutex<String>,
    dropped: AtomicBool,
    events: Mutex<VecDeque<Next>>,
    ignored: Mutex<Vec<String>>,
    asked: AtomicU64,
    /// The requests not answered yet, by the id given out.
    waiting: Mutex<Vec<(u64, Answer)>>,
    cancels: AtomicU64,
}

/// A bot that answers every request with what was asked, but for `Respawn`,
/// which it refuses, and `ListCommands`, which waits to be canceled.
#[derive(Clone)]
pub struct Fake {
    state: Arc<State>,
    accepting: bool,
}

impl Fake {
    pub fn new() -> Self {
        Self {
            state: Arc::default(),
            accepting: true,
        }
    }

    pub fn refusing() -> Self {
        Self {
            accepting: false,
            ..Self::new()
        }
    }

    /// The player name it was logged in with.
    pub fn name(&self) -> String {
        self.state.name.lock().unwrap().clone()
    }

    pub fn dropped(&self) -> bool {
        self.state.dropped.load(Ordering::SeqCst)
    }

    pub fn happens(&self, event: Value) {
        let mut events = self.state.events.lock().unwrap();
        events.push_back(Next::Event(event));
    }

    pub fn ends(&self, why: Option<Value>) {
        self.state
            .events
            .lock()
            .unwrap()
            .push_back(Next::Ended(why));
    }

    pub fn ignored(&self) -> Vec<String> {
        self.state.ignored.lock().unwrap().clone()
    }

    pub fn cancels(&self) -> u64 {
        self.state.cancels.load(Ordering::SeqCst)
    }
}

/// What the helper holds; dropping it is leaving.
pub struct Joined(Fake);

impl Drop for Joined {
    fn drop(&mut self) {
        self.0.state.dropped.store(true, Ordering::SeqCst);
    }
}

impl Bot for Joined {
    fn request_with(&self, request: Request, answer: Answer) -> u64 {
        let state = &self.0.state;
        // ids of its own, as a worker has: not the ones on the wire
        let id = 100 + state.asked.fetch_add(1, Ordering::SeqCst);
        match request {
            Request::ListCommands { .. } => state.waiting.lock().unwrap().push((id, answer)),
            Request::Cancel { id: canceled } => {
                state.cancels.fetch_add(1, Ordering::SeqCst);
                let mut waiting = state.waiting.lock().unwrap();
                if let Some(at) = waiting.iter().position(|(w, _)| Some(*w) == canceled) {
                    waiting.remove(at).1(Err(Failure::Canceled));
                }
                answer(Ok(Value::Null));
            }
            Request::Respawn => answer(Err(Failure::Canceled)),
            request => answer(Ok(json!({"asked": serde_json::to_value(request).unwrap()}))),
        }
        id
    }

    fn next_event(&self, limit: Duration) -> Next {
        let next = self.0.state.events.lock().unwrap().pop_front();
        next.unwrap_or_else(|| {
            std::thread::sleep(limit.min(Duration::from_millis(5)));
            Next::Timeout
        })
    }

    fn ignore_events(&self, kinds: Vec<String>) {
        *self.0.state.ignored.lock().unwrap() = kinds;
    }

    fn dropped_events(&self) -> u64 {
        4
    }
}

pub struct Helper {
    input: PipeWriter,
    /// Its lines, read on a thread so that a silent helper fails the test.
    output: Receiver<String>,
    thread: JoinHandle<()>,
}

impl Helper {
    pub fn start(fake: Fake) -> Self {
        let (their_input, input) = std::io::pipe().unwrap();
        let (output, their_output) = std::io::pipe().unwrap();
        let thread = std::thread::spawn(move || {
            serve(BufReader::new(their_input), their_output, move |login| {
                if !fake.accepting {
                    return Err(Failure::Closed);
                }
                *fake.state.name.lock().unwrap() = login.config.player_name;
                Ok(Joined(fake))
            });
        });
        let (heard, lines) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                if heard.send(line.unwrap()).is_err() {
                    return;
                }
            }
        });
        Self {
            input,
            output: lines,
            thread,
        }
    }

    /// A helper that has greeted and logged in.
    pub fn joined(fake: &Fake) -> Self {
        let mut helper = Self::start(fake.clone());
        helper.read();
        helper.say(&Self::login(1));
        assert_eq!(helper.read(), json!({"answer": {"id": 1, "ok": null}}));
        helper
    }

    pub fn login(id: u64) -> Value {
        json!({"login": {"id": id, "login": {
            "server": "host:30000", "password": "secret",
            "config": {"player_name": "bot"}
        }}})
    }

    pub fn line(&mut self, line: &str) {
        writeln!(self.input, "{line}").unwrap();
    }

    pub fn say(&mut self, message: &Value) {
        self.line(&message.to_string());
    }

    pub fn read(&mut self) -> Value {
        let line = self.output.recv_timeout(LIMIT).expect("nothing was said");
        parse(&line)
    }

    /// Closes the input and gives what was still said.
    pub fn finish(self) -> Vec<Value> {
        let Self {
            input,
            output,
            thread,
        } = self;
        drop(input);
        let mut rest = Vec::new();
        loop {
            match output.recv_timeout(LIMIT) {
                Ok(line) => rest.push(parse(&line)),
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => panic!("the helper did not end"),
            }
        }
        thread.join().unwrap();
        rest
    }
}

const LIMIT: Duration = Duration::from_secs(5);

fn parse(line: &str) -> Value {
    serde_json::from_str(line).unwrap_or_else(|e| panic!("{line:?}: {e}"))
}
