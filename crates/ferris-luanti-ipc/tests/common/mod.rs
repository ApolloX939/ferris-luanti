//! A made-up bot, and the other end of the helper's pipes.

use std::io::{BufRead, BufReader, PipeReader, PipeWriter, Write};
use std::sync::atomic::{AtomicBool, Ordering};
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
}

/// A bot that answers every request with what was asked, but for `Respawn`,
/// which it refuses.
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
        answer(match request {
            Request::Respawn => Err(Failure::Canceled),
            request => Ok(json!({"asked": serde_json::to_value(request).unwrap()})),
        });
        1
    }

    fn next_event(&self, limit: Duration) -> Next {
        std::thread::sleep(limit);
        Next::Timeout
    }

    fn ignore_events(&self, _kinds: Vec<String>) {}

    fn dropped_events(&self) -> u64 {
        0
    }
}

pub struct Helper {
    input: PipeWriter,
    output: BufReader<PipeReader>,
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
        Self {
            input,
            output: BufReader::new(output),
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
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("{line:?}: {e}"))
    }

    /// Closes the input and gives what was still said.
    pub fn finish(self) -> Vec<Value> {
        let Self {
            input,
            output,
            thread,
        } = self;
        drop(input);
        let rest = output
            .lines()
            .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
            .collect();
        thread.join().unwrap();
        rest
    }
}
