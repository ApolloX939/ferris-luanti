//! The thread that owns the client.
//!
//! One thread runs the connection. It reads events as they come, so the
//! connection is kept up and nothing waits for a program to look, and it does
//! what is asked one request at a time. The client's observer queues each
//! event as it is read, so events keep coming while a long request, such as
//! walking somewhere, is being done.

use std::sync::Arc;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use ferris_luanti::Client;
use ferris_luanti::session::AuthProvider;
use ferris_luanti::srp::SrpLogin;
use serde::Serialize;
use serde_json::Value;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::queue::{MAX_QUEUED_EVENTS, Next, Notify, Queue};
use crate::{Failure, Login, Request, events};

/// What a request comes to.
type Answer = Result<Value, Failure>;

struct Job {
    request: Request,
    reply: mpsc::Sender<Answer>,
}

/// A client on its own thread: ask it for things with
/// [`request`](Self::request), and read what happens with
/// [`next_event`](Self::next_event). Dropping it leaves the server.
#[derive(Debug)]
pub struct Worker {
    /// `None` only while being dropped.
    jobs: Option<UnboundedSender<Job>>,
    queue: Arc<Queue>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for Job {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.request.fmt(f)
    }
}

impl Worker {
    /// Connects and logs in. Returns once the join is complete.
    pub fn login(login: Login) -> Result<Self, Failure> {
        let password = login.password.clone().into_bytes();
        Self::start(login, move || SrpLogin::new(password.clone()))
    }

    /// [`login`](Self::login) with another way to authenticate. `auth` is
    /// called again for each reconnect.
    fn start<A: AuthProvider + 'static>(
        login: Login,
        auth: impl FnMut() -> A + Send + 'static,
    ) -> Result<Self, Failure> {
        let queue = Arc::new(Queue::new(MAX_QUEUED_EVENTS));
        let (jobs, orders) = unbounded_channel();
        let (joined, answer) = mpsc::channel();
        let events = Arc::clone(&queue);
        let cannot = |e: std::io::Error| Failure::Invalid(format!("cannot start a thread: {e}"));
        let thread = std::thread::Builder::new()
            .name("ferris-luanti".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build();
                match runtime {
                    Ok(runtime) => {
                        runtime.block_on(run(login, auth, orders, &events, joined));
                    }
                    Err(e) => {
                        let _ = joined.send(Err(Failure::Invalid(e.to_string())));
                    }
                }
                events.end(None);
            })
            .map_err(cannot)?;
        match answer.recv().unwrap_or(Err(Failure::Closed)) {
            Ok(()) => Ok(Self {
                jobs: Some(jobs),
                queue,
                thread: Some(thread),
            }),
            Err(e) => {
                let _ = thread.join();
                Err(e)
            }
        }
    }

    /// Does what `request` says and waits for the answer: what was asked
    /// for, or `null`.
    pub fn request(&self, request: Request) -> Result<Value, Failure> {
        let (reply, answer) = mpsc::channel();
        self.jobs
            .as_ref()
            .and_then(|jobs| jobs.send(Job { request, reply }).ok())
            .ok_or(Failure::Closed)?;
        answer.recv().unwrap_or(Err(Failure::Closed))
    }

    /// The next thing that happened, waiting up to `limit` for one.
    pub fn next_event(&self, limit: Duration) -> Next {
        self.queue.wait(limit)
    }

    /// Whether the connection has ended. What was known can still be asked
    /// for, until [`Request::Disconnect`].
    pub fn closed(&self) -> bool {
        self.queue.ended()
    }

    /// Leaves out events of these kinds, such as `ObjectMoved`, those
    /// already waiting included.
    pub fn ignore_events(&self, kinds: impl IntoIterator<Item = String>) {
        self.queue.ignore(kinds);
    }

    /// How many events were dropped because too many were waiting.
    pub fn dropped_events(&self) -> u64 {
        self.queue.dropped()
    }

    /// Sets what is called, on the client's thread, when there is something
    /// for [`next_event`](Self::next_event) to give after there was nothing.
    pub fn set_notify(&self, notify: Option<Notify>) {
        self.queue.set_notify(notify);
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // with nobody left to ask, the thread leaves the server and ends
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

async fn join<A: AuthProvider + 'static>(
    login: Login,
    mut auth: impl FnMut() -> A + Send + 'static,
    queue: &Arc<Queue>,
) -> Result<Client<A>, Failure> {
    let mut client = Client::connect(&login.server, login.config, auth()).await?;
    let events = Arc::clone(queue);
    let contents = login.forgotten_block_contents;
    client.set_observer(move |_, event| {
        if let Some(event) = events::to_json(event, contents) {
            events.push(event);
        }
    });
    if let Some(policy) = login.reconnect {
        client.set_reconnect(policy, auth);
    }
    client.wait_ready().await?;
    Ok(client)
}

