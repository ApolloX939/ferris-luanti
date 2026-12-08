//! What happened, waiting for a program to read it.

use std::collections::{HashSet, VecDeque};
use std::fmt;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::Value;

/// How many events wait before the oldest are dropped, so that a program that
/// does not read them does not fill the memory.
pub const MAX_QUEUED_EVENTS: usize = 100_000;

/// The event that says what a started request came to.
pub(crate) const REQUEST_DONE: &str = "RequestDone";

/// What waiting for an event came to.
#[derive(Debug, Clone, PartialEq)]
pub enum Next {
    /// What happened.
    Event(Value),
    /// No more will come: why, or `None` for an ordinary end.
    Ended(Option<Value>),
    /// The time ran out.
    Timeout,
}

/// Called when there is something to read.
pub type Notify = Box<dyn Fn() + Send>;

#[derive(Default)]
struct Waiting {
    events: VecDeque<Value>,
    ignored: HashSet<String>,
    ended: Option<Option<Value>>,
    dropped: u64,
    /// How many started requests have not said what they came to.
    owed: u64,
}

pub(crate) struct Queue {
    limit: usize,
    waiting: Mutex<Waiting>,
    wake: Condvar,
    notify: Mutex<Option<Notify>>,
}

impl fmt::Debug for Queue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Queue")
            .field("limit", &self.limit)
            .finish_non_exhaustive()
    }
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // a panic elsewhere must not take everything else down with it
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The name of an event, from its JSON: `"Ready"`, or the key of
/// `{"Chat": {...}}`.
fn kind(event: &Value) -> Option<&str> {
    match event {
        Value::String(name) => Some(name),
        Value::Object(fields) => fields.keys().next().map(String::as_str),
        _ => None,
    }
}

