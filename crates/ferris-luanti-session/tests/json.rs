//! The JSON form of what a program passes to the session and gets from it
//! (the `serde` feature).
#![cfg(feature = "serde")]
// helpers outside `#[test]` functions may unwrap too
#![allow(clippy::unwrap_used)]

use std::time::Duration;

use ferris_luanti_proto::map::{MapBlock, Node};
use ferris_luanti_proto::message::{AuthMethods, ChatKind, DenyReason, ToClient};
use ferris_luanti_proto::wire::{V3f, V3s16};
use ferris_luanti_session::reconnect::ReconnectCause;
use ferris_luanti_session::session::{AuthIntent, Config, Event, MediaPolicy, MediaSource};
use serde_json::{Value, json};

fn config(value: Value) -> Result<Config, String> {
    serde_json::from_value(value).map_err(|e| e.to_string())
}

#[test]
fn settings_need_only_a_name() {
    let read = config(json!({"player_name": "bot"})).unwrap();
    // everything else is as `Config::new` has it
    assert_eq!(
        serde_json::to_value(&read).unwrap(),
        serde_json::to_value(Config::new("bot")).unwrap()
    );
    assert_eq!(read.view_range, 4);
    assert_eq!(read.join_timeout, Some(Duration::from_secs(30)));
    assert!(config(json!({})).unwrap_err().contains("player_name"));
}

#[test]
fn a_misspelled_setting_is_refused() {
    let typo = config(json!({"player_name": "bot", "veiw_range": 2}));
    assert!(typo.unwrap_err().contains("veiw_range"));
    let nested = config(json!({"player_name": "bot", "chat": {"brust": 1.0}}));
    assert!(nested.unwrap_err().contains("brust"));
}

#[test]
fn times_are_seconds() {
    let read = config(json!({"player_name": "bot", "join_timeout": 1.5})).unwrap();
    assert_eq!(read.join_timeout, Some(Duration::from_millis(1500)));
    assert_eq!(serde_json::to_value(&read).unwrap()["join_timeout"], 1.5);
    // null waits for ever
    let read = config(json!({"player_name": "bot", "join_timeout": null})).unwrap();
    assert_eq!(read.join_timeout, None);
    for bad in [json!(-1.0), json!(1e300), json!("soon")] {
        assert!(config(json!({"player_name": "bot", "join_timeout": bad})).is_err());
    }
}

#[test]
fn settings_come_back_as_they_were() {
    let mut written = Config::new("bot");
    written.language = "de".into();
    written.intent = AuthIntent::LoginOnly;
    written.media = MediaPolicy::Only(vec!["a.png".into()]);
    written.chat.max_queue = None;
    written.block_margin = None;
    written.view_range = 2;
    let json = serde_json::to_value(&written).unwrap();
    // a cache is a program's own object, with no JSON form
    assert!(json.get("media_cache").is_none(), "{json}");
    let read = config(json.clone()).unwrap();
    assert_eq!(serde_json::to_value(read).unwrap(), json);
}

#[test]
fn an_event_is_named_by_what_happened() {
    let json = |event: &Event| serde_json::to_value(event).unwrap();
    assert_eq!(json(&Event::Ready), json!("Ready"));
    assert_eq!(
        json(&Event::HealthChanged {
            hp: 19,
            damage_effect: true
        }),
        json!({"HealthChanged": {"hp": 19, "damage_effect": true}})
    );
    let reconnecting = Event::Reconnecting {
        cause: ReconnectCause::ServerRequest,
        attempt: 1,
        attempts: 3,
        delay: Duration::from_millis(1500),
    };
    assert_eq!(
        json(&reconnecting),
        json!({"Reconnecting": {
            "cause": "ServerRequest", "attempt": 1, "attempts": 3, "delay": 1.5
        }})
    );
}

#[test]
fn events_come_back_as_they_were() {
    let at = V3s16 { x: -1, y: 2, z: 3 };
    for event in [
        Event::Authenticated {
            map_seed: u64::MAX,
            send_interval: 0.1,
            sudo_auth_methods: AuthMethods(2),
        },
        Event::Denied {
            reason: DenyReason::AlreadyConnected,
            custom_reason: String::new(),
            reconnect: false,
        },
        Event::MediaReceived {
            name: "a.png".into(),
            sha1: [7; 20],
            size: 3,
            data: Some(vec![0, 1, 255]),
            source: MediaSource::Http,
        },
        Event::NodeChanged {
            pos: at,
            node: Node::new(9),
        },
        Event::BlocksForgotten {
            blocks: vec![(at, MapBlock::filled(Node::new(7)))],
        },
        Event::Moved {
            position: V3f {
                x: 0.5,
                y: 8.5,
                z: -2.0,
            },
            pitch: 1.0,
            yaw: 90.0,
        },
        Event::Chat {
            kind: ChatKind::Raw,
            sender: String::new(),
            message: "<a> hi".into(),
            timestamp: 5,
        },
        Event::Message(ToClient::TimeOfDay {
            time: 6000,
            speed: 72.0,
        }),
    ] {
        let json = serde_json::to_string(&event).unwrap();
        assert_eq!(
            serde_json::from_str::<Event>(&json).unwrap(),
            event,
            "{json}"
        );
    }
}