async fn run<A: AuthProvider + 'static>(
    login: Login,
    auth: impl FnMut() -> A + Send + 'static,
    mut jobs: UnboundedReceiver<Job>,
    queue: &Arc<Queue>,
    joined: mpsc::Sender<Result<(), Failure>>,
) {
    let mut client = match join(login, auth, queue).await {
        Ok(client) => client,
        Err(e) => {
            let _ = joined.send(Err(e));
            return;
        }
    };
    let _ = joined.send(Ok(()));
    // false once the connection has ended, while the session still answers
    let mut live = true;
    loop {
        tokio::select! {
            job = jobs.recv() => {
                let Some(Job { request, reply }) = job else {
                    // the program let go without leaving
                    let _ = client.disconnect().await;
                    return;
                };
                if matches!(request, Request::Disconnect) {
                    // a server that has gone is no reason to complain
                    let _ = client.disconnect().await;
                    queue.end(None);
                    jobs.close();
                    let _ = reply.send(Ok(Value::Null));
                    return;
                }
                let _ = reply.send(perform(&mut client, request).await);
            }
            event = client.next_event(), if live => match event {
                // the observer has queued it
                Ok(Some(_)) => {}
                Ok(None) => {
                    live = false;
                    queue.end(None);
                }
                Err(e) => {
                    live = false;
                    queue.end(Some(Failure::from(e).to_json()));
                }
            },
        }
    }
}

fn json(value: &impl Serialize) -> Answer {
    serde_json::to_value(value).map_err(|e| Failure::Invalid(e.to_string()))
}

async fn perform<A: AuthProvider>(client: &mut Client<A>, request: Request) -> Answer {
    match request {
        Request::SendChat { text } => {
            client.send_chat(&text).await?;
            Ok(Value::Null)
        }
        Request::State => json(&client.session().state()),
        Request::Player => json(client.session().player()),
        // handled by the loop, which has to end
        Request::Disconnect => Err(Failure::Closed),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]

    use std::time::Duration;

    use ferris_luanti::proto::message::{ChatKind, DenyReason, ToClient};
    use ferris_luanti::{Config, client::ClientError};
    use serde_json::{Value, json};

    use super::*;
    use crate::testing::{Fake, StubAuth};
    use crate::{Failure, Login, Next, Request};

    const LIMIT: Duration = Duration::from_secs(10);

    pub(crate) fn login(server: &Fake) -> Login {
        Login::new(&server.addr, "secret", Config::new("alice"))
    }

    pub(crate) fn joined(server: &Fake) -> Worker {
        Worker::start(login(server), || StubAuth).unwrap()
    }

    /// The next event for which `wanted` holds.
    pub(crate) fn event(worker: &Worker, wanted: impl Fn(&Value) -> bool) -> Value {
        loop {
            match worker.next_event(LIMIT) {
                Next::Event(event) if wanted(&event) => return event,
                Next::Event(_) => {}
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn a_program_joins_and_reads_what_happened_on_the_way() {
        let server = Fake::start();
        let worker = joined(&server);
        let accepted = event(&worker, |e| e.get("Authenticated").is_some());
        assert_eq!(accepted["Authenticated"]["map_seed"], 7);
        event(&worker, |e| e == "Ready");
        assert_eq!(worker.request(Request::State).unwrap(), json!("Ready"));
        let player = worker.request(Request::Player).unwrap();
        assert_eq!(player["hp"], Value::Null);
        assert!(!worker.closed());
    }

    #[test]
    fn chat_goes_both_ways() {
        let server = Fake::start();
        let worker = joined(&server);
        let hello = Request::SendChat {
            text: "hello".into(),
        };
        assert_eq!(worker.request(hello).unwrap(), Value::Null);
        // TOSERVER_CHAT_MESSAGE
        server.gets(0x32);

        server.send(&ToClient::ChatMessage {
            kind: ChatKind::Raw,
            sender: String::new(),
            message: "<bob> hi".into(),
            timestamp: 1,
        });
        let chat = event(&worker, |e| e.get("Chat").is_some());
        assert_eq!(chat["Chat"]["message"], "<bob> hi");
    }

    #[test]
    fn leaving_ends_the_events_and_the_requests() {
        let server = Fake::start();
        let worker = joined(&server);
        assert_eq!(worker.request(Request::Disconnect).unwrap(), Value::Null);
        loop {
            match worker.next_event(LIMIT) {
                Next::Event(_) => {}
                other => break assert_eq!(other, Next::Ended(None)),
            }
        }
        assert!(worker.closed());
        assert!(matches!(
            worker.request(Request::State),
            Err(Failure::Closed)
        ));
    }

    #[test]
    fn a_refused_login_says_why() {
        let server = Fake::refusing();
        let refused = Worker::start(login(&server), || StubAuth);
        assert!(
            matches!(
                refused,
                Err(Failure::Client(ClientError::Denied {
                    reason: DenyReason::WrongPassword,
                    ..
                }))
            ),
            "{refused:?}"
        );
    }

    #[test]
    fn what_was_known_can_be_read_after_the_server_has_gone() {
        let server = Fake::start();
        let worker = joined(&server);
        server.close();
        loop {
            match worker.next_event(LIMIT) {
                Next::Event(_) => {}
                Next::Ended(_) => break,
                Next::Timeout => panic!("the end never came"),
            }
        }
        assert!(worker.closed());
        assert!(worker.request(Request::Player).is_ok());
    }
}
