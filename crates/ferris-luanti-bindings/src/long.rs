//! Requests that take a while. They run beside the others, and can be
//! canceled.

use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender};

use ferris_luanti::client::actions::{ActionError, PathWalk};
use ferris_luanti::client::commands::{CommandListing, CommandRun};
use ferris_luanti::client::{Client, ClientError};
use ferris_luanti::command::HelpError;
use ferris_luanti::session::{AuthProvider, Event};
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::queue::{Queue, REQUEST_DONE};
use crate::worker::{Answer, json, seconds};
use crate::{Failure, Request};

/// Where the answer to a request goes.
pub(crate) enum Asker {
    /// To a call that is waiting for it.
    Call(Sender<Answer>),
    /// Into the events, under the id the program was given.
    Started(u64),
    /// To a function of the caller's, which was given the id.
    Told(u64, Box<dyn FnOnce(Answer) + Send>),
}

impl Asker {
    pub(crate) fn answer(self, queue: &Queue, answer: Answer) {
        match self {
            // a call that stopped waiting needs no answer
            Self::Call(reply) => drop(reply.send(answer)),
            Self::Started(id) => queue.push(match answer {
                Ok(result) => json!({REQUEST_DONE: {"id": id, "result": result}}),
                Err(e) => json!({REQUEST_DONE: {"id": id, "error": e.to_json()}}),
            }),
            Self::Told(_, tell) => tell(answer),
        }
    }

    /// Whether a cancel of `id`, or of everything, means this one.
    fn is(&self, id: Option<u64>) -> bool {
        match id {
            Some(id) => matches!(self, Self::Started(of) | Self::Told(of, _) if *of == id),
            None => true,
        }
    }
}

/// Whether a command listens for this event.
pub(crate) fn is_heard(event: &Event) -> bool {
    matches!(event, Event::Chat { .. } | Event::ShowFormspec { .. })
}

/// A command under way.
enum Command {
    Run(CommandRun),
    List(CommandListing),
}

/// What is under way.
pub(crate) struct Long {
    /// The events that [`is_heard`] picks, as they are read.
    heard: Receiver<Event>,
    walk: Option<(Asker, PathWalk)>,
    command: Option<(Asker, Command)>,
    /// Commands waiting for their turn: their answers cannot be told apart.
    waiting: VecDeque<(Asker, Request)>,
}

impl Long {
    pub(crate) fn new(heard: Receiver<Event>) -> Self {
        Self {
            heard,
            walk: None,
            command: None,
            waiting: VecDeque::new(),
        }
    }

    /// Starts a walk, in the place of any other, or a command, after any
    /// other. Any other request is given back.
    pub(crate) async fn start<A: AuthProvider>(
        &mut self,
        client: &mut Client<A>,
        queue: &Queue,
        live: bool,
        asker: Asker,
        request: Request,
    ) -> Option<(Asker, Request)> {
        if matches!(
            request,
            Request::GoTo { .. }
                | Request::WalkPath { .. }
                | Request::Walk { .. }
                | Request::SetPosition { .. }
        ) {
            self.cancel_walk(client, queue);
        }
        let command = matches!(
            request,
            Request::RunCommand { .. } | Request::ListCommands { .. }
        );
        let walking = matches!(request, Request::GoTo { .. } | Request::WalkPath { .. });
        if !(command || walking) {
            return Some((asker, request));
        }
        if !live {
            asker.answer(queue, Err(ClientError::NoAnswer.into()));
        } else if command {
            self.waiting.push_back((asker, request));
            self.next_command(client, queue).await;
        } else {
            match walk(client, request) {
                Ok(walk) => self.walk = Some((asker, walk)),
                Err(e) => asker.answer(queue, Err(e)),
            }
        }
        None
    }

