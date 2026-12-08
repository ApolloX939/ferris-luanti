//! The JSON form of what a program passes to the session and gets from it
//! (the `serde` feature).
#![cfg(feature = "serde")]
// helpers outside `#[test]` functions may unwrap too
#![allow(clippy::unwrap_used)]

use std::time::Duration;

use ferris_luanti_proto::map::{MapBlock, Node};
use ferris_luanti_proto::message::{AuthMethods, ChatKind, DenyReason, ToClient};
use ferris_luanti_proto::wire::{V3f, V3s16, WireError};
use ferris_luanti_session::client::ClientError;
use ferris_luanti_session::client::actions::ActionError;
use ferris_luanti_session::command::{
    CommandFailure, CommandInfo, CommandReply, HelpError, ReplyTiming,
};
use ferris_luanti_session::net::TransportError;
use ferris_luanti_session::path::{PathError, PathOptions};
use ferris_luanti_session::physics::{Hazard, WalkInput};
use ferris_luanti_session::player::Player;
use ferris_luanti_session::reconnect::{Reconnect, ReconnectCause};
use ferris_luanti_session::session::{
    AuthError, AuthIntent, ChatError, Config, DigError, Event, InteractError, Keys, Mechanism,
    MediaPolicy, MediaSource, Session, SessionError, State, WalkError,
};
use ferris_luanti_session::srp::SrpLogin;
use ferris_luanti_session::transport::connection::{CloseReason, ConnError};
use ferris_luanti_session::transport::split::SplitError;
use ferris_luanti_session::world::DroppedItem;
use serde::Serialize;
use serde::de::DeserializeOwned;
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

/// A setting left out is as the default has it, an unknown one is refused,
/// and all of them come back as written.
fn settings_with_defaults<T>(partial: Value, expected: &T)
where
    T: Serialize + DeserializeOwned + Default + PartialEq + std::fmt::Debug,
{
    assert_eq!(&serde_json::from_value::<T>(partial).unwrap(), expected);
    assert_eq!(
        serde_json::from_value::<T>(json!({})).unwrap(),
        T::default()
    );
    let unknown = serde_json::from_value::<T>(json!({"nonsense": 1}));
    assert!(unknown.unwrap_err().to_string().contains("nonsense"));
    let written = serde_json::to_value(expected).unwrap();
    assert_eq!(&serde_json::from_value::<T>(written).unwrap(), expected);
}

#[test]
fn the_other_settings_need_only_what_differs() {
    let mut reconnect = Reconnect::new();
    reconnect.kicked = true;
    reconnect.delay = Duration::from_millis(2500);
    settings_with_defaults(json!({"kicked": true, "delay": 2.5}), &reconnect);

    let mut timing = ReplyTiming::default();
    timing.quiet = Duration::from_millis(500);
    timing.limit = Duration::from_secs(20);
    settings_with_defaults(json!({"quiet": 0.5, "limit": 20}), &timing);

    settings_with_defaults(
        json!({"max_drop": 1}),
        &PathOptions::default().with_max_drop(1),
    );
    settings_with_defaults(
        json!({"heading": 90.0, "speed": 1.0, "jump": true}),
        &WalkInput::new(90.0, 1.0).with_jump(true),
    );

    let keys = Keys {
        sneak: true,
        ..Keys::default()
    };
    settings_with_defaults(json!({"sneak": true}), &keys);
}

fn comes_back<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(value: &T) {
    let json = serde_json::to_string(value).unwrap();
    assert_eq!(&serde_json::from_str::<T>(&json).unwrap(), value, "{json}");
}

#[test]
fn what_a_program_reads_comes_back_as_it_was() {
    comes_back(&CommandReply {
        lines: vec!["-!- Invalid command: nope".into()],
        failure: Some(CommandFailure::Unknown),
    });
    // a command's description is built by the library: read one, write it
    let help = json!({
        "mod_name": "*builtin*", "name": "help", "params": "", "allowed": true,
        "description": "Get help"
    });
    let info: CommandInfo = serde_json::from_value(help.clone()).unwrap();
    assert_eq!(serde_json::to_value(info).unwrap(), help);
    comes_back(&DroppedItem {
        id: 4,
        name: "default:dirt".into(),
        count: 2,
        position: V3f::default(),
    });
    comes_back(&Hazard {
        damage_per_second: 4,
        drowning: 0,
    });
    let session = Session::new(Config::new("bot"), SrpLogin::new("pw"), Duration::ZERO).unwrap();
    comes_back::<Player>(session.player());
    comes_back(&session.state());
    comes_back(&State::Authenticating(Mechanism::Srp));
}

#[test]
fn errors_say_what_went_wrong() {
    let lost = ClientError::Action(ActionError::Path(PathError::NoPath));
    assert_eq!(
        serde_json::to_value(&lost).unwrap(),
        json!({"Action": {"Path": "NoPath"}})
    );
    // what the system said is only text, and so only written
    let refused = std::io::Error::other("connection refused");
    assert_eq!(
        serde_json::to_value(ClientError::Transport(TransportError::Io(refused))).unwrap(),
        json!({"Transport": {"Io": "connection refused"}})
    );
    let denied = ClientError::Denied {
        reason: DenyReason::WrongPassword,
        custom_reason: String::new(),
    };
    assert_eq!(
        serde_json::to_value(&denied).unwrap(),
        json!({"Denied": {"reason": "WrongPassword", "custom_reason": ""}})
    );

    comes_back(&SessionError::Auth(AuthError("no".into())));
    comes_back(&SessionError::Wire(WireError::TooLarge));
    comes_back(&ChatError::NotJoined);
    comes_back(&InteractError::NoPosition);
    comes_back(&DigError::OutOfReach);
    comes_back(&WalkError::NoPosition);
    comes_back(&HelpError::NoForm);
    comes_back(&ConnError::Split(SplitError::TooLarge));
    comes_back(&CloseReason::Remote);
    comes_back(&ActionError::NoItem("default:dirt".into()));
}
