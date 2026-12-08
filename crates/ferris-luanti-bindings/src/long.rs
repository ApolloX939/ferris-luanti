//! Requests that take a while. They run beside the others, and can be
//! canceled.

use ferris_luanti::client::actions::{ActionError, PathWalk};
use ferris_luanti::client::{Client, ClientError};
use ferris_luanti::session::AuthProvider;
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::queue::{Queue, REQUEST_DONE};
use crate::worker::{Answer, seconds};
use crate::{Failure, Request};

/// Where the answer to a request goes.
pub(crate) enum Asker {
    /// To a call that is waiting for it.
    Call(std::sync::mpsc::Sender<Answer>),
    /// Into the events, under the id the program was given.
    Started(u64),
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
        }
    }
}

/// What is under way.
#[derive(Default)]
pub(crate) struct Long {
    walk: Option<(Asker, PathWalk)>,
}

impl Long {
    /// Starts a walk in the place of any other. Any other request is given
    /// back.
    pub(crate) fn start<A: AuthProvider>(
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
        if !live && matches!(request, Request::GoTo { .. } | Request::WalkPath { .. }) {
            asker.answer(queue, Err(ClientError::NoAnswer.into()));
            return None;
        }
        let walk = match request {
            Request::WalkPath { path, limit } => {
                seconds(limit).map(|limit| PathWalk::new(path, limit))
            }
            Request::GoTo { to, options, limit } => seconds(limit).and_then(|limit| {
                let path = client
                    .find_path(to, &options)
                    .map_err(|e| ClientError::Action(ActionError::Path(e)))?;
                Ok(PathWalk::new(path, limit))
            }),
            other => return Some((asker, other)),
        };
        match walk {
            Ok(walk) => self.walk = Some((asker, walk)),
            Err(e) => asker.answer(queue, Err(e)),
        }
        None
    }

    /// When [`step`](Self::step) is next to be called.
    pub(crate) fn due(&self) -> Option<Instant> {
        self.walk.as_ref().map(|(_, walk)| walk.due())
    }

    pub(crate) fn step<A: AuthProvider>(&mut self, client: &mut Client<A>, queue: &Queue) {
        let Some((_, walk)) = &mut self.walk else {
            return;
        };
        if let Some(done) = walk.step(client)
            && let Some((asker, _)) = self.walk.take()
        {
            asker.answer(queue, done.map(|()| Value::Null).map_err(Failure::from));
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
    pub(crate) fn cancel<A: AuthProvider>(
        &mut self,
        client: &mut Client<A>,
        queue: &Queue,
        id: Option<u64>,
    ) -> usize {
        let wanted = |asker: &Asker| match id {
            Some(id) => matches!(asker, Asker::Started(started) if *started == id),
            None => true,
        };
        if self.walk.as_ref().is_some_and(|(asker, _)| wanted(asker)) {
            self.cancel_walk(client, queue)
        } else {
            0
        }
    }

    /// Ends what is under way: there is no connection left for it.
    pub(crate) fn lost(&mut self, queue: &Queue) {
        if let Some((asker, _)) = self.walk.take() {
            asker.answer(queue, Err(ClientError::NoAnswer.into()));
        }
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
}