    /// Starts the next command, if none is under way.
    async fn next_command<A: AuthProvider>(&mut self, client: &mut Client<A>, queue: &Queue) {
        while self.command.is_none() {
            let Some((asker, request)) = self.waiting.pop_front() else {
                return;
            };
            let begun = match request {
                Request::RunCommand {
                    command,
                    args,
                    timing,
                } => CommandRun::begin(client, &command, &args, timing)
                    .await
                    .map(Command::Run),
                Request::ListCommands { timing } => CommandListing::begin(client, timing)
                    .await
                    .map(Command::List),
                // nothing else is made to wait
                _ => continue,
            };
            // what was read before it was sent is not for it
            while self.heard.try_recv().is_ok() {}
            match begun {
                Ok(command) => self.command = Some((asker, command)),
                Err(e) => asker.answer(queue, Err(e.into())),
            }
        }
    }

    /// Gives the command under way what has been read since the last time.
    pub(crate) async fn listen<A: AuthProvider>(&mut self, client: &mut Client<A>, queue: &Queue) {
        while let Ok(event) = self.heard.try_recv() {
            let outcome = match &mut self.command {
                Some((_, Command::Run(run))) => {
                    run.hear(&event);
                    None
                }
                Some((_, Command::List(listing))) => listing
                    .hear(client, &event)
                    .await
                    .map_err(Failure::from)
                    .and_then(|done| done.map(|commands| json(&commands)).transpose())
                    .transpose(),
                None => None,
            };
            if let Some(outcome) = outcome
                && let Some((asker, _)) = self.command.take()
            {
                asker.answer(queue, outcome);
                self.next_command(client, queue).await;
            }
        }
    }

    /// When [`step`](Self::step) is next to be called.
    pub(crate) fn due(&self) -> Option<Instant> {
        let walk = self.walk.as_ref().map(|(_, walk)| walk.due());
        let command = self.command.as_ref().map(|(_, command)| match command {
            Command::Run(run) => run.due(),
            Command::List(listing) => listing.due(),
        });
        walk.into_iter().chain(command).min()
    }

    /// Does what is due: a step of the walk, or the end of a command.
    pub(crate) async fn step<A: AuthProvider>(&mut self, client: &mut Client<A>, queue: &Queue) {
        let now = Instant::now();
        if let Some((_, walk)) = &mut self.walk
            && walk.due() <= now
            && let Some(done) = walk.step(client)
            && let Some((asker, _)) = self.walk.take()
        {
            asker.answer(queue, done.map(|()| Value::Null).map_err(Failure::from));
        }
        let over = self.command.take_if(|(_, command)| match command {
            Command::Run(run) => run.due() <= now,
            Command::List(listing) => listing.due() <= now,
        });
        if let Some((asker, command)) = over {
            asker.answer(
                queue,
                match command {
                    Command::Run(run) => json(&run.finish()),
                    Command::List(_) => Err(ClientError::Help(HelpError::NoForm).into()),
                },
            );
            self.next_command(client, queue).await;
        }
    }

    fn cancel_walk<A: AuthProvider>(&mut self, client: &mut Client<A>, queue: &Queue) -> usize {
        let Some((asker, _)) = self.walk.take() else {
            return 0;
        };
        // a walk that cannot be stopped is not walking
        let _ = PathWalk::stop(client);
        asker.answer(queue, Err(Failure::Canceled));
        1
    }

    /// Gives up the request with this id, or all of them. Says how many.
    pub(crate) async fn cancel<A: AuthProvider>(
        &mut self,
        client: &mut Client<A>,
        queue: &Queue,
        id: Option<u64>,
    ) -> usize {
        let mut canceled = 0;
        // those waiting first, so that none of them starts meanwhile
        for (asker, request) in std::mem::take(&mut self.waiting) {
            if asker.is(id) {
                asker.answer(queue, Err(Failure::Canceled));
                canceled += 1;
            } else {
                self.waiting.push_back((asker, request));
            }
        }
        if self.walk.as_ref().is_some_and(|(asker, _)| asker.is(id)) {
            canceled += self.cancel_walk(client, queue);
        }
        if let Some((asker, command)) = self.command.take_if(|(asker, _)| asker.is(id)) {
            if let Command::List(listing) = command {
                // with no connection there is no form left to close
                let _ = listing.cancel(client).await;
            }
            asker.answer(queue, Err(Failure::Canceled));
            canceled += 1;
            self.next_command(client, queue).await;
        }
        canceled
    }

