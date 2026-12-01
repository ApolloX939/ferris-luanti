//! Integration tests against the survival test server: damage on, creative
//! mode off.
//!
//! These are opt-in (`#[ignore]`) and need the throwaway servers from
//! `docker/luanti-test` to be running:
//!
//! ```sh
//! cargo test -p ferris-luanti-session --test survival -- --ignored --test-threads=1
//! ```
//!
//! Set `FERRIS_LUANTI_SURVIVAL_SERVER` to override the address (default
//! `127.0.0.1:30011`). Only ever point this at a throwaway server.

// Test code: panicking on unexpected results is the point.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use ferris_luanti_session::client::Client;
use ferris_luanti_session::session::{Config, Event, MediaPolicy};
use ferris_luanti_session::srp::SrpLogin;
use tokio::time::timeout;

type TestClient = Client<SrpLogin>;

fn server_addr() -> String {
    std::env::var("FERRIS_LUANTI_SURVIVAL_SERVER").unwrap_or_else(|_| "127.0.0.1:30011".to_string())
}

/// Joins under a name no earlier run used, and waits to be placed.
async fn join(tag: &str) -> TestClient {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mut config = Config::new(format!("{tag}{}", nanos % 1_000_000_000));
    config.media = MediaPolicy::None;
    config.view_range = 2;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the survival server; is docker/luanti-test running?");
    client.wait_ready().await.expect("join");
    wait_until(&mut client, "a position and health", |c| {
        c.session().player().position().is_some() && c.session().player().hp().is_some()
    })
    .await;
    client
}

/// Reads events until `done` says the client has what the test waits for, and
/// returns the events read.
async fn wait_until(
    client: &mut TestClient,
    what: &str,
    mut done: impl FnMut(&TestClient) -> bool,
) -> Vec<Event> {
    let mut seen = Vec::new();
    timeout(Duration::from_secs(30), async {
        while !done(client) {
            let event = client
                .next_event()
                .await
                .expect("client error")
                .expect("the connection closed");
            seen.push(event);
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}; saw {seen:?}"));
    seen
}

#[tokio::test]
#[ignore = "needs the survival test server"]
async fn live_a_player_who_dies_is_told_and_can_respawn() {
    let mut client = join("die").await;
    assert_eq!(client.session().player().hp(), Some(20));

    client.send_command("ft_hurt", "3").await.unwrap();
    wait_until(&mut client, "the damage", |c| {
        c.session().player().hp() == Some(17)
    })
    .await;

    client.send_command("ft_hurt", "100").await.unwrap();
    let mut died = false;
    timeout(Duration::from_secs(30), async {
        while !died {
            let event = client.next_event().await.unwrap().unwrap();
            died = matches!(event, Event::Died);
        }
    })
    .await
    .expect("never told of the death");
    assert_eq!(client.session().player().hp(), Some(0));

    client.respawn().await.unwrap();
    wait_until(&mut client, "the respawn", |c| {
        c.session().player().hp() == Some(20)
    })
    .await;
    client.disconnect().await.unwrap();
}
