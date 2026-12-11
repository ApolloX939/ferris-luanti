//! The thread that owns the client.
//!
//! One thread runs the connection. It reads events as they come, so the
//! connection is kept up and nothing waits for a program to look, and it does
//! what is asked one request at a time. Walks and commands take a while, so
//! they are taken a step at a time (the `long` module), with other
//! requests done in between. The client's observer queues each event as it is
//! read, so none is missed meanwhile.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use ferris_luanti::client::actions::ActionError;
use ferris_luanti::screenshot::Options;
use ferris_luanti::session::{AuthProvider, Event};
use ferris_luanti::srp::SrpLogin;
use ferris_luanti::{Client, ClientError};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::{Instant, sleep_until};

use crate::long::{self, Asker, Long};
use crate::media::Media;
use crate::queue::{MAX_QUEUED_EVENTS, Next, Notify, Queue};
use crate::remember::{self, Remembering};
use crate::{Failure, Login, Request, events, form, reads, viewers};

/// What a request comes to.
pub(crate) type Answer = Result<Value, Failure>;

struct Job {
    request: Request,
    asker: Asker,
}

/// A client on its own thread: ask it for things with
/// [`request`](Self::request), and read what happens with
/// [`next_event`](Self::next_event). Dropping it leaves the server.
#[derive(Debug)]
pub struct Worker {
    /// `None` only while being dropped.
    jobs: Option<UnboundedSender<Job>>,
    /// The last id given out.
    started: AtomicU64,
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
        Self::login_with(login, move || SrpLogin::new(password.clone()))
    }

    /// [`login`](Self::login) with another way to authenticate. `auth` is
    /// called again for each reconnect.
    pub(crate) fn login_with<A: AuthProvider + 'static>(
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
                started: AtomicU64::new(0),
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
        self.send(Job {
            request,
            asker: Asker::Call(reply),
        });
        answer.recv().unwrap_or(Err(Failure::Closed))
    }

    /// Asks as [`request`](Self::request) does, without waiting. What it
    /// comes to arrives as an event with the id given here,
    /// `{"RequestDone": {"id": 1, "result": ...}}`, or with `error` in the
    /// place of `result`. With [`Request::Cancel`] a walk can be given up on
    /// the way.
    pub fn start(&self, request: Request) -> u64 {
        let id = self.next_id();
        self.queue.expect();
        self.send(Job {
            request,
            asker: Asker::Started(id),
        });
        id
    }

    /// Asks without waiting, and tells `answer` what the request comes to,
    /// instead of the events. The id given back is for [`Request::Cancel`].
    ///
    /// `answer` is called on the client's thread, so it must be quick and
    /// must not ask this worker for anything; if the client has left, it is
    /// called before this returns.
    pub fn request_with(
        &self,
        request: Request,
        answer: impl FnOnce(Result<Value, Failure>) + Send + 'static,
    ) -> u64 {
        let id = self.next_id();
        self.send(Job {
            request,
            asker: Asker::Told(id, Box::new(answer)),
        });
        id
    }

    fn next_id(&self) -> u64 {
        self.started.fetch_add(1, Ordering::Relaxed) + 1
    }

    fn send(&self, job: Job) {
        let unsent = match &self.jobs {
            Some(jobs) => jobs.send(job).err().map(|e| e.0),
            None => Some(job),
        };
        if let Some(job) = unsent {
            job.asker.answer(&self.queue, Err(Failure::Closed));
        }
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
    auth: impl FnMut() -> A + Send + 'static,
    queue: &Arc<Queue>,
    heard: mpsc::Sender<Event>,
) -> Result<(Client<A>, Option<Remembering>, Media), Failure> {
    let media = Media::open(login.media_cache.as_deref())?;
    // before the server hears of us, so a bad database stops it all
    let memory = match &login.memory {
        Some(settings) => Some(Remembering::open(settings).await?),
        None => None,
    };
    match connect(login, auth, queue, memory.as_ref(), media.clone(), heard).await {
        Ok(client) => Ok((client, memory, media)),
        Err(e) => {
            if let Some(memory) = memory {
                // why the join failed matters more
                let _ = memory.close().await;
            }
            Err(e)
        }
    }
}

