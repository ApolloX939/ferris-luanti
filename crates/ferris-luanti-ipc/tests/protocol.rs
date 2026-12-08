//! The helper's side of the line protocol, with a bot that is made up.

// Test code: panicking on unexpected results is the point.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::{Fake, Helper};
use ferris_luanti_bindings::Failure;
use serde_json::{Value, json};

#[test]
fn it_greets_with_its_version_and_protocol() {
    let mut helper = Helper::start(Fake::new());
    assert_eq!(
        helper.read(),
        json!({"hello": {"version": env!("CARGO_PKG_VERSION"), "protocol": 1}})
    );
}

#[test]
fn it_logs_in_and_does_requests() {
    let fake = Fake::new();
    let mut helper = Helper::joined(&fake);
    assert_eq!(fake.name(), "bot");
    helper.say(&json!({"request": {"id": 2, "request": "Players"}}));
    assert_eq!(
        helper.read(),
        json!({"answer": {"id": 2, "ok": {"asked": "Players"}}})
    );
}

#[test]
fn a_request_that_fails_says_why() {
    let mut helper = Helper::joined(&Fake::new());
    // the fake refuses this one
    helper.say(&json!({"request": {"id": 2, "request": "Respawn"}}));
    assert_eq!(
        helper.read(),
        json!({"answer": {"id": 2, "error": Failure::Canceled.to_json()}})
    );
}

#[test]
fn a_request_that_cannot_be_read_is_answered_too() {
    let mut helper = Helper::joined(&Fake::new());
    helper.say(&json!({"request": {"id": 2, "request": "Nonsense"}}));
    let answer = helper.read();
    assert_eq!(answer["answer"]["id"], 2);
    assert!(
        answer["answer"]["error"]["error"]["Invalid"]
            .as_str()
            .unwrap()
            .contains("Nonsense"),
        "{answer}"
    );
    // and a line that is no message at all is passed over
    helper.line("not json");
    helper.say(&json!({"request": {"id": 3, "request": "State"}}));
    assert_eq!(helper.read()["answer"]["id"], 3);
}

#[test]
fn a_refused_login_is_answered() {
    let mut helper = Helper::start(Fake::refusing());
    helper.read();
    helper.say(&Helper::login(1));
    assert_eq!(
        helper.read(),
        json!({"answer": {"id": 1, "error": Failure::Closed.to_json()}})
    );
}

#[test]
fn nothing_is_done_before_logging_in() {
    let mut helper = Helper::start(Fake::new());
    helper.read();
    helper.say(&json!({"request": {"id": 7, "request": "State"}}));
    assert_eq!(
        helper.read(),
        json!({"answer": {"id": 7, "error": Failure::Closed.to_json()}})
    );
}

#[test]
fn the_end_of_the_input_lets_go_of_the_bot() {
    let fake = Fake::new();
    let helper = Helper::joined(&fake);
    assert!(!fake.dropped());
    // as when the program ends without saying goodbye
    let rest: Vec<Value> = helper.finish();
    assert_eq!(rest, Vec::<Value>::new());
    assert!(fake.dropped());
}

#[test]
fn events_are_sent_only_as_they_are_asked_for() {
    let fake = Fake::new();
    let mut helper = Helper::joined(&fake);
    fake.happens(json!("Ready"));
    fake.happens(json!({"Chat": {"message": "hi"}}));
    fake.happens(json!("Third"));
    // none yet: the next thing heard is the answer
    helper.say(&json!({"request": {"id": 2, "request": "State"}}));
    assert_eq!(helper.read()["answer"]["id"], 2);
    helper.say(&json!({"events": {"count": 2}}));
    assert_eq!(helper.read(), json!({"event": "Ready"}));
    assert_eq!(helper.read(), json!({"event": {"Chat": {"message": "hi"}}}));
    helper.say(&json!({"request": {"id": 3, "request": "State"}}));
    assert_eq!(helper.read()["answer"]["id"], 3);
    helper.say(&json!({"events": {"count": 5}}));
    assert_eq!(helper.read(), json!({"event": "Third"}));
}

#[test]
fn the_end_of_the_events_is_said_once() {
    let fake = Fake::new();
    let mut helper = Helper::joined(&fake);
    fake.happens(json!("Ready"));
    fake.ends(Some(json!({"message": "gone"})));
    helper.say(&json!({"events": {"count": 5}}));
    assert_eq!(helper.read(), json!({"event": "Ready"}));
    assert_eq!(helper.read(), json!({"ended": {"message": "gone"}}));
    helper.say(&json!({"events": {"count": 5}}));
    assert_eq!(helper.finish(), Vec::<Value>::new());
}

#[test]
fn events_can_be_ignored_and_the_dropped_ones_counted() {
    let fake = Fake::new();
    let mut helper = Helper::joined(&fake);
    helper.say(&json!({"ignore_events": {"id": 2, "kinds": ["ObjectMoved"]}}));
    assert_eq!(helper.read(), json!({"answer": {"id": 2, "ok": null}}));
    assert_eq!(fake.ignored(), ["ObjectMoved"]);
    helper.say(&json!({"dropped_events": {"id": 3}}));
    assert_eq!(helper.read(), json!({"answer": {"id": 3, "ok": 4}}));
}

#[test]
fn a_request_under_way_can_be_canceled() {
    let fake = Fake::new();
    let mut helper = Helper::joined(&fake);
    // the fake answers this one only when it is canceled
    helper.say(&json!({"request": {"id": 40, "request": {"ListCommands": {}}}}));
    helper.say(&json!({"cancel": {"id": 40}}));
    assert_eq!(
        helper.read(),
        json!({"answer": {"id": 40, "error": Failure::Canceled.to_json()}})
    );
    // one that has its answer, or never was, is no longer there to cancel
    helper.say(&json!({"cancel": {"id": 40}}));
    helper.say(&json!({"cancel": {"id": 99}}));
    helper.say(&json!({"request": {"id": 41, "request": "State"}}));
    assert_eq!(helper.read()["answer"]["id"], 41);
    assert_eq!(fake.cancels(), 1);
}
