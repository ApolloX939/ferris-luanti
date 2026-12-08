//! The `serde` feature reaches the protocol types through the facade.
#![cfg(feature = "serde")]
// a test program: failing is how it reports
#![allow(clippy::unwrap_used)]

use ferris_luanti::prelude::*;

#[test]
fn protocol_types_have_a_json_form() {
    let stack = ItemStack::new("default:dirt", 3);
    let json = serde_json::to_string(&stack).unwrap();
    assert_eq!(serde_json::from_str::<ItemStack>(&json).unwrap(), stack);
}

#[test]
fn session_types_have_a_json_form() {
    let config: Config = serde_json::from_str(r#"{"player_name": "bot"}"#).unwrap();
    assert_eq!(config.player_name, "bot");
    assert_eq!(serde_json::to_string(&Event::Ready).unwrap(), r#""Ready""#);
}