async fn connect<A: AuthProvider + 'static>(
    mut login: Login,
    mut auth: impl FnMut() -> A + Send + 'static,
    queue: &Arc<Queue>,
    memory: Option<&Remembering>,
    media: Media,
    heard: mpsc::Sender<Event>,
) -> Result<Client<A>, Failure> {
    if let Some(cache) = media.cache() {
        login.config.media_cache = Some(Arc::new(cache));
    }
    let mut client = Client::connect(&login.server, login.config, auth()).await?;
    let events = Arc::clone(queue);
    let contents = login.forgotten_block_contents;
    let mut record = memory.map(Remembering::observer::<A>);
    client.set_observer(move |session, event| {
        media.note(event);
        if long::is_heard(event) {
            // nobody listens once the worker is leaving
            let _ = heard.send(event.clone());
        }
        if let Some(record) = &mut record {
            record(session, event);
        }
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

/// Leaves the server, then saves and closes the memory.
async fn leave<A: AuthProvider>(client: &mut Client<A>, memory: Option<Remembering>) -> Answer {
    // counted first: a server that has gone is no reason to complain
    let unsent_chat = client.session().queued_chat();
    let _ = client.disconnect().await;
    if let Some(memory) = memory {
        memory.close().await?;
    }
    Ok(json!({"unsent_chat": unsent_chat}))
}

async fn run<A: AuthProvider + 'static>(
    login: Login,
    auth: impl FnMut() -> A + Send + 'static,
    mut jobs: UnboundedReceiver<Job>,
    queue: &Arc<Queue>,
    joined: mpsc::Sender<Result<(), Failure>>,
) {
    let (heard, listening) = mpsc::channel();
    let (mut client, memory, media) = match join(login, auth, queue, heard).await {
        Ok(joined) => joined,
        Err(e) => {
            let _ = joined.send(Err(e));
            return;
        }
    };
    let _ = joined.send(Ok(()));
    // false once the connection has ended, while the session still answers
    let mut live = true;
    let mut viewers = None;
    let mut long = Long::new(listening);
    loop {
        long.listen(&mut client, queue).await;
        let due = long.due();
        tokio::select! {
            job = jobs.recv() => {
                let Some(Job { request, asker }) = job else {
                    // the program let go without leaving
                    long.cancel(&mut client, queue, None).await;
                    let _ = leave(&mut client, memory).await;
                    return;
                };
                match request {
                    Request::Disconnect => {
                        long.cancel(&mut client, queue, None).await;
                        let left = leave(&mut client, memory).await;
                        queue.end(None);
                        jobs.close();
                        // what was asked after this is not done
                        while let Ok(job) = jobs.try_recv() {
                            job.asker.answer(queue, Err(Failure::Closed));
                        }
                        asker.answer(queue, left);
                        return;
                    }
                    Request::Cancel { id } => {
                        let canceled = long.cancel(&mut client, queue, id).await;
                        asker.answer(queue, Ok(canceled.into()));
                    }
                    request => {
                        let rest = long.start(&mut client, queue, live, asker, request).await;
                        if let Some((asker, request)) = rest {
                            let answer = match request {
                                Request::AcceptViewers { address, token } => {
                                    viewers::accept(&mut viewers, &mut client, address, token)
                                }
                                Request::AllowControl { allowed } => {
                                    if let Some(viewers) = &viewers {
                                        viewers.allow_control(allowed);
                                    }
                                    Ok(Value::Null)
                                }
                                Request::Activity { text } => {
                                    if let Some(viewers) = &viewers {
                                        viewers.activity(&text);
                                    }
                                    Ok(Value::Null)
                                }
                                request => {
                                    perform(&mut client, memory.as_ref(), &media, request).await
                                }
                            };
                            asker.answer(queue, answer);
                        }
                    }
                }
            }
            () = sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {
                long.step(&mut client, queue).await;
            }
            event = client.next_event(), if live => match event {
                // the observer has queued it
                Ok(Some(_)) => {}
                Ok(None) => {
                    live = false;
                    long.lost(queue);
                    queue.end(None);
                }
                Err(e) => {
                    live = false;
                    long.lost(queue);
                    queue.end(Some(Failure::from(e).to_json()));
                }
            },
        }
    }
}

pub(crate) fn json(value: &impl Serialize) -> Answer {
    serde_json::to_value(value).map_err(|e| Failure::Invalid(e.to_string()))
}

/// A time limit given in seconds.
pub(crate) fn seconds(limit: f64) -> Result<Duration, Failure> {
    Duration::try_from_secs_f64(limit).map_err(|e| Failure::Invalid(format!("{limit} s: {e}")))
}

fn action(error: ActionError) -> Failure {
    Failure::Client(ClientError::Action(error))
}

async fn perform<A: AuthProvider>(
    client: &mut Client<A>,
    memory: Option<&Remembering>,
    media: &Media,
    request: Request,
) -> Answer {
    match request {
        Request::SendChat { text } => {
            client.send_chat(&text).await?;
            Ok(Value::Null)
        }
        Request::SendCommand { command, args } => {
            client.send_command(&command, &args).await?;
            Ok(Value::Null)
        }
        Request::SetPosition { position } => {
            client.set_position(position);
            Ok(Value::Null)
        }
        Request::Walk { input, dt } => {
            client
                .walk(input, dt)
                .map_err(|e| action(ActionError::Walk(e)))?;
            Ok(Value::Null)
        }
        Request::FindPath {
            to,
            options,
            memory: region,
        } => {
            let found = match region {
                Some(region) => {
                    let remembered = remember::needed(memory)?.map(client, region).await?;
                    client.find_path_with(to, &options, &remembered)
                }
                None => client.find_path(to, &options),
            };
            json(&found.map_err(|e| action(ActionError::Path(e)))?)
        }
        Request::SetLook { pitch, yaw } => {
            client.set_look(pitch, yaw);
            Ok(Value::Null)
        }
        Request::LookAt { pos } => {
            client.look_at(pos);
            Ok(Value::Null)
        }
        Request::SetViewRange { blocks } => {
            client.set_view_range(blocks);
            Ok(Value::Null)
        }
        Request::SetHeldKeys { keys } => {
            client.set_held_keys(keys);
            Ok(Value::Null)
        }
        Request::SetWieldIndex { slot } => {
            client.set_wield_index(slot).await?;
            Ok(Value::Null)
        }
        Request::WieldItem { item } => json(&client.wield_item(&item).await?),
        Request::Interact { action, pointed } => {
            client.interact(action, pointed).await?;
            Ok(Value::Null)
        }
        Request::Pointed { pitch, yaw } => {
            let player = client.session().player();
            let pitch = pitch.unwrap_or(player.pitch());
            let yaw = yaw.unwrap_or(player.yaw());
            json(&client.pointed_toward(pitch, yaw)?)
        }
        Request::Dig { pos } => json(&client.dig(pos).await?),
        Request::StartDigging { pos, above } => {
            client.start_digging(pos, above).await?;
            Ok(Value::Null)
        }
        Request::FinishDigging { pos, above } => {
            client.finish_digging(pos, above).await?;
            Ok(Value::Null)
        }
        Request::StopDigging => {
            client.stop_digging().await?;
            Ok(Value::Null)
        }
        Request::Place {
            under,
            above,
            sneaking,
        } => {
            if sneaking {
                client.place_sneaking(under, above).await?;
            } else {
                client.place(under, above).await?;
            }
            Ok(Value::Null)
        }
        Request::PunchNode { pos } => {
            client.punch_node(pos).await?;
            Ok(Value::Null)
        }
        Request::RightClick { pos } => {
            client.right_click(pos).await?;
            Ok(Value::Null)
        }
        Request::Punch { object_id } => {
            client.punch(object_id).await?;
            Ok(Value::Null)
        }
        Request::InteractObject { object_id } => {
            client.interact_object(object_id).await?;
            Ok(Value::Null)
        }
        Request::UseItem { pointed, sneaking } => {
            if sneaking {
                client.use_item_sneaking(pointed).await?;
            } else {
                client.use_item(pointed).await?;
            }
            Ok(Value::Null)
        }
        Request::Activate => {
            client.activate().await?;
            Ok(Value::Null)
        }
        Request::InventoryAction { action } => {
            client.inventory_action(action).await?;
            Ok(Value::Null)
        }
        Request::MoveItems {
            count,
            from_list,
            from_index,
            to_list,
            to_index,
        } => {
            client
                .move_items(count, &from_list, from_index, &to_list, to_index)
                .await?;
            Ok(Value::Null)
        }
        Request::DropItems {
            count,
            from_list,
            from_index,
        } => {
            client.drop_items(count, &from_list, from_index).await?;
            Ok(Value::Null)
        }
        Request::Craft { count } => {
            client.craft(count).await?;
            Ok(Value::Null)
        }
        Request::Respawn => {
            client.respawn().await?;
            Ok(Value::Null)
        }
        Request::OpenForm { formspec } => {
            Ok(form::describe(&client.session().open_form(&formspec)))
        }
        Request::AnswerForm {
            formname,
            formspec,
            steps,
        } => {
            let answers = form::answers(client.session().open_form(&formspec), &steps)?;
            for answer in &answers {
                client.send_form_fields(&formname, answer).await?;
            }
            json(&answers)
        }
        Request::AnswerNodeForm {
            pos,
            formname,
            steps,
        } => {
            let node = client.session().node_formspec(pos);
            let node = node.ok_or_else(|| Failure::Invalid("that node has no form".into()))?;
            let answers = form::answers(node, &steps)?;
            for answer in &answers {
                client.send_node_fields(pos, &formname, answer).await?;
            }
            json(&answers)
        }
        Request::SendFormFields { formname, answer } => {
            client.send_form_fields(&formname, &answer).await?;
            Ok(Value::Null)
        }
        Request::SendNodeFields {
            pos,
            formname,
            answer,
        } => {
            client.send_node_fields(pos, &formname, &answer).await?;
            Ok(Value::Null)
        }
        request @ (Request::FlushMemory
        | Request::RememberedNode { .. }
        | Request::RememberedBlock { .. }
        | Request::RememberedBlocks { .. }
        | Request::RememberedInventory { .. }
        | Request::FindRememberedItems { .. }) => {
            remember::needed(memory)?.read(client, request).await
        }
        request @ (Request::MediaNames | Request::Media { .. }) => media.read(request),
        Request::Screenshot {
            path,
            view,
            light,
            hud,
            width,
            height,
        } => {
            let mut options = Options::default();
            (options.view, options.light, options.hud) = (view, light, hud);
            (options.width, options.height) = (width, height);
            media.screenshot(client, &path, &options)
        }
        // handled by the loop, which has to end
        Request::Disconnect => Err(Failure::Closed),
        other => reads::read(client, other),
    }
}

#[cfg(test)]
pub(crate) mod tests {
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
        Worker::login_with(login(server), || StubAuth).unwrap()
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
        let left = worker.request(Request::Disconnect).unwrap();
        assert_eq!(left, json!({"unsent_chat": 0}));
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
        let refused = Worker::login_with(login(&server), || StubAuth);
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

    pub(crate) fn ask(worker: &Worker, request: Value) -> Result<Value, Failure> {
        worker.request(serde_json::from_value(request).unwrap())
    }

    pub(crate) fn standing(server: &Fake) -> Worker {
        let worker = joined(server);
        server.floor();
        event(&worker, |e| e.get("Moved").is_some());
        worker
    }

    fn position(worker: &Worker) -> (f64, f64) {
        let player = worker.request(Request::Player).unwrap();
        let at = &player["position"];
        (at["x"].as_f64().unwrap(), at["z"].as_f64().unwrap())
    }

    #[test]
    fn commands_are_sent_and_their_answers_collected() {
        let server = Fake::start();
        let worker = joined(&server);
        ask(&worker, json!({"SendCommand": {"command": "status"}})).unwrap();
        server.gets(0x32);

        let run = json!({"RunCommand": {"command": "nope", "timing": {"quiet": 0.1}}});
        let reply = std::thread::scope(|scope| {
            let asking = scope.spawn(|| ask(&worker, run));
            server.gets(0x32);
            server.send(&ToClient::ChatMessage {
                kind: ChatKind::System,
                sender: String::new(),
                message: "-!- Invalid command: nope".into(),
                timestamp: 1,
            });
            asking.join().unwrap()
        })
        .unwrap();
        assert_eq!(reply["failure"], "Unknown", "{reply}");

        // nothing answers /help here
        let list = json!({"ListCommands": {"timing": {"quiet": 0.05, "limit": 0.2}}});
        let failed = ask(&worker, list).unwrap_err().to_json();
        assert_eq!(failed["error"], json!({"Client": {"Help": "NoForm"}}));
    }

    #[test]
    fn the_player_is_turned_and_moved() {
        let server = Fake::start();
        let worker = standing(&server);
        ask(&worker, json!({"SetLook": {"pitch": 10.0, "yaw": 45.0}})).unwrap();
        ask(&worker, json!({"SetViewRange": {"blocks": 2}})).unwrap();
        ask(&worker, json!({"SetHeldKeys": {"keys": {"sneak": true}}})).unwrap();
        let player = worker.request(Request::Player).unwrap();
        assert_eq!(
            (&player["pitch"], &player["yaw"]),
            (&json!(10.0), &json!(45.0))
        );
        assert_eq!(player["view_range"], 2);

        // -x is a yaw of 90 degrees
        ask(
            &worker,
            json!({"LookAt": {"pos": {"x": -9, "y": 9, "z": 3}}}),
        )
        .unwrap();
        let yaw = worker.request(Request::Player).unwrap()["yaw"]
            .as_f64()
            .unwrap();
        assert!((yaw - 90.0).abs() < 0.1, "{yaw}");

        let step = json!({"Walk": {"input": {"heading": 0.0, "speed": 1.0}, "dt": 0.09}});
        for _ in 0..5 {
            ask(&worker, step.clone()).unwrap();
        }
        assert!(position(&worker).1 > 3.0);

        let to = json!({"x": 5.0, "y": 7.5, "z": 5.0});
        ask(&worker, json!({"SetPosition": {"position": to}})).unwrap();
        assert_eq!(position(&worker), (5.0, 5.0));
    }

    #[test]
    fn a_way_is_found_and_walked() {
        let server = Fake::start();
        let worker = standing(&server);
        let to = json!({"x": 6, "y": 8, "z": 3});
        let path = ask(&worker, json!({"FindPath": {"to": to}})).unwrap();
        assert_eq!(path.as_array().unwrap().last().unwrap(), &to);

        ask(&worker, json!({"WalkPath": {"path": path, "limit": 20}})).unwrap();
        assert!((position(&worker).0 - 6.0).abs() < 0.5);

        let back = json!({"x": 3, "y": 8, "z": 3});
        ask(&worker, json!({"GoTo": {"to": back, "limit": 20}})).unwrap();
        assert!((position(&worker).0 - 3.0).abs() < 0.5);

        let air = json!({"FindPath": {"to": {"x": 3, "y": 14, "z": 3}}});
        let failed = ask(&worker, air).unwrap_err().to_json();
        assert_eq!(
            failed["error"],
            json!({"Client": {"Action": {"Path": "GoalNotStandable"}}})
        );
        let forever = ask(&worker, json!({"GoTo": {"to": back, "limit": -1}}));
        assert!(matches!(forever, Err(Failure::Invalid(_))), "{forever:?}");
    }

    /// The action byte of the client's next interaction.
    fn interaction(server: &Fake) -> u8 {
        server.gets(0x39)[2]
    }

    pub(crate) fn holding(server: &Fake) -> Worker {
        let worker = standing(server);
        server.inventory();
        event(&worker, |e| e.get("InventoryChanged").is_some());
        worker
    }

    #[test]
    fn an_item_is_wielded() {
        let server = Fake::start();
        let worker = holding(&server);
        let slot = ask(&worker, json!({"WieldItem": {"item": "default:dirt"}}));
        assert_eq!(slot.unwrap(), 2);
        server.gets(0x37);
        ask(&worker, json!({"SetWieldIndex": {"slot": 4}})).unwrap();
        server.gets(0x37);
        let missing = ask(&worker, json!({"WieldItem": {"item": "default:gold"}}));
        assert_eq!(
            missing.unwrap_err().to_json()["error"],
            json!({"Client": {"Action": {"NoItem": "default:gold"}}})
        );
    }

    #[test]
    fn nodes_and_objects_are_acted_on() {
        let server = Fake::start();
        let worker = holding(&server);
        let under = json!({"x": 2, "y": 7, "z": 3});
        let above = json!({"x": 2, "y": 8, "z": 3});
        // each request, and the interactions it makes: 0 starts digging,
        // 1 stops, 2 completes, 3 places, 4 uses, 5 activates
        for (request, actions) in [
            (
                json!({"StartDigging": {"pos": under, "above": above}}),
                &[0][..],
            ),
            (
                json!({"FinishDigging": {"pos": under, "above": above}}),
                &[2],
            ),
            (json!("StopDigging"), &[1]),
            (json!({"Place": {"under": under, "above": above}}), &[3]),
            (
                json!({"Place": {"under": under, "above": above, "sneaking": true}}),
                &[3],
            ),
            (json!({"PunchNode": {"pos": under}}), &[0, 1]),
            (json!({"RightClick": {"pos": under}}), &[3]),
            (json!({"Punch": {"object_id": 5}}), &[0]),
            (json!({"InteractObject": {"object_id": 5}}), &[3]),
            (json!({"UseItem": {"pointed": "Nothing"}}), &[4]),
            (
                json!({"UseItem": {"pointed": "Nothing", "sneaking": true}}),
                &[4],
            ),
            (json!("Activate"), &[5]),
            (
                json!({"Interact": {"action": "Activate", "pointed": "Nothing"}}),
                &[5],
            ),
        ] {
            ask(&worker, request.clone()).unwrap_or_else(|e| panic!("{request}: {e}"));
            for action in actions {
                assert_eq!(interaction(&server), *action, "{request}");
            }
        }
    }

    #[test]
    fn a_dig_runs_its_time_while_other_requests_are_answered() {
        let server = Fake::start();
        let worker = holding(&server);
        let pos = json!({"x": 2, "y": 7, "z": 3});
        let params = ask(&worker, json!({"Dig": {"pos": pos}})).unwrap();
        assert!(params["time"].as_f64().unwrap() > 0.0, "{params}");
        assert_eq!(interaction(&server), 0);
        ask(&worker, json!("State")).unwrap();
        assert_eq!(interaction(&server), 2);
        event(&worker, |e| e.get("DigFinishSent").is_some());
    }

    #[test]
    fn the_inventory_is_changed() {
        let server = Fake::start();
        let worker = holding(&server);
        let player = "CurrentPlayer";
        for request in [
            json!({"MoveItems": {"count": 1, "from_list": "main", "from_index": 2,
                                 "to_list": "main", "to_index": 0}}),
            json!({"DropItems": {"count": 1, "from_list": "main", "from_index": 2}}),
            json!({"Craft": {"count": 1}}),
            json!({"InventoryAction": {"action": {"Craft": {"count": 2, "craft_inv": player}}}}),
        ] {
            ask(&worker, request).unwrap();
            // TOSERVER_INVENTORY_ACTION
            server.gets(0x31);
        }
    }

    #[test]
    fn a_dead_player_comes_back() {
        let server = Fake::start();
        let worker = standing(&server);
        server.send(&ToClient::Hp {
            hp: 0,
            damage_effect: false,
        });
        server.send(&ToClient::ShowFormspec {
            formname: "__builtin:death".into(),
            formspec: "button_exit[0,0;1,1;btn_respawn;Respawn]".into(),
        });
        event(&worker, |e| e == "Died");
        ask(&worker, json!("Respawn")).unwrap();
        // TOSERVER_INVENTORY_FIELDS
        server.gets(0x3c);
    }

    const TO_FORM: u8 = 0x3c;
    const TO_NODE: u8 = 0x3b;

    /// Whether the client's next form answer holds all of these.
    fn answered(server: &Fake, command: u8, texts: &[&str]) -> bool {
        let payload = server.gets(command);
        let sent = String::from_utf8_lossy(&payload);
        texts.iter().all(|t| sent.contains(t))
    }

    const FORM: &str = "field[name;Name;]checkbox[0,0;sure;Sure;false]                        button_exit[0,1;2,1;done;Done]";

    #[test]
    fn a_form_is_read_and_answered_in_steps() {
        let server = Fake::start();
        let worker = joined(&server);
        let read = ask(&worker, json!({"OpenForm": {"formspec": FORM}})).unwrap();
        assert_eq!(read["inputs"], json!(["name", "sure"]));
        assert_eq!(read["buttons"], json!(["done"]));
        assert!(read["formspec"].is_object(), "{read}");

        // a step that cannot be done sends nothing at all
        let wrong = json!({"AnswerForm": {"formname": "x:y", "formspec": FORM, "steps": [
            {"SetChecked": {"name": "sure", "checked": true}},
            {"Press": {"button": "nope"}},
        ]}});
        let failed = ask(&worker, wrong).unwrap_err();
        assert!(matches!(&failed, Failure::Invalid(why) if why.contains("nope")));

        let right = json!({"AnswerForm": {"formname": "x:y", "formspec": FORM, "steps": [
            {"SetText": {"name": "name", "text": "Ferris"}},
            {"Press": {"button": "done"}},
        ]}});
        let sent = ask(&worker, right).unwrap();
        assert_eq!(sent[0]["fields"]["name"], "Ferris");
        assert_eq!(sent.as_array().unwrap().len(), 1);
        assert!(answered(&server, TO_FORM, &["x:y", "Ferris", "done"]));
    }

    #[test]
    fn a_nodes_own_form_is_answered() {
        let server = Fake::start();
        let worker = standing(&server);
        let pos = json!({"x": 1, "y": 7, "z": 3});
        let steps = json!([
            {"SetText": {"name": "note", "text": "hello"}},
            {"Press": {"button": "ok"}},
        ]);
        ask(
            &worker,
            json!({"AnswerNodeForm": {"pos": pos, "steps": steps}}),
        )
        .unwrap();
        assert!(answered(&server, TO_NODE, &["note", "hello"]));

        let bare = json!({"x": 2, "y": 7, "z": 3});
        let none = ask(
            &worker,
            json!({"AnswerNodeForm": {"pos": bare, "steps": []}}),
        );
        assert!(matches!(none, Err(Failure::Invalid(_))), "{none:?}");
    }

    #[test]
    fn fields_can_be_sent_as_they_are() {
        let server = Fake::start();
        let worker = standing(&server);
        let answer = json!({"fields": {"key": "value"}});
        ask(
            &worker,
            json!({"SendFormFields": {"formname": "a:b", "answer": answer}}),
        )
        .unwrap();
        assert!(answered(&server, TO_FORM, &["a:b", "key", "value"]));
        let pos = json!({"x": 1, "y": 7, "z": 3});
        ask(
            &worker,
            json!({"SendNodeFields": {"pos": pos, "answer": answer}}),
        )
        .unwrap();
        assert!(answered(&server, TO_NODE, &["key", "value"]));
    }
}
