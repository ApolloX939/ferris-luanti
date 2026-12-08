//! The JSON form of what a program passes to the session and gets from it
//! (the `serde` feature).
#![cfg(feature = "serde")]
// helpers outside `#[test]` functions may unwrap too
#![allow(clippy::unwrap_used)]

use std::time::Duration;

use ferris_luanti_session::session::{AuthIntent, Config, MediaPolicy};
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