impl Queue {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            limit,
            waiting: Mutex::default(),
            wake: Condvar::new(),
            notify: Mutex::new(None),
        }
    }

    /// A request was started: the end waits for what it comes to.
    pub(crate) fn expect(&self) {
        locked(&self.waiting).owed += 1;
    }

    pub(crate) fn push(&self, event: Value) {
        let was_empty = {
            let mut waiting = locked(&self.waiting);
            if kind(&event) == Some(REQUEST_DONE) {
                waiting.owed = waiting.owed.saturating_sub(1);
            }
            if kind(&event).is_some_and(|k| waiting.ignored.contains(k)) {
                return;
            }
            if waiting.events.len() >= self.limit {
                // what a started request came to is told nowhere else
                let oldest = waiting
                    .events
                    .iter()
                    .position(|e| kind(e) != Some(REQUEST_DONE));
                if let Some(oldest) = oldest {
                    waiting.events.remove(oldest);
                    waiting.dropped += 1;
                }
            }
            let was_empty = waiting.events.is_empty();
            waiting.events.push_back(event);
            was_empty
        };
        self.wake.notify_all();
        if was_empty {
            self.tell();
        }
    }

    /// No more events will come.
    pub(crate) fn end(&self, why: Option<Value>) {
        {
            let mut waiting = locked(&self.waiting);
            if waiting.ended.is_some() {
                return;
            }
            waiting.ended = Some(why);
        }
        self.wake.notify_all();
        self.tell();
    }

    pub(crate) fn ended(&self) -> bool {
        locked(&self.waiting).ended.is_some()
    }

    /// Leaves out events of these kinds, those waiting included.
    pub(crate) fn ignore(&self, kinds: impl IntoIterator<Item = String>) {
        let mut waiting = locked(&self.waiting);
        waiting.ignored = kinds.into_iter().collect();
        let Waiting {
            events, ignored, ..
        } = &mut *waiting;
        events.retain(|e| !kind(e).is_some_and(|k| ignored.contains(k)));
    }

    pub(crate) fn dropped(&self) -> u64 {
        locked(&self.waiting).dropped
    }

    /// The next event, waiting up to `limit` for one.
    pub(crate) fn wait(&self, limit: Duration) -> Next {
        let (mut waiting, _) = self
            .wake
            .wait_timeout_while(locked(&self.waiting), limit, |w| {
                w.events.is_empty() && (w.ended.is_none() || w.owed > 0)
            })
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match waiting.events.pop_front() {
            Some(event) => Next::Event(event),
            None if waiting.owed > 0 => Next::Timeout,
            None => waiting.ended.clone().map_or(Next::Timeout, Next::Ended),
        }
    }

    /// Sets what is called when an event arrives in an empty queue, and when
    /// the events end.
    pub(crate) fn set_notify(&self, notify: Option<Notify>) {
        *locked(&self.notify) = notify;
    }

    fn tell(&self) {
        if let Some(notify) = locked(&self.notify).as_ref() {
            notify();
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]

    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use serde_json::{Value, json};

    use super::*;

    const NOW: Duration = Duration::ZERO;

    fn next_event(queue: &Queue) -> Value {
        match queue.wait(NOW) {
            Next::Event(event) => event,
            other => panic!("no event: {other:?}"),
        }
    }

    #[test]
    fn events_are_read_in_the_order_they_came() {
        let queue = Queue::new(10);
        queue.push(json!("Ready"));
        queue.push(json!({"ObjectAdded": {"id": 1}}));
        assert_eq!(next_event(&queue), json!("Ready"));
        assert_eq!(next_event(&queue), json!({"ObjectAdded": {"id": 1}}));
        assert_eq!(queue.wait(Duration::from_millis(1)), Next::Timeout);
    }

    #[test]
    fn the_oldest_go_when_too_many_wait_and_are_counted() {
        let queue = Queue::new(2);
        for id in 0..5 {
            queue.push(json!({"ObjectAdded": {"id": id}}));
        }
        assert_eq!(queue.dropped(), 3);
        assert_eq!(next_event(&queue)["ObjectAdded"]["id"], 3);
        assert_eq!(next_event(&queue)["ObjectAdded"]["id"], 4);
    }

    #[test]
    fn kinds_a_program_ignores_are_not_kept() {
        let queue = Queue::new(10);
        queue.push(json!("PlayerListChanged"));
        queue.push(json!("Ready"));
        queue.ignore(["PlayerListChanged", "ObjectMoved"].map(String::from));
        queue.push(json!({"ObjectMoved": {"id": 1}}));
        // those already waiting went too, and none of them count as dropped
        assert_eq!(next_event(&queue), json!("Ready"));
        assert_eq!(queue.wait(NOW), Next::Timeout);
        assert_eq!(queue.dropped(), 0);
        // asking for them again
        queue.ignore([]);
        queue.push(json!("PlayerListChanged"));
        assert_eq!(next_event(&queue), json!("PlayerListChanged"));
    }

    #[test]
    fn the_end_comes_after_the_events_and_stays() {
        let queue = Queue::new(10);
        queue.push(json!("Ready"));
        queue.end(Some(json!("gone")));
        queue.end(None); // the first reason is kept
        assert!(queue.ended());
        assert_eq!(next_event(&queue), json!("Ready"));
        assert_eq!(queue.wait(NOW), Next::Ended(Some(json!("gone"))));
        assert_eq!(queue.wait(NOW), Next::Ended(Some(json!("gone"))));
    }

    #[test]
    fn a_wait_ends_when_an_event_arrives() {
        let queue = Arc::new(Queue::new(10));
        let other = Arc::clone(&queue);
        let pushing = std::thread::spawn(move || other.push(json!("Ready")));
        assert_eq!(
            queue.wait(Duration::from_secs(10)),
            Next::Event(json!("Ready"))
        );
        pushing.join().unwrap();
    }

    #[test]
    fn a_program_is_told_when_there_is_something_to_read() {
        let queue = Queue::new(10);
        let told = Arc::new(AtomicUsize::new(0));
        let counting = Arc::clone(&told);
        queue.set_notify(Some(Box::new(move || {
            counting.fetch_add(1, Ordering::SeqCst);
        })));
        queue.push(json!("Ready"));
        queue.push(json!("Ready"));
        assert_eq!(told.load(Ordering::SeqCst), 1, "only for an empty queue");
        queue.end(None);
        assert_eq!(told.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn what_a_started_request_came_to_is_not_dropped() {
        let queue = Queue::new(2);
        queue.push(json!({"RequestDone": {"id": 1}}));
        queue.push(json!("first"));
        queue.push(json!("second"));
        assert_eq!(queue.dropped(), 1);
        let kept = queue.wait(Duration::ZERO);
        assert_eq!(kept, Next::Event(json!({"RequestDone": {"id": 1}})));
        assert_eq!(queue.wait(Duration::ZERO), Next::Event(json!("second")));
    }

    #[test]
    fn the_end_waits_for_what_was_started() {
        let queue = Queue::new(2);
        queue.expect();
        queue.end(None);
        assert_eq!(queue.wait(Duration::ZERO), Next::Timeout);
        queue.push(json!({"RequestDone": {"id": 1}}));
        assert!(matches!(queue.wait(Duration::ZERO), Next::Event(_)));
        assert_eq!(queue.wait(Duration::ZERO), Next::Ended(None));
    }
}