    /// Ends what is under way: there is no connection left for it. A
    /// command keeps what it has heard.
    pub(crate) fn lost(&mut self, queue: &Queue) {
        let no_answer = || Err(ClientError::NoAnswer.into());
        if let Some((asker, _)) = self.walk.take() {
            asker.answer(queue, no_answer());
        }
        if let Some((asker, command)) = self.command.take() {
            let answer = match command {
                Command::Run(mut run) => {
                    while let Ok(event) = self.heard.try_recv() {
                        run.hear(&event);
                    }
                    json(&run.finish())
                }
                Command::List(_) => no_answer(),
            };
            asker.answer(queue, answer);
        }
        for (asker, _) in self.waiting.drain(..) {
            asker.answer(queue, no_answer());
        }
    }
}

fn walk<A: AuthProvider>(client: &mut Client<A>, request: Request) -> Result<PathWalk, Failure> {
    match request {
        Request::WalkPath { path, limit } => Ok(PathWalk::new(path, seconds(limit)?)),
        Request::GoTo { to, options, limit } => {
            let limit = seconds(limit)?;
            let path = client
                .find_path(to, &options)
                .map_err(|e| ClientError::Action(ActionError::Path(e)))?;
            Ok(PathWalk::new(path, limit))
        }
        other => Err(Failure::Invalid(format!("{other:?} is not a walk"))),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use serde_json::{Value, json};

    use crate::testing::Fake;
    use crate::worker::tests::{ask, event, standing};
    use crate::{Failure, Next, Request, Worker};

    fn start(worker: &Worker, request: Value) -> u64 {
        worker.start(serde_json::from_value(request).unwrap())
    }

    /// What the started request came to.
    fn done(worker: &Worker, id: u64) -> Value {
        let done = event(worker, |e| e["RequestDone"]["id"] == id);
        done["RequestDone"].clone()
    }

    fn go(x: i16) -> Value {
        json!({"GoTo": {"to": {"x": x, "y": 8, "z": 3}, "limit": 30}})
    }

    fn x(worker: &Worker) -> f64 {
        let player = worker.request(Request::Player).unwrap();
        player["position"]["x"].as_f64().unwrap()
    }

    fn walked_to(worker: &Worker, past: f64) {
        while x(worker) < past {
            std::thread::yield_now();
        }
    }

    fn canceled(result: &Value) -> bool {
        result["error"]["error"] == "Canceled"
    }

    #[test]
    fn a_started_request_says_what_it_came_to() {
        let server = Fake::start();
        let worker = standing(&server);
        let id = start(&worker, json!("State"));
        assert_eq!(done(&worker, id)["result"], "Ready");
        let id = start(&worker, json!("FlushMemory"));
        assert!(done(&worker, id)["error"]["message"].is_string());
    }

    #[test]
    fn other_requests_are_answered_during_a_walk() {
        let server = Fake::start();
        let worker = standing(&server);
        let id = start(&worker, go(12));
        // answered while still on the way
        walked_to(&worker, 4.0);
        assert!(x(&worker) < 11.0);
        assert_eq!(done(&worker, id)["result"], Value::Null);
        assert!((x(&worker) - 12.0).abs() < 0.5);
    }

    #[test]
    fn a_walk_is_canceled_by_its_id() {
        let server = Fake::start();
        let worker = standing(&server);
        let id = start(&worker, go(12));
        walked_to(&worker, 4.0);
        let cancel = json!({"Cancel": {"id": id}});
        assert_eq!(ask(&worker, cancel.clone()).unwrap(), 1);
        assert!(canceled(&done(&worker, id)));
        let stopped = x(&worker);
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(x(&worker) - stopped < 0.2, "{stopped} {}", x(&worker));
        assert_eq!(ask(&worker, cancel).unwrap(), 0);
    }

    #[test]
    fn a_new_walk_replaces_the_one_under_way() {
        let server = Fake::start();
        let worker = standing(&server);
        let there = start(&worker, go(12));
        walked_to(&worker, 4.0);
        let back = start(&worker, go(3));
        assert!(canceled(&done(&worker, there)));
        assert_eq!(done(&worker, back)["result"], Value::Null);
        assert!((x(&worker) - 3.0).abs() < 0.5);

        // being put somewhere ends a walk too
        let there = start(&worker, go(12));
        let put = json!({"SetPosition": {"position": {"x": 3.0, "y": 7.5, "z": 3.0}}});
        ask(&worker, put).unwrap();
        assert!(canceled(&done(&worker, there)));
    }

    #[test]
    fn a_waiting_call_is_canceled_from_another_thread() {
        let server = Fake::start();
        let worker = standing(&server);
        std::thread::scope(|scope| {
            let walking = scope.spawn(|| ask(&worker, go(12)));
            walked_to(&worker, 4.0);
            // with no id, everything under way
            assert_eq!(ask(&worker, json!({"Cancel": {}})).unwrap(), 1);
            let result = walking.join().unwrap();
            assert!(matches!(result, Err(Failure::Canceled)), "{result:?}");
        });
    }

    #[test]
    fn leaving_cancels_what_is_under_way() {
        let server = Fake::start();
        let worker = standing(&server);
        let id = start(&worker, go(12));
        worker.request(Request::Disconnect).unwrap();
        assert!(canceled(&done(&worker, id)));
        while !matches!(
            worker.next_event(std::time::Duration::from_secs(10)),
            Next::Ended(_)
        ) {}
        // nothing can be asked any more, and the result says so
        let id = start(&worker, json!("State"));
        assert_eq!(done(&worker, id)["error"]["error"], "Closed");
    }

    #[test]
    fn a_walk_ends_with_the_connection() {
        let server = Fake::start();
        let worker = standing(&server);
        let id = start(&worker, go(12));
        walked_to(&worker, 4.0);
        server.close();
        let lost = json!({"Client": "NoAnswer"});
        assert_eq!(done(&worker, id)["error"]["error"], lost);
        // and none begins without one
        let id = start(&worker, go(12));
        assert_eq!(done(&worker, id)["error"]["error"], lost);
    }

    // TOSERVER_CHAT_MESSAGE and TOSERVER_INVENTORY_FIELDS
    const CHAT: u8 = 0x32;
    const FIELDS: u8 = 0x3c;

    fn run(command: &str) -> Value {
        let timing = json!({"quiet": 0.3, "limit": 30});
        json!({"RunCommand": {"command": command, "timing": timing}})
    }

    #[test]
    fn commands_wait_their_turn_while_other_requests_are_answered() {
        let server = Fake::start();
        let worker = standing(&server);
        let first = start(&worker, run("first"));
        let second = start(&worker, run("second"));
        server.gets(CHAT);
        ask(&worker, json!("Player")).unwrap();
        // not until the first has its answer, so that they do not mix
        assert!(server.nothing(CHAT));
        server.says("one");
        assert_eq!(done(&worker, first)["result"]["lines"], json!(["one"]));
        server.gets(CHAT);
        server.says("two");
        assert_eq!(done(&worker, second)["result"]["lines"], json!(["two"]));
    }

    #[test]
    fn a_command_is_canceled_waiting_or_running() {
        let server = Fake::start();
        let worker = standing(&server);
        let running = start(&worker, run("a"));
        let waiting = start(&worker, run("b"));
        server.gets(CHAT);
        let cancel = |id| ask(&worker, json!({"Cancel": {"id": id}})).unwrap();
        assert_eq!(cancel(waiting), 1);
        assert!(canceled(&done(&worker, waiting)));
        let next = start(&worker, run("c"));
        assert_eq!(cancel(running), 1);
        assert!(canceled(&done(&worker, running)));
        server.gets(CHAT);
        // a walk replaces only a walk
        let walk = start(&worker, go(6));
        assert_eq!(done(&worker, walk)["result"], Value::Null);
        server.says("three");
        assert_eq!(done(&worker, next)["result"]["lines"], json!(["three"]));
    }

    #[test]
    fn a_command_keeps_what_it_heard_when_the_connection_ends() {
        let server = Fake::start();
        let worker = standing(&server);
        let running = start(&worker, run("a"));
        let waiting = start(&worker, run("b"));
        server.gets(CHAT);
        server.says("one");
        event(&worker, |e| e.get("Chat").is_some());
        server.close();
        assert_eq!(done(&worker, running)["result"]["lines"], json!(["one"]));
        let lost = json!({"Client": "NoAnswer"});
        assert_eq!(done(&worker, waiting)["error"]["error"], lost);
    }

    #[test]
    fn commands_are_listed_while_other_requests_are_answered() {
        let server = Fake::start();
        let worker = standing(&server);
        let id = start(&worker, json!({"ListCommands": {}}));
        server.gets(CHAT);
        server.shows_help("");
        for description in ["Get help", "Ban"] {
            server.gets(FIELDS);
            ask(&worker, json!("Player")).unwrap();
            server.shows_help(description);
        }
        let list = done(&worker, id)["result"].clone();
        assert_eq!(list[0]["description"], "Get help", "{list}");
        assert_eq!(list[1]["name"], "ban");
    }

    #[test]
    fn a_listing_given_up_on_the_way_closes_the_form() {
        let server = Fake::start();
        let worker = standing(&server);
        let id = start(&worker, json!({"ListCommands": {}}));
        server.gets(CHAT);
        server.shows_help("");
        server.gets(FIELDS);
        assert_eq!(ask(&worker, json!({"Cancel": {}})).unwrap(), 1);
        assert!(canceled(&done(&worker, id)));
        let fields = server.gets(FIELDS);
        assert!(fields.windows(4).any(|w| w == b"quit"));
    }

    #[test]
    fn a_request_can_report_to_the_caller_and_be_canceled() {
        let server = Fake::start();
        let worker = standing(&server);
        let (tell, told) = std::sync::mpsc::channel();
        let state = tell.clone();
        worker.request_with(Request::State, move |answer| {
            let _ = state.send(answer);
        });
        let limit = std::time::Duration::from_secs(10);
        assert_eq!(told.recv_timeout(limit).unwrap().unwrap(), "Ready");

        let walk = serde_json::from_value(go(12)).unwrap();
        let id = worker.request_with(walk, move |answer| {
            let _ = tell.send(answer);
        });
        walked_to(&worker, 4.0);
        assert_eq!(ask(&worker, json!({"Cancel": {"id": id}})).unwrap(), 1);
        let answer = told.recv_timeout(limit).unwrap();
        assert!(matches!(answer, Err(Failure::Canceled)), "{answer:?}");

        // once the client has left, it is told so
        worker.request(Request::Disconnect).unwrap();
        let (tell, told) = std::sync::mpsc::channel();
        worker.request_with(Request::State, move |answer| {
            let _ = tell.send(answer);
        });
        let answer = told.recv_timeout(limit).unwrap();
        assert!(matches!(answer, Err(Failure::Closed)), "{answer:?}");
    }

    #[test]
    fn leaving_says_how_much_chat_was_never_sent() {
        let server = Fake::start();
        let worker = standing(&server);
        for _ in 0..7 {
            ask(&worker, json!({"SendChat": {"text": "hi"}})).unwrap();
        }
        let left = ask(&worker, json!("Disconnect")).unwrap();
        assert_eq!(left, json!({"unsent_chat": 2}));
    }
}
