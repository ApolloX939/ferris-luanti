//! Integration tests against a real Luanti 5.18.0 server.
//!
//! These are opt-in (`#[ignore]`) and need the throwaway server from
//! `docker/luanti-test` to be running. Run them with:
//!
//! ```sh
//! cargo test -p ferris-luanti-session --test server -- --ignored --nocapture --test-threads=1
//! ```
//!
//! One at a time is the reliable way: the tests share one world, and some
//! of them dig, build and walk with timing the server checks, which a
//! dozen clients at once on a small test server can disturb. (The ones that
//! change the world take turns by themselves, and pick fresh ground, but
//! that does not help with a busy server.)
//!
//! Set `FERRIS_LUANTI_TEST_SERVER` to override the address (default
//! `127.0.0.1:30010`). Only ever point this at a throwaway server.

// Test code: panicking on unexpected results is the point.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use ferris_luanti_proto::message::{ToClient, ToServer};
use ferris_luanti_session::client::ClientError;
use ferris_luanti_session::net::UdpTransport;
use ferris_luanti_session::reconnect::{Reconnect, ReconnectCause};
use ferris_luanti_session::session::{
    AuthError, AuthProvider, Config, Mechanism, Session, SessionError, State,
};
use tokio::time::{Instant, timeout};

fn server_addr() -> String {
    std::env::var("FERRIS_LUANTI_TEST_SERVER").unwrap_or_else(|_| "127.0.0.1:30010".to_string())
}

/// Records which mechanism the server asked for, then refuses to continue.
///
/// Refusing keeps the test from sending anything that would register an
/// account on the server.
#[derive(Clone, Default)]
struct RecordingAuth {
    mechanisms: Arc<Mutex<Vec<Mechanism>>>,
}

impl AuthProvider for RecordingAuth {
    fn start(&mut self, mechanism: Mechanism, _player_name: &str) -> Result<ToServer, AuthError> {
        self.mechanisms.lock().unwrap().push(mechanism);
        Err(AuthError(
            "integration test stops before authenticating".into(),
        ))
    }

    fn challenge(&mut self, _salt: &[u8], _bytes_b: &[u8]) -> Result<ToServer, AuthError> {
        Err(AuthError("unexpected challenge".into()))
    }
}

/// Runs `session` over `transport` until `done` says to stop or time runs out.
async fn drive<A: AuthProvider>(
    transport: &mut UdpTransport,
    session: &mut Session<A>,
    start: Instant,
    done: impl Fn(&Session<A>) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline && !done(session) {
        while let Some(out) = session.poll_send() {
            transport
                .send(out.channel, &out.payload, out.reliable)
                .await
                .expect("send failed");
        }
        // wake at least every 100ms so the session's timers run
        if let Ok(next) = timeout(Duration::from_millis(100), transport.next()).await {
            match next.expect("transport error") {
                Some(incoming) => {
                    let _ = session.handle_payload(&incoming.data, start.elapsed());
                }
                None => panic!("connection closed: {:?}", transport.connection().state()),
            }
        }
        session.handle_timeout(start.elapsed());
    }
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn handshake_reaches_authentication() {
    let start = Instant::now();
    let mut transport = UdpTransport::connect(server_addr())
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");

    let auth = RecordingAuth::default();
    let mechanisms = auth.mechanisms.clone();
    let mut session = Session::new(Config::new("ferris_it"), auth, start.elapsed()).unwrap();

    drive(&mut transport, &mut session, start, |s| {
        !matches!(s.state(), State::AwaitingHello)
    })
    .await;

    // The server answered our Init with a Hello announcing its protocol (54
    // for 5.18.0, down to 46 for 5.10.0), and a fresh server offers
    // first-login registration.
    let protocol = session.server_protocol().expect("no usable Hello");
    assert!((46..=54).contains(&protocol), "protocol {protocol}");
    assert_eq!(*mechanisms.lock().unwrap(), vec![Mechanism::FirstSrp]);
    assert_eq!(session.state(), State::Failed);
    assert!(matches!(session.error(), Some(SessionError::Auth(_))));

    // the transport side is healthy: peer id assigned, nothing timed out
    assert_ne!(transport.connection().peer_id(), 0, "no peer id assigned");
}

// ---------------------------------------------------------------------------
// Real logins. These create accounts on the throwaway server (in its
// gitignored world), with a fresh name each run.
// ---------------------------------------------------------------------------

use ferris_luanti_proto::message::DenyReason;
use ferris_luanti_session::session::{Event, MediaPolicy, MediaSource};
use ferris_luanti_session::srp::SrpLogin;

/// Delegates to another provider and records the mechanisms it was asked for.
struct Recording<A> {
    inner: A,
    mechanisms: Arc<Mutex<Vec<Mechanism>>>,
}

impl<A: AuthProvider> AuthProvider for Recording<A> {
    fn start(&mut self, mechanism: Mechanism, player_name: &str) -> Result<ToServer, AuthError> {
        self.mechanisms.lock().unwrap().push(mechanism);
        self.inner.start(mechanism, player_name)
    }

    fn challenge(&mut self, salt: &[u8], bytes_b: &[u8]) -> Result<ToServer, AuthError> {
        self.inner.challenge(salt, bytes_b)
    }
}

struct Outcome {
    mechanisms: Vec<Mechanism>,
    state: State,
    events: Vec<Event>,
}

/// A name unlikely to exist yet: mixed case (so the lowercase-versus-original
/// handling in SRP is exercised) and within Luanti's 20 character limit.
fn unique_name(tag: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("Fit{tag}{:x}", nanos & 0xff_ffff_ffff)
}

/// Joins as `name` with `password` and stops once the session is accepted,
/// denied, or has failed.
async fn attempt(name: &str, password: &str) -> Outcome {
    let start = Instant::now();
    let mut transport = UdpTransport::connect(server_addr())
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");
    let mechanisms = Arc::new(Mutex::new(Vec::new()));
    let auth = Recording {
        inner: SrpLogin::new(password),
        mechanisms: mechanisms.clone(),
    };
    let mut session = Session::new(Config::new(name), auth, start.elapsed()).unwrap();

    drive(&mut transport, &mut session, start, |s| {
        matches!(s.state(), State::Joining | State::Denied | State::Failed)
    })
    .await;

    let events: Vec<Event> = std::iter::from_fn(|| session.poll_event()).collect();
    let state = session.state();
    if state == State::Joining {
        transport.disconnect().await.expect("disconnect failed");
    }
    let mechanisms = mechanisms.lock().unwrap().clone();
    Outcome {
        mechanisms,
        state,
        events,
    }
}

fn authenticated(outcome: &Outcome) -> bool {
    outcome
        .events
        .iter()
        .any(|e| matches!(e, Event::Authenticated { .. }))
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn register_then_login_then_wrong_password() {
    let name = unique_name("a");
    let password = "correct horse battery";

    // 1. a new name: the server offers registration and accepts our verifier
    let registered = attempt(&name, password).await;
    assert_eq!(registered.mechanisms, vec![Mechanism::FirstSrp], "{name}");
    assert_eq!(
        registered.state,
        State::Joining,
        "registration: {:?}",
        registered.events
    );
    assert!(authenticated(&registered), "{:?}", registered.events);

    // 2. the same name and password: full SRP, and the server accepts our proof
    let logged_in = attempt(&name, password).await;
    assert_eq!(logged_in.mechanisms, vec![Mechanism::Srp], "{name}");
    assert_eq!(
        logged_in.state,
        State::Joining,
        "login: {:?}",
        logged_in.events
    );
    assert!(authenticated(&logged_in), "{:?}", logged_in.events);

    // 3. a wrong password: the server rejects our proof
    let wrong = attempt(&name, "not the password").await;
    assert_eq!(wrong.mechanisms, vec![Mechanism::Srp]);
    assert_eq!(wrong.state, State::Denied, "{:?}", wrong.events);
    assert!(
        wrong.events.iter().any(|e| matches!(
            e,
            Event::Denied {
                reason: DenyReason::WrongPassword,
                ..
            }
        )),
        "{:?}",
        wrong.events
    );
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn register_and_login_with_an_empty_password() {
    let name = unique_name("e");
    let registered = attempt(&name, "").await;
    assert_eq!(registered.mechanisms, vec![Mechanism::FirstSrp], "{name}");
    assert_eq!(registered.state, State::Joining, "{:?}", registered.events);

    let logged_in = attempt(&name, "").await;
    assert_eq!(logged_in.mechanisms, vec![Mechanism::Srp], "{name}");
    assert_eq!(logged_in.state, State::Joining, "{:?}", logged_in.events);
    assert!(authenticated(&logged_in));
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn client_joins_through_content_to_ready() {
    use ferris_luanti_session::client::Client;

    let name = unique_name("c");
    let mut client = Client::connect(server_addr(), Config::new(&name), SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");

    let mut seen = Vec::new();
    let joined = timeout(Duration::from_secs(30), async {
        while let Some(event) = client.next_event().await.expect("client error") {
            let ready = matches!(event, Event::Ready);
            seen.push(event);
            if ready {
                return true;
            }
        }
        false
    })
    .await;
    assert_eq!(joined, Ok(true), "never became ready; saw {seen:#?}");
    assert_eq!(client.session().state(), State::Ready);

    // Print a summary rather than the (large) payloads.
    for event in &seen {
        match event {
            Event::Authenticated { send_interval, .. } => {
                // a float of a fraction of a second (the server's step), not
                // the garbage an f1000 misreading gave
                assert!(
                    *send_interval > 0.0 && *send_interval < 10.0,
                    "{send_interval}"
                );
            }
            Event::ItemDefinitions { count } => println!("item definitions: {count}"),
            Event::NodeDefinitions { count } => println!("node definitions: {count}"),
            Event::MediaAnnounced { count, .. } => println!("media announced: {count} files"),
            Event::MediaReceived { .. } => {}
            Event::MediaRejected { name } => panic!("{name} failed its SHA-1 check"),
            other => println!("{other:?}"),
        }
    }
    assert!(
        seen.iter()
            .any(|e| matches!(e, Event::ItemDefinitions { .. }))
    );
    assert!(
        seen.iter()
            .any(|e| matches!(e, Event::NodeDefinitions { .. }))
    );

    // The parsed definitions are available from the session. This is a
    // stock Luanti game (see docker/luanti-test), so it defines real items.
    let items = client.session().item_defs().expect("no item definitions");
    let nodes = client.session().node_defs().expect("no node definitions");
    println!("{} items, {} nodes", items.len(), nodes.len());
    assert!(items.len() > 10 && nodes.len() > 10);
    // Entries are parsed one at a time, on request.
    for (id, name) in nodes.names().take(5) {
        let node = nodes
            .get(id)
            .expect("node does not parse")
            .expect("indexed node has no definition");
        assert_eq!(node.name, name);
        println!("node {name} drawn as {:?}", node.draw_type);
    }
    // every node is also an item, and both are looked up by name
    let (_, some_node) = nodes.names().next().expect("no nodes");
    assert!(
        items.contains(some_node),
        "node {some_node} has no item definition"
    );
    assert!(items.get(some_node).expect("item does not parse").is_some());
    assert_eq!(nodes.id_of("air"), Some(126));
    // and everything does parse, as Luanti's client insists on
    assert_eq!(
        items.parse_all().expect("an item does not parse").len(),
        items.len()
    );
    assert_eq!(
        nodes.parse_all().expect("a node does not parse").len(),
        nodes.len()
    );
    assert!(
        seen.iter()
            .any(|e| matches!(e, Event::MediaAnnounced { .. }))
    );

    // The movement physics, time of day and CSM flags the server sends
    // along with the content decode into typed messages.
    let typed =
        |f: fn(&ToClient) -> bool| seen.iter().any(|e| matches!(e, Event::Message(m) if f(m)));
    assert!(typed(|m| matches!(m, ToClient::Movement(_))), "{seen:#?}");
    assert!(typed(|m| matches!(m, ToClient::TimeOfDay { .. })));
    assert!(typed(|m| matches!(m, ToClient::CsmRestrictionFlags { .. })));

    // Past CLIENT_READY the server starts sending the world; the link should
    // stay up and deliver something.
    let after = timeout(Duration::from_secs(10), client.next_event()).await;
    assert!(
        matches!(after, Ok(Ok(Some(Event::Message(_))))),
        "{after:?}"
    );
    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn a_second_join_takes_its_media_from_the_cache() {
    use ferris_luanti_session::client::Client;
    use ferris_luanti_session::media_cache::{DirMediaCache, MediaCache};

    let dir = std::env::temp_dir().join(format!("ferris-luanti-it-cache-{}", std::process::id()));
    let cache: Arc<dyn MediaCache> = Arc::new(DirMediaCache::new(&dir).expect("cache dir"));
    let name = unique_name("m");

    // Joins and returns (announced, from_server, from_cache).
    async fn join(name: &str, cache: &Arc<dyn MediaCache>) -> (usize, usize, usize) {
        let mut config = Config::new(name);
        config.media_cache = Some(cache.clone());
        let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
            .await
            .expect("could not reach the test server; is docker/luanti-test running?");
        let (mut announced, mut downloaded, mut cached) = (0, 0, 0);
        let ready = timeout(Duration::from_secs(30), async {
            while let Some(event) = client.next_event().await.expect("client error") {
                match event {
                    Event::MediaAnnounced { count, .. } => announced = count,
                    Event::MediaReceived {
                        source: MediaSource::Cache,
                        ..
                    } => cached += 1,
                    Event::MediaReceived { .. } => downloaded += 1,
                    Event::Ready => return true,
                    _ => {}
                }
            }
            false
        })
        .await;
        assert_eq!(ready, Ok(true));
        client.disconnect().await.expect("disconnect failed");
        (announced, downloaded, cached)
    }

    let (announced, downloaded, cached) = join(&name, &cache).await;
    println!("first join: {announced} announced, {downloaded} downloaded, {cached} cached");
    assert!(announced > 0);
    assert_eq!(downloaded + cached, announced);

    let (announced2, downloaded2, cached2) = join(&name, &cache).await;
    println!("second join: {announced2} announced, {downloaded2} downloaded, {cached2} cached");
    assert_eq!(announced2, announced);
    assert_eq!(downloaded2, 0, "everything should come from the cache");
    assert_eq!(cached2, announced);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn a_join_that_skips_all_media_reaches_ready() {
    use ferris_luanti_session::client::Client;

    let mut config = Config::new(unique_name("n"));
    config.media = MediaPolicy::None;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");

    let (mut announced, mut wanted, mut files) = (0, usize::MAX, 0);
    let ready = timeout(Duration::from_secs(30), async {
        while let Some(event) = client.next_event().await.expect("client error") {
            match event {
                Event::MediaAnnounced {
                    count, wanted: w, ..
                } => {
                    announced = count;
                    wanted = w;
                }
                Event::MediaReceived { .. } => files += 1,
                Event::Ready => return true,
                _ => {}
            }
        }
        false
    })
    .await;
    // The server accepts CLIENT_READY without any media having been requested,
    // and sends the world as usual afterward.
    assert_eq!(ready, Ok(true));
    assert!(announced > 0 && wanted == 0 && files == 0);
    let after = timeout(Duration::from_secs(10), client.next_event()).await;
    // which message comes first differs between releases
    assert!(matches!(after, Ok(Ok(Some(_)))), "{after:?}");
    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn chat_and_commands_work_against_a_real_server() {
    use ferris_luanti_proto::message::ChatKind;
    use ferris_luanti_proto::text::unescape_enriched;
    use ferris_luanti_session::client::Client;

    let name = unique_name("t");
    let mut config = Config::new(&name);
    config.media = MediaPolicy::None;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");
    timeout(Duration::from_secs(30), async {
        while let Some(event) = client.next_event().await.expect("client error") {
            if matches!(event, Event::Ready) {
                return;
            }
        }
        panic!("never became ready");
    })
    .await
    .expect("timed out joining");

    /// Waits for a chat line containing `needle` and returns it.
    async fn hear(client: &mut Client<SrpLogin>, needle: &str) -> (ChatKind, String, String) {
        let found = timeout(Duration::from_secs(10), async {
            while let Some(event) = client.next_event().await.expect("client error") {
                if let Event::Chat {
                    kind,
                    sender,
                    message,
                    ..
                } = event
                {
                    println!("chat: {kind:?} sender={sender:?} message={message:?}");
                    if unescape_enriched(&message).contains(needle) {
                        return Some((kind, sender, unescape_enriched(&message)));
                    }
                }
            }
            None
        })
        .await;
        found
            .unwrap_or_else(|_| panic!("timed out waiting for {needle:?}"))
            .unwrap_or_else(|| panic!("connection ended waiting for {needle:?}"))
    }

    // An ordinary line: the server broadcasts it, so we hear ourselves.
    client.send_chat("hello from ferris").await.unwrap();
    let (kind, sender, line) = hear(&mut client, "hello from ferris").await;
    println!("own line: {kind:?} {sender:?} {line:?}");
    assert!(line.contains(&format!("<{name}>")), "{line}");

    // A command that exists, and one that does not.
    client.send_command("status", "").await.unwrap();
    let (kind, _, status) = hear(&mut client, "uptime").await;
    println!("/status: {kind:?} {status:?}");
    client.send_command("no_such_command", "").await.unwrap();
    let (_, _, refused) = hear(&mut client, "Invalid command").await;
    assert!(refused.contains("no_such_command"), "{refused}");

    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn map_blocks_arrive_are_acknowledged_and_can_be_queried() {
    use ferris_luanti_session::client::Client;
    use std::collections::BTreeMap;

    let mut config = Config::new(unique_name("w"));
    config.media = MediaPolicy::None;
    // The server sends only the blocks next to a player until the client
    // reports a larger range.
    config.view_range = 6;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");

    // Collect blocks until there are clearly more distinct ones than the
    // server's limit of unacknowledged ones (about 50), which shows our acknowledgements work.
    // How fast they come depends on how busy the server is, so wait for the
    // count rather than for a fixed time.
    let mut received = 0usize;
    let mut changes = 0usize;
    let collected = timeout(Duration::from_secs(30), async {
        while let Some(event) = client.next_event().await.expect("client error") {
            match event {
                Event::BlockReceived { .. } => received += 1,
                Event::NodeChanged { .. } => changes += 1,
                _ => {}
            }
            // distinct blocks: the server resends a block that changed, and
            // does so a lot while the terrain around it is still generating
            if client.session().world().block_count() >= 60 {
                return;
            }
        }
        panic!("the connection closed");
    })
    .await;
    println!("{received} blocks received, {changes} node changes");
    assert!(
        collected.is_ok(),
        "only {received} blocks in 30 s: acknowledgements are not working"
    );

    let world = client.session().world();
    assert!(world.block_count() > 50);

    // What is in the world? Count node types by name.
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for (_, block) in world.blocks() {
        for node in block.nodes() {
            let name = client
                .session()
                .node_name(node.content)
                .unwrap_or("<undefined>")
                .to_string();
            *counts.entry(name).or_default() += 1;
        }
    }
    println!("{} blocks, node types: {counts:?}", world.block_count());
    assert!(
        counts
            .keys()
            .any(|n| n != "air" && n != "ignore" && n != "<undefined>"),
        "no solid ground in {counts:?}"
    );

    // Find a spot with solid ground and check what is around it: the flat
    // map generator has air above the ground.
    let session = client.session();
    let mut found = None;
    'search: for (pos, block) in world.blocks() {
        for (i, node) in block.nodes().iter().enumerate() {
            let name = session.node_name(node.content).unwrap_or("");
            if name != "air" && name != "ignore" && !name.is_empty() {
                let origin = ferris_luanti_proto::map::block_origin(pos).expect("valid block");
                let p = ferris_luanti_proto::wire::V3s16 {
                    x: origin.x + (i % 16) as i16,
                    y: origin.y + ((i / 16) % 16) as i16,
                    z: origin.z + (i / 256) as i16,
                };
                let above = world.node(
                    ferris_luanti_session::world::offset(
                        p,
                        ferris_luanti_session::world::DIRECTIONS[2],
                    )
                    .unwrap(),
                );
                if above.is_some_and(|n| session.node_name(n.content) == Some("air")) {
                    found = Some((p, name.to_string()));
                    break 'search;
                }
            }
        }
    }
    let (ground, name) = found.expect("no ground with air above it");
    println!("ground: {name} at {ground:?}");
    let neighbors = world.neighbors(ground);
    assert!(world.node(ground).is_some());
    assert!(neighbors[2].is_some(), "the node above is known");

    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn two_players_see_each_other_as_objects_and_in_the_player_list() {
    use ferris_luanti_session::client::Client;

    let connect = |name: String| async move {
        let mut config = Config::new(name);
        config.media = MediaPolicy::None;
        Client::connect(server_addr(), config, SrpLogin::new("pw"))
            .await
            .expect("could not reach the test server; is docker/luanti-test running?")
    };
    let (alice_name, bob_name) = (unique_name("oa"), unique_name("ob"));
    let mut alice = connect(alice_name.clone()).await;
    let mut bob = connect(bob_name.clone()).await;

    // Wait until each client has both what it is looking for: the other
    // player's object (with a position) and the other's name in the list.
    async fn until_sees(client: &mut Client<SrpLogin>, other: &str) {
        timeout(Duration::from_secs(30), async {
            loop {
                let world = client.session().world();
                if world.player_object(other).is_some() && world.players().contains(other) {
                    return;
                }
                client
                    .next_event()
                    .await
                    .expect("client error")
                    .expect("the connection closed");
            }
        })
        .await
        .unwrap_or_else(|_| panic!("never saw {other}"));
    }
    // Both must keep reading, or the first to join may not hear of the second
    // until a later event; take turns.
    tokio::join!(
        until_sees(&mut alice, &bob_name),
        until_sees(&mut bob, &alice_name)
    );

    let seen = alice.session().world().player_object(&bob_name).unwrap();
    println!("alice sees {seen:?}");
    assert!(seen.hp > 0 && seen.hp <= 20, "hp {}", seen.hp);
    // a player standing about is attached to nothing (a wrong command number
    // once read a physics override as an attachment)
    assert!(seen.attachment.is_none(), "{:?}", seen.attachment);
    // the spawn is within a few hundred nodes of the origin on the flat map
    assert!(seen.position.x.abs() < 1000.0 && seen.position.z.abs() < 1000.0);
    // and its own object is there too
    assert!(alice.session().world().player_object(&alice_name).is_some());

    bob.disconnect().await.expect("disconnect failed");
    // alice hears bob leave: the object goes and the name leaves the list
    timeout(Duration::from_secs(30), async {
        while alice.session().world().players().contains(&bob_name)
            || alice.session().world().player_object(&bob_name).is_some()
        {
            alice
                .next_event()
                .await
                .expect("client error")
                .expect("the connection closed");
        }
    })
    .await
    .expect("alice never saw bob leave");
    alice.disconnect().await.expect("disconnect failed");
}

/// Teleports to ground nobody has dug or built on (somewhere different on
/// each run), waits for the map there to arrive, and lets the player fall to
/// the ground with the library's own physics. Returns where it stands, and
/// how many times the server moved the player back on the way (it should be
/// none: the teleport itself is one `Moved`, which is not counted).
async fn land_on_fresh_ground(
    client: &mut ferris_luanti_session::client::Client<SrpLogin>,
) -> (ferris_luanti_proto::wire::V3f, usize) {
    use ferris_luanti_session::physics::WalkInput;

    // joined and placed, with some map
    timeout(Duration::from_secs(30), async {
        loop {
            if client.session().player().position().is_some()
                && client.session().world().block_count() >= 8
            {
                return;
            }
            client
                .next_event()
                .await
                .expect("client error")
                .expect("closed");
        }
    })
    .await
    .expect("no map");

    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let (tx, tz) = (300 + (n % 400) as i32, 300 + ((n / 400) % 400) as i32);
    client
        .send_command("teleport", &format!("{tx},30,{tz}"))
        .await
        .unwrap();
    timeout(Duration::from_secs(30), async {
        loop {
            if let Some(Event::Moved { position, .. }) =
                client.next_event().await.expect("client error")
                && (position.x - tx as f32).abs() < 1.0
            {
                return;
            }
        }
    })
    .await
    .expect("the teleport never happened");
    // wait for the map under and around the new place
    timeout(Duration::from_secs(30), async {
        loop {
            let p = client.session().player().position().unwrap();
            let world = client.session().world();
            let around = |dy: i16| {
                world
                    .node(ferris_luanti_proto::wire::V3s16 {
                        x: p.x.round() as i16,
                        y: p.y.round() as i16 + dy,
                        z: p.z.round() as i16,
                    })
                    .is_some()
            };
            if around(0) && around(-12) {
                return;
            }
            client
                .next_event()
                .await
                .expect("client error")
                .expect("closed");
        }
    })
    .await
    .expect("no map at the new place");

    // fall
    let mut moved_back = 0;
    let mut tick = tokio::time::interval(Duration::from_millis(90));
    timeout(Duration::from_secs(30), async {
        loop {
            tokio::select! {
                _ = tick.tick() => {
                    client.walk(WalkInput::default(), 0.09).expect("walk");
                    // A map block that has not arrived is solid to the
                    // player, and one far below is sent only once the player
                    // is near it: keep going until the ground is known.
                    let session = client.session();
                    let p = session.player().position().unwrap();
                    let under = ferris_luanti_proto::wire::V3s16 {
                        x: p.x.round() as i16,
                        y: (p.y - 0.1).round() as i16,
                        z: p.z.round() as i16,
                    };
                    if session.player().on_ground() && session.world().node(under).is_some() {
                        return;
                    }
                }
                event = client.next_event() => {
                    if let Some(Event::Moved { .. }) = event.expect("client error") {
                        moved_back += 1;
                    }
                }
            }
        }
    })
    .await
    .expect("never landed");
    (client.session().player().position().unwrap(), moved_back)
}

/// The test server's world is flat, bare stone with its surface node at
/// height 8 (`docker/luanti-test`), so that tests that build and walk find
/// the same ground wherever they go.
#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn the_test_world_is_flat_and_bare() {
    use ferris_luanti_proto::wire::V3s16;
    use ferris_luanti_session::client::Client;

    let mut config = Config::new(unique_name("w"));
    config.media = MediaPolicy::None;
    config.view_range = 2;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");
    let (stands, moved_back) = land_on_fresh_ground(&mut client).await;
    assert_eq!(moved_back, 0);
    assert!((stands.y - 8.5).abs() < 0.01, "standing at {stands:?}");

    let (cx, cz) = (stands.x.round() as i16, stands.z.round() as i16);
    // the patch to look at may reach into blocks that are still on the way
    timeout(Duration::from_secs(30), async {
        let corners = [
            (cx - 4, cz - 4),
            (cx - 4, cz + 4),
            (cx + 4, cz - 4),
            (cx + 4, cz + 4),
        ];
        loop {
            let world = client.session().world();
            if corners.iter().all(|&(x, z)| {
                [8, 14]
                    .iter()
                    .all(|&y| world.node(V3s16 { x, y, z }).is_some())
            }) {
                return;
            }
            client
                .next_event()
                .await
                .expect("client error")
                .expect("closed");
        }
    })
    .await
    .expect("no map around");
    let name = |x: i16, y: i16, z: i16| {
        client
            .session()
            .world()
            .node(V3s16 { x, y, z })
            .and_then(|n| client.session().node_name(n.content))
            .unwrap_or("?")
            .to_string()
    };
    for x in cx - 4..=cx + 4 {
        for z in cz - 4..=cz + 4 {
            assert_eq!(name(x, 8, z), "default:stone", "floor at {x} 8 {z}");
            for y in 9..=14 {
                assert_eq!(name(x, y, z), "air", "above the floor at {x} {y} {z}");
            }
        }
    }
    client.disconnect().await.expect("disconnect failed");
}

/// Tests that dig or build change the one world every test shares, so they
/// take turns: two of them working in the same column at the same moment
/// would undo each other.
static WORLD_CHANGES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A column near the player to work in, different on each run, so tests that
/// dig or build do not keep eating the same spot of the shared world (which
/// would also lower where later players spawn). Within a few nodes, so it is
/// in reach of any hand.
fn run_column() -> (i16, i16) {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    (1 + (n % 5) as i16, -3 + ((n / 7) % 7) as i16)
}

/// Solid ground (with no metadata, so not a chest or sign) with air above it,
/// at or below the player's feet, in the
/// column `dx`, `dz` nodes from the player or one of the next three to the
/// east (a tree trunk can block one). `None` while the blocks have not
/// arrived.
fn surface_at(
    client: &ferris_luanti_session::client::Client<SrpLogin>,
    dx: i16,
    dz: i16,
) -> Option<ferris_luanti_proto::wire::V3s16> {
    use ferris_luanti_proto::wire::V3s16;
    let p = client.session().player().position()?;
    let world = client.session().world();
    let name = |pos| {
        world
            .node(pos)
            .and_then(|n| client.session().node_name(n.content))
    };
    for extra in 0..14 {
        // within easy reach of the hand
        if f32::from(dx + extra).hypot(f32::from(dz)) > 8.0 {
            continue;
        }
        let (x, z) = (p.x.round() as i16 + dx + extra, p.z.round() as i16 + dz);
        let top = p.y.round() as i16;
        for y in (top - 30..=top).rev() {
            let pos = V3s16 { x, y, z };
            match name(pos) {
                // not here yet, or air: keep looking down
                None | Some("air" | "ignore" | "") => continue,
                Some(_) => {
                    let above = V3s16 { y: y + 1, ..pos };
                    // Real ground: something one can stand on (not water,
                    // flowers or grass tufts, which are passed through),
                    // and not a chest an earlier run left: it cannot be dug
                    // while it holds something, and a click on it opens it
                    // instead of placing against it.
                    let walkable = world
                        .node(pos)
                        .and_then(|n| client.session().node_defs()?.get(n.content).ok()?)
                        .is_some_and(|f| f.walkable);
                    if walkable && name(above) == Some("air") && world.metadata(pos).is_none() {
                        return Some(pos);
                    }
                    break;
                }
            }
        }
    }
    None
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn a_player_can_dig_a_node_near_it() {
    let _turn = WORLD_CHANGES.lock().await;
    use ferris_luanti_proto::wire::V3s16;
    use ferris_luanti_session::client::Client;

    let mut config = Config::new(unique_name("d"));
    config.media = MediaPolicy::None;
    config.view_range = 2;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");

    land_on_fresh_ground(&mut client).await;

    // Wait until the server has placed the player and sent the map near it.
    let (dx, dz) = run_column();
    let pos = timeout(Duration::from_secs(30), async {
        loop {
            if let Some(pos) = surface_at(&client, dx, dz) {
                return pos;
            }
            client
                .next_event()
                .await
                .expect("client error")
                .expect("the connection closed");
        }
    })
    .await
    .expect("no solid node near the player");
    let name = client
        .session()
        .world()
        .node(pos)
        .and_then(|n| client.session().node_name(n.content))
        .unwrap_or("?")
        .to_string();
    println!("digging {name} at {pos:?}");
    assert!(client.session().player().has_privilege("interact"));

    // What the session works out from the server's own definitions: the
    // hand's reach and the time to dig this node with it.
    let params = client.session().dig_params(pos).expect("dig params");
    let reach = client.session().reach().expect("reach");
    println!("reach {reach}, dig params {params:?}");
    assert!(params.diggable, "the hand should dig {name}");
    assert!(reach >= 4.0);
    assert_eq!(client.session().in_reach(pos), Ok(Some(true)));
    // a node far beyond any reach is refused without asking the server
    let far = V3s16 {
        x: pos.x + 100,
        ..pos
    };
    assert!(client.session().in_reach(far).unwrap() != Some(true));

    // dig() starts now and sends the finish when the time is up, while
    // next_event keeps running
    client.dig(pos).await.expect("dig");
    let mut finish_sent = false;
    let dug = timeout(Duration::from_secs(20), async {
        loop {
            match client
                .next_event()
                .await
                .expect("client error")
                .expect("the connection closed")
            {
                Event::DigFinishSent { pos: p } if p == pos => finish_sent = true,
                Event::NodeChanged { pos: p, node } if p == pos => return node,
                _ => {}
            }
        }
    })
    .await
    .expect("the server never reported the node gone");
    assert!(finish_sent, "the finish goes out before the node breaks");
    assert_eq!(client.session().node_name(dug.content), Some("air"));
    assert_eq!(
        client
            .session()
            .world()
            .node(pos)
            .and_then(|n| client.session().node_name(n.content)),
        Some("air")
    );
    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn inventory_is_read_changed_and_used_to_place_a_node() {
    let _turn = WORLD_CHANGES.lock().await;
    use ferris_luanti_proto::wire::V3s16;
    use ferris_luanti_session::client::Client;

    let mut config = Config::new(unique_name("i"));
    config.media = MediaPolicy::None;
    config.view_range = 2;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");

    // reads events until `done` says the client has what the test waits for
    async fn wait_for(
        client: &mut Client<SrpLogin>,
        what: &str,
        mut done: impl FnMut(&Client<SrpLogin>) -> bool,
    ) {
        timeout(Duration::from_secs(30), async {
            while !done(client) {
                client
                    .next_event()
                    .await
                    .expect("client error")
                    .expect("the connection closed");
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
    }

    wait_for(&mut client, "the first inventory", |c| {
        c.session().inventory().list("main").is_some()
    })
    .await;
    let main = client.session().inventory().list("main").unwrap();
    println!("main has {} slots, width {}", main.items.len(), main.width);
    assert!(
        main.items.iter().all(|i| i.is_empty()),
        "a new player starts empty"
    );
    assert!(client.session().inventory().list("craft").is_some());

    // the hotbar has 8 slots (the game's, from the server), and a ninth is no slot
    assert_eq!(client.session().hotbar_size(), 8);
    let refused = client.set_wield_index(8).await.unwrap_err().to_string();
    assert!(refused.contains("hotbar slot does not exist"), "{refused}");
    // creative mode's trash can is a detached inventory, sent when joining
    wait_for(&mut client, "the trash can", |c| {
        c.session().detached_inventory("trash").is_some()
    })
    .await;
    let trash = client.session().detached_inventory("trash").unwrap();
    println!("trash: {:?}", trash.lists());
    assert_eq!(trash.list("main").map(|l| l.items.len()), Some(1));
    assert!(
        client
            .session()
            .inventory_at(
                &ferris_luanti_proto::inventory::InventoryLocation::Detached("trash".into())
            )
            .is_some()
    );

    // The server needs a moment to accept chat commands after joining, and
    // gives to the first free slot.
    client
        .send_command("giveme", "default:dirt 5")
        .await
        .unwrap();
    wait_for(&mut client, "the given dirt", |c| {
        c.session()
            .wielded_item()
            .is_some_and(|i| i.name == "default:dirt")
    })
    .await;
    assert_eq!(client.session().wielded_item().unwrap().count, 5);

    // Move it to slot 3 and back: the server answers with the new inventory.
    client.move_items(0, "main", 0, "main", 3).await.unwrap();
    wait_for(&mut client, "the move", |c| {
        c.session()
            .inventory()
            .item("main", 3)
            .is_some_and(|i| i.name == "default:dirt")
    })
    .await;
    assert!(
        client
            .session()
            .inventory()
            .item("main", 0)
            .unwrap()
            .is_empty()
    );
    client.set_wield_index(3).await.unwrap();
    assert_eq!(client.session().wielded_item().unwrap().count, 5);

    land_on_fresh_ground(&mut client).await;

    // Place it on the ground near the player.
    let (dx, dz) = run_column();
    let ground = timeout(Duration::from_secs(30), async {
        loop {
            if let Some(pos) = surface_at(&client, dx, dz) {
                return pos;
            }
            client
                .next_event()
                .await
                .expect("client error")
                .expect("closed");
        }
    })
    .await
    .expect("no ground to build on");
    let above = V3s16 {
        y: ground.y + 1,
        ..ground
    };
    println!(
        "placing on {ground:?} ({:?}), above is {:?}, player {:?}, wielded {:?}",
        client
            .session()
            .world()
            .node(ground)
            .and_then(|n| client.session().node_name(n.content)),
        client
            .session()
            .world()
            .node(above)
            .and_then(|n| client.session().node_name(n.content)),
        client.session().player().position(),
        client.session().wielded_item()
    );
    client.place(ground, above).await.unwrap();
    wait_for(&mut client, "the placed node", |c| {
        c.session()
            .world()
            .node(above)
            .and_then(|n| c.session().node_name(n.content))
            == Some("default:dirt")
    })
    .await;

    // Drop one: creative mode keeps the stack, but the action must be accepted
    // (the server answers any accepted action with the inventory).
    client.drop_items(1, "main", 3).await.unwrap();
    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn the_server_accepts_digs_inside_the_computed_reach_and_ignores_those_outside() {
    let _turn = WORLD_CHANGES.lock().await;
    use ferris_luanti_proto::wire::V3s16;
    use ferris_luanti_session::client::Client;

    let mut config = Config::new(unique_name("r"));
    config.media = MediaPolicy::None;
    config.view_range = 3;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");

    land_on_fresh_ground(&mut client).await;

    // Find a node just inside the limit and one beyond it, wherever the
    // player spawned and whatever earlier runs dug: any diggable solid node
    // in a region east of the player will do. The hand's reach is 10 in
    // creative mode, and the server allows 2.6 more, measured from the eyes.
    let (near, far) = timeout(Duration::from_secs(30), async {
        loop {
            if let Some(p) = client.session().player().position() {
                let session = client.session();
                let (mut near, mut far) = (None::<(f32, V3s16)>, None);
                for dx in 6..=20 {
                    for dz in -6..=6 {
                        for dy in -12..=0 {
                            let pos = V3s16 {
                                x: p.x.round() as i16 + dx,
                                y: p.y.round() as i16 + dy,
                                z: p.z.round() as i16 + dz,
                            };
                            let solid = session.world().node(pos).is_some_and(|n| {
                                !matches!(
                                    session.node_name(n.content),
                                    Some("air" | "ignore" | "") | None
                                )
                            });
                            // a chest or sign left by another test is not plain ground
                            if !solid
                                || session.world().metadata(pos).is_some()
                                || !session.dig_params(pos).is_ok_and(|d| d.diggable)
                            {
                                continue;
                            }
                            let d = session.distance_to_node(pos).unwrap();
                            if (11.5..=12.5).contains(&d) && near.is_none_or(|(best, _)| d > best) {
                                near = Some((d, pos));
                            } else if d >= 13.2 && far.is_none() {
                                far = Some(pos);
                            }
                        }
                    }
                }
                if let (Some((_, near)), Some(far)) = (near, far) {
                    return (near, far);
                }
            }
            client
                .next_event()
                .await
                .expect("client error")
                .expect("the connection closed");
        }
    })
    .await
    .expect("no node just inside and beyond the reach limit");
    let reach = client.session().reach().unwrap();
    let d = |p| client.session().distance_to_node(p).unwrap();
    println!(
        "reach {reach}: near at {:.2}, far at {:.2}",
        d(near),
        d(far)
    );
    assert_eq!(client.session().in_reach(near), Ok(Some(true)));
    assert_eq!(client.session().in_reach(far), Ok(Some(false)));

    // Send both digs by hand, past the session's own check, and see what the
    // server does with them.
    for pos in [far, near] {
        let above = V3s16 {
            y: pos.y + 1,
            ..pos
        };
        client.start_digging(pos, above).await.unwrap();
        let _ = timeout(Duration::from_millis(400), async {
            while client.next_event().await.is_ok_and(|e| e.is_some()) {}
        })
        .await;
        client.finish_digging(pos, above).await.unwrap();
    }
    let mut changed = Vec::new();
    let _ = timeout(Duration::from_secs(3), async {
        while let Ok(Some(event)) = client.next_event().await {
            if let Event::NodeChanged { pos, .. } = event {
                changed.push(pos);
            }
        }
    })
    .await;
    println!("changed: {changed:?}");
    assert!(
        changed.contains(&near),
        "the dig inside reach worked: near {near:?} far {far:?}, changed {changed:?}, node {:?}",
        client
            .session()
            .world()
            .node(near)
            .and_then(|n| client.session().node_name(n.content))
    );
    assert!(!changed.contains(&far), "the dig outside reach was ignored");
    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn a_chest_has_metadata_and_items_can_be_moved_into_it() {
    use ferris_luanti_proto::inventory::{InventoryAction, InventoryLocation};
    use ferris_luanti_proto::wire::V3s16;
    use ferris_luanti_session::client::Client;

    let _turn = WORLD_CHANGES.lock().await;
    let mut config = Config::new(unique_name("c"));
    config.media = MediaPolicy::None;
    config.view_range = 2;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");

    async fn wait_for(
        client: &mut Client<SrpLogin>,
        what: &str,
        mut done: impl FnMut(&Client<SrpLogin>) -> bool,
    ) {
        timeout(Duration::from_secs(30), async {
            while !done(client) {
                client
                    .next_event()
                    .await
                    .expect("client error")
                    .expect("the connection closed");
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
    }

    wait_for(&mut client, "the inventory", |c| {
        c.session().inventory().list("main").is_some()
    })
    .await;
    client
        .send_command("giveme", "default:chest")
        .await
        .unwrap();
    client
        .send_command("giveme", "default:dirt 7")
        .await
        .unwrap();
    wait_for(&mut client, "the items", |c| {
        let main = c.session().inventory().list("main").unwrap();
        main.items.iter().any(|i| i.name == "default:chest")
            && main.items.iter().any(|i| i.name == "default:dirt")
    })
    .await;
    let slot = |client: &Client<SrpLogin>, name: &str| {
        client
            .session()
            .inventory()
            .list("main")
            .unwrap()
            .items
            .iter()
            .position(|i| i.name == name)
            .unwrap()
    };
    let chest_slot = slot(&client, "default:chest");
    let dirt_slot = slot(&client, "default:dirt");

    land_on_fresh_ground(&mut client).await;

    // build the chest on the ground near the player
    let (dx, dz) = run_column();
    let ground = timeout(Duration::from_secs(30), async {
        loop {
            if let Some(pos) = surface_at(&client, dx, dz) {
                return pos;
            }
            client
                .next_event()
                .await
                .expect("client error")
                .expect("closed");
        }
    })
    .await
    .expect("no ground to build on");
    let above = V3s16 {
        y: ground.y + 1,
        ..ground
    };
    client.set_wield_index(chest_slot as u16).await.unwrap();
    client.place(ground, above).await.unwrap();

    // the chest's metadata comes with an inventory of 32 empty slots
    wait_for(&mut client, "the chest's metadata", |c| {
        c.session()
            .world()
            .metadata(above)
            .is_some_and(|m| m.inventory.list("main").is_some())
    })
    .await;
    let meta = client.session().world().metadata(above).unwrap();
    println!(
        "chest fields {:?}, lists {:?}",
        meta.fields.keys().collect::<Vec<_>>(),
        meta.inventory
            .lists()
            .iter()
            .map(|l| (&l.name, l.items.len()))
            .collect::<Vec<_>>()
    );
    assert!(
        meta.inventory
            .list("main")
            .unwrap()
            .items
            .iter()
            .all(|i| i.is_empty())
    );

    // move the dirt into the chest, and the server answers with new metadata
    client
        .inventory_action(InventoryAction::Move {
            count: 5,
            from: InventoryLocation::CurrentPlayer,
            from_list: "main".into(),
            from_index: dirt_slot as u32,
            to: InventoryLocation::NodeMeta(above),
            to_list: "main".into(),
            to_index: 0,
        })
        .await
        .unwrap();
    wait_for(&mut client, "the dirt in the chest", |c| {
        c.session()
            .world()
            .metadata(above)
            .and_then(|m| m.inventory.item("main", 0))
            .is_some_and(|i| i.name == "default:dirt" && i.count == 5)
    })
    .await;
    // and 2 are left in the player's own inventory
    wait_for(&mut client, "the player's inventory", |c| {
        c.session()
            .inventory()
            .item("main", dirt_slot)
            .is_some_and(|i| i.count == 2)
    })
    .await;
    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn blocks_left_behind_are_forgotten_and_the_server_resends_them_on_return() {
    use ferris_luanti_proto::wire::V3f;
    use ferris_luanti_session::client::Client;

    let mut config = Config::new(unique_name("f"));
    config.media = MediaPolicy::None;
    config.view_range = 1;
    config.block_margin = Some(0);
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");

    // wait for the start: placed, and the blocks around it
    let start = timeout(Duration::from_secs(30), async {
        loop {
            if let Some(p) = client.session().player().position()
                && client.session().world().block_count() >= 8
            {
                return p;
            }
            client
                .next_event()
                .await
                .expect("client error")
                .expect("closed");
        }
    })
    .await
    .expect("no map");
    let first_blocks: Vec<_> = client.session().world().blocks().map(|(p, _)| p).collect();

    // Walk east at a pace the server's movement check allows (it reports
    // about every 0.09 s; 0.3 nodes per step is 3.3 nodes a second), far
    // enough to leave the first blocks more than 2 blocks behind.
    let mut forgotten = 0;
    let mut x = start.x;
    let goal = start.x + 56.0;
    let walk = timeout(Duration::from_secs(60), async {
        let mut tick = tokio::time::interval(Duration::from_millis(90));
        while x < goal {
            tokio::select! {
                _ = tick.tick() => {
                    x += 0.3;
                    client.set_position(V3f { x, ..start });
                }
                event = client.next_event() => {
                    if let Some(Event::BlocksForgotten { blocks }) = event.expect("client error") {
                        forgotten += blocks.len();
                    }
                }
            }
        }
    })
    .await;
    assert!(walk.is_ok(), "never got there");
    println!(
        "forgotten {forgotten}, blocks now {}",
        client.session().world().block_count()
    );
    assert!(forgotten > 0, "nothing was forgotten");
    let world = client.session().world();
    assert!(
        first_blocks.iter().any(|p| world.block(*p).is_none()),
        "the first blocks are gone"
    );
    // memory stays bounded: a few blocks in each direction, not the whole walk
    assert!(world.block_count() < 120, "{} blocks", world.block_count());
    // the server did not move us back: the position held
    let here = client.session().player().position().unwrap();
    assert!(
        here.x > goal - 1.0,
        "the server moved the player back to {here:?}"
    );

    // Walk home. The server only sends a block again because the client told
    // it the block was dropped, so the first blocks coming back shows the
    // notifications worked.
    let back = timeout(Duration::from_secs(90), async {
        let mut tick = tokio::time::interval(Duration::from_millis(90));
        loop {
            if x <= start.x
                && first_blocks
                    .iter()
                    .all(|p| client.session().world().block(*p).is_some())
            {
                return;
            }
            tokio::select! {
                _ = tick.tick() => {
                    x = (x - 0.3).max(start.x);
                    client.set_position(V3f { x, ..start });
                }
                event = client.next_event() => {
                    event.expect("client error").expect("the connection closed");
                }
            }
        }
    })
    .await;
    assert!(
        back.is_ok(),
        "the server did not send the first blocks again"
    );
    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn a_player_can_fall_to_the_ground_and_walk_without_the_server_objecting() {
    use ferris_luanti_session::client::Client;
    use ferris_luanti_session::physics::WalkInput;

    let mut config = Config::new(unique_name("m"));
    config.media = MediaPolicy::None;
    config.view_range = 2;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");

    let (ground, mut moved_back) = land_on_fresh_ground(&mut client).await;
    let mut tick = tokio::time::interval(Duration::from_millis(90));
    println!("landed at {ground:?}");
    // Choose the direction with the most free space ahead (trees stand about),
    // by looking at the map at the height of the feet and head.
    let free = |client: &Client<SrpLogin>, heading: f32| {
        let (dx, dz) = (-heading.to_radians().sin(), heading.to_radians().cos());
        let feet = ground.y.round() as i16;
        let world = client.session().world();
        let air = |x: f32, y: i16, z: f32| {
            let pos = ferris_luanti_proto::wire::V3s16 {
                x: x.round() as i16,
                y,
                z: z.round() as i16,
            };
            world
                .node(pos)
                .and_then(|n| client.session().node_name(n.content))
                == Some("air")
        };
        (1..=10)
            .take_while(|&n| {
                let (x, z) = (ground.x + dx * n as f32, ground.z + dz * n as f32);
                air(x, feet, z) && air(x, feet + 1, z)
            })
            .count()
    };
    let (heading, clear) = [0.0f32, 90.0, 180.0, 270.0]
        .into_iter()
        .map(|h| (h, free(&client, h)))
        .max_by_key(|&(_, c)| c)
        .unwrap();
    println!("walking at heading {heading} with {clear} free nodes");

    let mut steps = 0;
    let walked = timeout(Duration::from_secs(40), async {
        loop {
            tokio::select! {
                _ = tick.tick() => {
                    client
                        .walk(WalkInput::new(heading, 1.0), 0.09)
                        .expect("walk");
                    steps += 1;
                    if steps >= 25 {
                        return;
                    }
                }
                event = client.next_event() => {
                    if let Some(Event::Moved { .. }) = event.expect("client error") {
                        moved_back += 1;
                    }
                }
            }
        }
    })
    .await;
    assert!(walked.is_ok());
    let p = client.session().player().position().unwrap();
    let went = (p.x - ground.x).hypot(p.z - ground.z);
    println!("ended at {p:?}, walked {went:.1}, moved back {moved_back} times");
    assert_eq!(moved_back, 0, "the server moved the player back");
    // 25 steps of 0.09 s at 4 nodes a second is 9 nodes, or as far as it was clear
    assert!(
        went >= (clear.min(9) as f32 - 1.0).max(0.0),
        "walked {went}"
    );
    assert!(went <= 9.5);

    // Let it settle (it may have just walked off a ledge), then it is on
    // the ground: something solid just below the feet.
    for _ in 0..40 {
        if client.session().player().on_ground() {
            break;
        }
        client.walk(WalkInput::default(), 0.09).expect("walk");
    }
    let p = client.session().player().position().unwrap();
    let below = {
        let pos = ferris_luanti_proto::wire::V3s16 {
            x: p.x.round() as i16,
            y: (p.y - 0.6).round() as i16,
            z: p.z.round() as i16,
        };
        client
            .session()
            .world()
            .node(pos)
            .and_then(|n| client.session().node_name(n.content))
            .unwrap_or("?")
            .to_string()
    };
    println!("ended at {p:?}, standing on {below}");
    assert!(client.session().player().on_ground());
    assert!(!matches!(below.as_str(), "air" | "ignore" | "?"));
    client.disconnect().await.expect("disconnect failed");
}

/// Reads events until `done` is true of the client, or the time is up.
async fn wait_until(
    client: &mut ferris_luanti_session::client::Client<SrpLogin>,
    what: &str,
    mut done: impl FnMut(&ferris_luanti_session::client::Client<SrpLogin>) -> bool,
) {
    timeout(Duration::from_secs(30), async {
        while !done(client) {
            client
                .next_event()
                .await
                .expect("client error")
                .expect("the connection closed");
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

/// Walks the player with the library's physics, every 0.09 s as the server
/// wants positions, choosing the input from where it is, until `done` says
/// where it is is enough or `max` has passed. Returns whether it got there
/// and how many times the server moved the player back on the way.
async fn walk_until(
    client: &mut ferris_luanti_session::client::Client<SrpLogin>,
    mut input: impl FnMut(ferris_luanti_proto::wire::V3f) -> ferris_luanti_session::physics::WalkInput,
    mut done: impl FnMut(ferris_luanti_proto::wire::V3f) -> bool,
    max: Duration,
) -> (bool, usize) {
    let mut moved_back = 0;
    let mut tick = tokio::time::interval(Duration::from_millis(90));
    let end = Instant::now() + max;
    loop {
        if Instant::now() > end {
            return (false, moved_back);
        }
        tokio::select! {
            _ = tick.tick() => {
                let p = client.session().player().position().expect("a position");
                if done(p) {
                    return (true, moved_back);
                }
                client.walk(input(p), 0.09).expect("walk");
            }
            event = client.next_event() => {
                if let Some(Event::Moved { .. }) = event.expect("client error") {
                    moved_back += 1;
                }
            }
        }
    }
}

/// Where to look for ground to build on, nearest first, `first` before the
/// rest: a place that is no good (a tree, water, a slope) is not the end.
fn candidate_columns(first_dx: i16, first_dz: i16) -> Vec<(i16, i16)> {
    let mut all: Vec<(i16, i16)> = (-4..=4)
        .flat_map(|dz| (-4..=4).map(move |dx| (dx, dz)))
        .filter(|&(dx, dz)| (dx, dz) != (first_dx, first_dz))
        .collect();
    all.sort_by_key(|&(dx, dz)| dx.abs() + dz.abs());
    all.insert(0, (first_dx, first_dz));
    all
}

/// Four directions as (x, z) steps with the heading that walks along them.
const DIRECTIONS: [(i16, i16, f32); 4] =
    [(1, 0, 270.0), (-1, 0, 90.0), (0, 1, 0.0), (0, -1, 180.0)];

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn the_players_own_properties_set_its_eye_height_and_box() {
    use ferris_luanti_session::client::Client;

    let name = unique_name("e");
    let mut config = Config::new(name.clone());
    config.media = MediaPolicy::None;
    config.view_range = 2;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");
    wait_until(&mut client, "the player's own properties", |c| {
        c.session()
            .world()
            .player_object(&name)
            .is_some_and(|o| o.properties.is_some())
    })
    .await;
    let session = client.session();
    let own = session.world().player_object(&name).unwrap();
    let props = own.properties.as_ref().unwrap();
    println!(
        "own properties: eye {} box {:?} physical {} attachment {:?} override {:?}",
        props.eye_height, props.collision_box, props.physical, own.attachment, own.physics_override
    );
    // minetest_game's player: eyes at 1.47, a box 1.7 high. These are the
    // numbers the walking and the reach now use instead of the defaults.
    assert!((session.eye_height() - props.eye_height).abs() < 1e-6);
    assert!(props.eye_height > 1.0 && props.eye_height < 2.0);
    assert!(props.collision_box.max.y > 1.0 && props.collision_box.max.y < 2.5);
    assert!(own.attachment.is_none());
    assert!(!session.is_attached());
    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn a_sneaking_player_stays_on_a_block_and_a_walking_one_falls_off() {
    let _turn = WORLD_CHANGES.lock().await;
    use ferris_luanti_proto::wire::V3s16;
    use ferris_luanti_session::client::Client;
    use ferris_luanti_session::physics::WalkInput;

    let mut config = Config::new(unique_name("n"));
    config.media = MediaPolicy::None;
    config.view_range = 2;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");
    wait_until(&mut client, "the first inventory", |c| {
        c.session().inventory().list("main").is_some()
    })
    .await;
    client
        .send_command("giveme", "default:stone 4")
        .await
        .unwrap();
    wait_until(&mut client, "the stone", |c| {
        c.session()
            .wielded_item()
            .is_some_and(|i| i.name == "default:stone")
    })
    .await;
    land_on_fresh_ground(&mut client).await;

    // a block of stone on the ground nearby, with a free side to sneak toward
    let (dx, dz) = run_column();
    let (ground, side) = timeout(Duration::from_secs(30), async {
        loop {
            for (dx, dz) in candidate_columns(dx, dz) {
                if let Some(g) = surface_at(&client, dx, dz) {
                    let world = client.session().world();
                    let name = |p: V3s16| {
                        world
                            .node(p)
                            .and_then(|n| client.session().node_name(n.content))
                    };
                    // a side where the ground goes on one node lower than the block's top
                    let found = DIRECTIONS.into_iter().find(|&(sx, sz, _)| {
                        let beside = V3s16 {
                            x: g.x + sx,
                            z: g.z + sz,
                            ..g
                        };
                        name(V3s16 {
                            y: g.y + 1,
                            ..beside
                        }) == Some("air")
                            && name(V3s16 {
                                y: g.y + 2,
                                ..beside
                            }) == Some("air")
                            && name(beside).is_some_and(|n| n != "air")
                    });
                    if let Some(side) = found {
                        return (g, side);
                    }
                }
            }
            client
                .next_event()
                .await
                .expect("client error")
                .expect("closed");
        }
    })
    .await
    .expect("no ground to build on");
    let block = V3s16 {
        y: ground.y + 1,
        ..ground
    };
    client.place(ground, block).await.unwrap();
    wait_until(&mut client, "the block", |c| {
        c.session()
            .world()
            .node(block)
            .and_then(|n| c.session().node_name(n.content))
            == Some("default:stone")
    })
    .await;
    let top = f32::from(block.y) + 0.5;
    let center = ferris_luanti_proto::wire::V3f {
        x: f32::from(block.x),
        y: top,
        z: f32::from(block.z),
    };
    println!("block at {block:?}, top {top}, sneaking toward {side:?}");

    // up onto it: walk at it, jumping
    let (up, back1) = walk_until(
        &mut client,
        |p| {
            let mut input = WalkInput::toward(p, center);
            // hopping, to get over what else is in the way
            input.jump = p.y < top - 0.3;
            input
        },
        |p| p.y > top - 0.05 && (p.x - center.x).abs() < 0.3 && (p.z - center.z).abs() < 0.3,
        Duration::from_secs(15),
    )
    .await;
    assert!(
        up,
        "never got on the block: {:?}",
        client.session().player().position()
    );

    // sneaking toward the free side, it must stop at the edge
    let (_, _, heading) = side;
    let (sx, sz, _) = side;
    let (_, back2) = walk_until(
        &mut client,
        |_| WalkInput::new(heading, 1.0).with_sneak(true),
        |_| false,
        Duration::from_secs(3),
    )
    .await;
    let p = client.session().player().position().unwrap();
    println!("sneaked to {p:?}");
    assert!(p.y > top - 0.05, "fell off while sneaking: {p:?}");
    // along the free side, no further than the edge and the 0.49 of the body's width
    let along = (p.x - center.x) * f32::from(sx) + (p.z - center.z) * f32::from(sz);
    assert!(along > 0.3 && along < 0.5 + 0.3 + 0.05, "along {along}");

    // walking on, it goes off the block and down
    let (_, back3) = walk_until(
        &mut client,
        |_| WalkInput::new(heading, 1.0),
        |p| p.y < top - 0.7,
        Duration::from_secs(5),
    )
    .await;
    let p = client.session().player().position().unwrap();
    println!("walked off to {p:?}");
    assert!(p.y < top - 0.7, "did not go down: {p:?}");
    assert_eq!(back1 + back2 + back3, 0, "the server moved the player back");
    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn a_player_walks_up_onto_a_slab_without_jumping() {
    let _turn = WORLD_CHANGES.lock().await;
    use ferris_luanti_proto::wire::{V3f, V3s16};
    use ferris_luanti_session::client::Client;
    use ferris_luanti_session::physics::WalkInput;

    let mut config = Config::new(unique_name("h"));
    config.media = MediaPolicy::None;
    config.view_range = 2;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");
    wait_until(&mut client, "the first inventory", |c| {
        c.session().inventory().list("main").is_some()
    })
    .await;
    client
        .send_command("giveme", "stairs:slab_stone 2")
        .await
        .unwrap();
    wait_until(&mut client, "the slabs", |c| {
        c.session()
            .wielded_item()
            .is_some_and(|i| i.name == "stairs:slab_stone")
    })
    .await;
    land_on_fresh_ground(&mut client).await;

    let (dx, dz) = run_column();
    let ground = timeout(Duration::from_secs(30), async {
        loop {
            let found = candidate_columns(dx, dz)
                .into_iter()
                .find_map(|(dx, dz)| surface_at(&client, dx, dz));
            if let Some(ground) = found {
                return ground;
            }
            client
                .next_event()
                .await
                .expect("client error")
                .expect("closed");
        }
    })
    .await
    .expect("no ground to build on");
    let slab = V3s16 {
        y: ground.y + 1,
        ..ground
    };
    client.place(ground, slab).await.unwrap();
    wait_until(&mut client, "the slab", |c| {
        c.session()
            .world()
            .node(slab)
            .and_then(|n| c.session().node_name(n.content))
            == Some("stairs:slab_stone")
    })
    .await;
    // half a node above the ground's top
    let top = f32::from(ground.y) + 1.0;
    let center = V3f {
        x: f32::from(slab.x),
        y: top,
        z: f32::from(slab.z),
    };

    // walk at it, hopping over what else is in the way but not near it, so
    // only a step takes the player up
    let (up, back) = walk_until(
        &mut client,
        |p| {
            let mut input = WalkInput::toward(p, center);
            input.jump = (p.x - center.x).hypot(p.z - center.z) > 2.0 && p.y < top - 0.6;
            input
        },
        |p| (p.y - top).abs() < 0.05 && (p.x - center.x).hypot(p.z - center.z) < 0.4,
        Duration::from_secs(15),
    )
    .await;
    let p = client.session().player().position();
    assert!(up, "never got on the slab: {p:?}, its top is {top}");
    assert_eq!(back, 0, "the server moved the player back");
    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn a_player_climbs_a_ladder_up_and_down() {
    let _turn = WORLD_CHANGES.lock().await;
    use ferris_luanti_proto::wire::V3s16;
    use ferris_luanti_session::client::Client;
    use ferris_luanti_session::physics::WalkInput;

    let mut config = Config::new(unique_name("l"));
    config.media = MediaPolicy::None;
    config.view_range = 2;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");
    wait_until(&mut client, "the first inventory", |c| {
        c.session().inventory().list("main").is_some()
    })
    .await;
    client
        .send_command("giveme", "default:stone 6")
        .await
        .unwrap();
    wait_until(&mut client, "the stone", |c| {
        c.session()
            .wielded_item()
            .is_some_and(|i| i.name == "default:stone")
    })
    .await;
    client
        .send_command("giveme", "default:ladder_wood 6")
        .await
        .unwrap();
    wait_until(&mut client, "the ladders", |c| {
        c.session()
            .inventory()
            .item("main", 1)
            .is_some_and(|i| i.name == "default:ladder_wood")
    })
    .await;
    land_on_fresh_ground(&mut client).await;

    // a column of three stones with a free side to put the ladders on
    let (dx, dz) = run_column();
    let (ground, side) = timeout(Duration::from_secs(30), async {
        loop {
            for (dx, dz) in candidate_columns(dx, dz) {
                if let Some(g) = surface_at(&client, dx, dz) {
                    let world = client.session().world();
                    let name = |p: V3s16| {
                        world
                            .node(p)
                            .and_then(|n| client.session().node_name(n.content))
                    };
                    let found = DIRECTIONS.into_iter().find(|&(sx, sz, _)| {
                        (0..=3).all(|k| {
                            let beside = V3s16 {
                                x: g.x + sx,
                                y: g.y + k,
                                z: g.z + sz,
                            };
                            let column = V3s16 { y: g.y + k, ..g };
                            // the column's own nodes are air (above the ground), the
                            // side is air above the ground beside it, which is solid
                            (k == 0 && name(beside).is_some_and(|n| n != "air"))
                                || (k > 0
                                    && name(beside) == Some("air")
                                    && name(column) == Some("air"))
                        })
                    });
                    if let Some(side) = found {
                        return (g, side);
                    }
                }
            }
            client
                .next_event()
                .await
                .expect("client error")
                .expect("closed");
        }
    })
    .await
    .expect("no ground to build on");
    let (sx, sz, _) = side;
    client.set_wield_index(0).await.unwrap();
    for k in 1..=3i16 {
        let under = V3s16 {
            y: ground.y + k - 1,
            ..ground
        };
        let at = V3s16 {
            y: ground.y + k,
            ..ground
        };
        client.place(under, at).await.unwrap();
        wait_until(&mut client, "a stone", |c| {
            c.session()
                .world()
                .node(at)
                .and_then(|n| c.session().node_name(n.content))
                == Some("default:stone")
        })
        .await;
    }
    client.set_wield_index(1).await.unwrap();
    let ladder_x = ground.x + sx;
    let ladder_z = ground.z + sz;
    for k in 1..=3i16 {
        let under = V3s16 {
            y: ground.y + k,
            ..ground
        };
        let at = V3s16 {
            x: ladder_x,
            y: ground.y + k,
            z: ladder_z,
        };
        client.place(under, at).await.unwrap();
        wait_until(&mut client, "a ladder", |c| {
            c.session()
                .world()
                .node(at)
                .and_then(|n| c.session().node_name(n.content))
                == Some("default:ladder_wood")
        })
        .await;
    }
    println!(
        "ladders at x {ladder_x} z {ladder_z}, from y {}",
        ground.y + 1
    );
    let floor = f32::from(ground.y) + 0.5;
    let top = floor + 3.0;
    let spot = ferris_luanti_proto::wire::V3f {
        x: f32::from(ladder_x),
        y: floor,
        z: f32::from(ladder_z),
    };

    // to the ladder's node, round the column by a path (the column is between
    // the player and the ladder on some sides), then up with the jump key
    let ladder_cell = V3s16 {
        x: ladder_x,
        y: ground.y + 1,
        z: ladder_z,
    };
    let path = client
        .find_path(
            ladder_cell,
            &ferris_luanti_session::path::PathOptions::default(),
        )
        .expect("a way to the ladder");
    println!("path to the ladder: {} nodes", path.len());
    let mut follower = ferris_luanti_session::path::PathFollower::new(path);
    let mut arrived = false;
    let (_, back0) = walk_until(
        &mut client,
        |p| match follower.next_input(p, 0.09) {
            ferris_luanti_session::path::Follow::Walk(input) => input,
            _ => WalkInput::default(),
        },
        |p| {
            // the follower says when it is there: ask it without moving it on
            let there = (p.x - spot.x).hypot(p.z - spot.z) < 0.3;
            arrived |= there;
            there
        },
        Duration::from_secs(20),
    )
    .await;
    if !arrived {
        let p = client.session().player().position().unwrap();
        let world = client.session().world();
        let mut slice = String::new();
        // the layers around the player, top first, a row of five nodes per z
        for y in (ground.y - 1..=ground.y + 2).rev() {
            slice += &format!(
                "
  y {y}:"
            );
            for dz in -2..=2i16 {
                for dx in -2..=2i16 {
                    let name = world
                        .node(V3s16 {
                            x: p.x.round() as i16 + dx,
                            y,
                            z: p.z.round() as i16 + dz,
                        })
                        .and_then(|n| client.session().node_name(n.content))
                        .unwrap_or("?");
                    slice += &format!(" {:>8.8}", name.trim_start_matches("default:"));
                }
                slice += " |";
            }
        }
        panic!(
            "never reached the ladder: {p:?}, ladder cell {ladder_cell:?}, stones at {ground:?}, path left {:?}{slice}",
            follower.remaining()
        );
    }
    let (up, back1) = walk_until(
        &mut client,
        |p| {
            let mut input = WalkInput::toward(p, spot);
            input.speed = 0.0;
            input.jump = true;
            input
        },
        |p| p.y > top - 0.5,
        Duration::from_secs(15),
    )
    .await;
    let back1 = back1 + back0;
    let p = client.session().player().position().unwrap();
    println!("climbed to {p:?}");
    if !up {
        // what is where, to tell a bad site from a bug
        let world = client.session().world();
        let at = |x: i16, y: i16, z: i16| {
            world
                .node(V3s16 { x, y, z })
                .and_then(|n| client.session().node_name(n.content))
                .unwrap_or("?")
                .to_string()
        };
        let mut layers = String::new();
        for y in (ground.y - 1..=ground.y + 4).rev() {
            layers += &format!(
                "
  y {y}: ladder column {} | stone column {} | player cell {}",
                at(ladder_x, y, ladder_z),
                at(ground.x, y, ground.z),
                at(p.x.round() as i16, y, p.z.round() as i16)
            );
        }
        panic!(
            "never got up the ladder: {p:?}, ladders at {ladder_x} {ladder_z} (stones at {} {}){layers}",
            ground.x, ground.z
        );
    }

    // and down again by sneaking
    let (_, back2) = walk_until(
        &mut client,
        |_| WalkInput::default().with_sneak(true),
        |p| p.y < floor + 0.6,
        Duration::from_secs(10),
    )
    .await;
    let p = client.session().player().position().unwrap();
    println!("came down to {p:?}");
    assert!(p.y < floor + 1.0, "did not come down: {p:?}");
    assert_eq!(back1 + back2, 0, "the server moved the player back");
    client.disconnect().await.expect("disconnect failed");
}

/// The corner of the test mod's arena, in its floor's surface layer
/// (`docker/luanti-test/mods/ferris_test`).
const ARENA: (i16, i16, i16) = (-200, 8, -200);

/// Sends one of the test mod's chat commands and waits for its answer, a line
/// that contains `answer`.
async fn command(
    client: &mut ferris_luanti_session::client::Client<SrpLogin>,
    name: &str,
    args: &str,
    answer: &str,
) {
    client.send_command(name, args).await.unwrap();
    timeout(Duration::from_secs(30), async {
        loop {
            let event = client
                .next_event()
                .await
                .expect("client error")
                .expect("the connection closed");
            if let Event::Chat { message, .. } = event
                && message.contains(answer)
            {
                return;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("/{name} {args} never answered {answer:?}"));
}

/// Has the arena built afresh and teleports into it, waiting for its map.
async fn go_to_arena(client: &mut ferris_luanti_session::client::Client<SrpLogin>) {
    wait_until(client, "a position", |c| {
        c.session().player().position().is_some()
    })
    .await;
    command(client, "ft_arena", "", "arena ready").await;
    let (x, y, z) = ARENA;
    client
        .send_command("teleport", &format!("{},{},{}", x + 8, y + 1, z + 5))
        .await
        .unwrap();
    wait_until(client, "the arena's map", |c| {
        let node = |dx: i16, dz: i16| {
            c.session().world().node(ferris_luanti_proto::wire::V3s16 {
                x: x + dx,
                y,
                z: z + dz,
            })
        };
        c.session()
            .player()
            .position()
            .is_some_and(|p| (p.x - f32::from(x + 8)).abs() < 1.0)
            // its corners are in different map blocks
            && [(0, 0), (14, 0), (0, 9), (14, 9)]
                .iter()
                .all(|&(dx, dz)| node(dx, dz).is_some())
    })
    .await;
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn the_test_arena_has_its_fixtures() {
    let _turn = WORLD_CHANGES.lock().await;
    use ferris_luanti_proto::wire::V3s16;
    use ferris_luanti_session::client::Client;

    let mut config = Config::new(unique_name("f"));
    config.media = MediaPolicy::None;
    config.view_range = 2;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");
    go_to_arena(&mut client).await;

    let (x, y, z) = ARENA;
    for (dx, dy, dz, expected) in [
        // a pool three deep
        (2, 0, 2, "default:water_source"),
        (2, -2, 2, "default:water_source"),
        (2, -3, 2, "default:stone"),
        // five ladders up a column of stone
        (7, 1, 0, "default:ladder_wood"),
        (7, 5, 0, "default:ladder_wood"),
        (8, 1, 0, "default:stone"),
        (8, 5, 0, "default:stone"),
        // patches of floor with the groups walking cares about
        (12, 0, 2, "default:ice"),
        (2, 0, 8, "ferris_test:bouncy"),
        (7, 0, 8, "ferris_test:no_jump"),
        (11, 0, 8, "ferris_test:no_descend"),
        (2, 1, 8, "air"),
        // a ledge one node high
        (12, 1, 11, "default:stone"),
    ] {
        let at = V3s16 {
            x: x + dx,
            y: y + dy,
            z: z + dz,
        };
        let name = client
            .session()
            .world()
            .node(at)
            .and_then(|n| client.session().node_name(n.content));
        assert_eq!(name, Some(expected), "at {dx} {dy} {dz} of the arena");
    }
    client.disconnect().await.expect("disconnect failed");
}

/// Walks (which for an attached player only carries it) and reads events until
/// `done` is true of the client.
async fn walk_while_waiting(
    client: &mut ferris_luanti_session::client::Client<SrpLogin>,
    what: &str,
    mut done: impl FnMut(&ferris_luanti_session::client::Client<SrpLogin>) -> bool,
) {
    let mut tick = tokio::time::interval(Duration::from_millis(90));
    timeout(Duration::from_secs(20), async {
        while !done(client) {
            tokio::select! {
                _ = tick.tick() => {
                    client
                        .walk(ferris_luanti_session::physics::WalkInput::default(), 0.09)
                        .expect("walk");
                }
                event = client.next_event() => {
                    event.expect("client error").expect("the connection closed");
                }
            }
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "timed out waiting for {what}: at {:?}, attached {}",
            client.session().player().position(),
            client.session().is_attached()
        )
    });
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn an_attached_player_is_carried_and_then_let_go() {
    let _turn = WORLD_CHANGES.lock().await;
    use ferris_luanti_session::client::Client;

    let mut config = Config::new(unique_name("a"));
    config.media = MediaPolicy::None;
    config.view_range = 2;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");
    go_to_arena(&mut client).await;
    assert!(!client.session().is_attached());
    let start = client.session().player().position().unwrap();

    command(&mut client, "ft_attach", "", "attached").await;
    walk_while_waiting(&mut client, "the attachment", |c| c.session().is_attached()).await;

    // the seat moves three nodes east, and the player with it
    command(&mut client, "ft_move_seat", "", "seat moved").await;
    walk_while_waiting(&mut client, "to be carried", |c| {
        c.session()
            .player()
            .position()
            .is_some_and(|p| (p.x - start.x - 3.0).abs() < 0.2)
    })
    .await;
    assert!(client.session().is_attached());

    command(&mut client, "ft_detach", "", "detached").await;
    walk_while_waiting(&mut client, "to be let go", |c| !c.session().is_attached()).await;
    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn the_server_resizes_the_hotbar_after_joining() {
    use ferris_luanti_session::client::Client;

    let mut config = Config::new(unique_name("h"));
    config.media = MediaPolicy::None;
    config.view_range = 2;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");
    wait_until(&mut client, "the first inventory", |c| {
        c.session().hotbar_size() == 8
    })
    .await;

    command(&mut client, "ft_hotbar", "3", "hotbar set").await;
    wait_until(&mut client, "the smaller hotbar", |c| {
        c.session().hotbar_size() == 3
    })
    .await;
    client
        .set_wield_index(2)
        .await
        .expect("the last slot of three");
    let refused = client.set_wield_index(3).await.unwrap_err().to_string();
    assert!(refused.contains("hotbar slot does not exist"), "{refused}");

    command(&mut client, "ft_hotbar", "16", "hotbar set").await;
    wait_until(&mut client, "the bigger hotbar", |c| {
        c.session().hotbar_size() == 16
    })
    .await;
    client.set_wield_index(15).await.expect("a slot of sixteen");
    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn the_game_updates_and_removes_a_detached_inventory() {
    use ferris_luanti_session::client::Client;

    let name = unique_name("v");
    let mut config = Config::new(name.clone());
    config.media = MediaPolicy::None;
    config.view_range = 2;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");
    wait_until(&mut client, "the first inventory", |c| {
        c.session().hotbar_size() == 8
    })
    .await;
    // the mod names it after the player, so that tests do not share one
    let inventory = format!("ferris_test_{name}");
    assert!(client.session().detached_inventory(&inventory).is_none());
    let dirt = |c: &Client<SrpLogin>| {
        c.session()
            .detached_inventory(&inventory)
            .and_then(|i| i.item("main", 0))
            .map(|stack| (stack.name.clone(), stack.count))
    };

    command(&mut client, "ft_inventory", "3", "inventory set").await;
    wait_until(&mut client, "the new inventory", |c| {
        dirt(c) == Some(("default:dirt".into(), 3))
    })
    .await;
    command(&mut client, "ft_inventory", "7", "inventory set").await;
    wait_until(&mut client, "the update", |c| {
        dirt(c) == Some(("default:dirt".into(), 7))
    })
    .await;
    command(&mut client, "ft_inventory", "remove", "inventory removed").await;
    wait_until(&mut client, "the removal", |c| {
        c.session().detached_inventory(&inventory).is_none()
    })
    .await;
    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn the_game_grants_and_revokes_the_movement_privileges() {
    use ferris_luanti_session::client::Client;

    let mut config = Config::new(unique_name("q"));
    config.media = MediaPolicy::None;
    config.view_range = 2;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");
    let held = |c: &Client<SrpLogin>| {
        ["fly", "fast", "noclip"].map(|p| c.session().player().has_privilege(p))
    };
    wait_until(&mut client, "the first privileges", |c| {
        c.session().player().has_privilege("interact")
    })
    .await;
    assert_eq!(held(&client), [false; 3]);

    command(&mut client, "ft_movement_privs", "grant", "privileges set").await;
    wait_until(&mut client, "the privileges", |c| held(c) == [true; 3]).await;
    command(&mut client, "ft_movement_privs", "revoke", "privileges set").await;
    wait_until(&mut client, "them to go", |c| held(c) == [false; 3]).await;
    assert!(client.session().player().has_privilege("interact"));
    client.disconnect().await.expect("disconnect failed");
}

// ---- walking, checked in the arena -----------------------------------------
//
// The server checks the speed of a moving player, so that it never moves the
// player back is part of what these tests check. Positions below are relative
// to the arena's corner; its floor's top is at height 0.5.

type TestClient = ferris_luanti_session::client::Client<SrpLogin>;

/// A position relative to the arena's corner, in the world.
fn in_arena(x: f32, y: f32, z: f32) -> ferris_luanti_proto::wire::V3f {
    ferris_luanti_proto::wire::V3f {
        x: f32::from(ARENA.0) + x,
        y: f32::from(ARENA.1) + y,
        z: f32::from(ARENA.2) + z,
    }
}

/// The player's height above the arena corner's.
fn height(p: ferris_luanti_proto::wire::V3f) -> f32 {
    p.y - f32::from(ARENA.1)
}

/// Joins and goes to the arena.
async fn arena_player(tag: &str) -> TestClient {
    use ferris_luanti_session::client::Client;
    let mut config = Config::new(unique_name(tag));
    config.media = MediaPolicy::None;
    config.view_range = 2;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");
    go_to_arena(&mut client).await;
    client
}

/// Has the server put the player there, and lets it take that in.
async fn teleport_to(client: &mut TestClient, x: f32, y: f32, z: f32) {
    let to = in_arena(x, y, z);
    client
        .send_command("teleport", &format!("{},{},{}", to.x, to.y, to.z))
        .await
        .unwrap();
    timeout(Duration::from_secs(20), async {
        loop {
            if let Some(Event::Moved { position, .. }) =
                client.next_event().await.expect("client error")
                && (position.x - to.x).abs() < 0.2
                && (position.z - to.z).abs() < 0.2
            {
                return;
            }
        }
    })
    .await
    .expect("the teleport never happened");
}

/// Walks with the same input for that long. Returns where the player was after
/// every step; the server must not have moved it back.
async fn walk_for(
    client: &mut TestClient,
    input: ferris_luanti_session::physics::WalkInput,
    seconds: f32,
) -> Vec<ferris_luanti_proto::wire::V3f> {
    let mut path = Vec::new();
    let steps = (seconds / 0.09).round() as usize;
    let (done, moved_back) = walk_until(
        client,
        |_| input,
        |p| {
            path.push(p);
            path.len() > steps
        },
        Duration::from_secs(60),
    )
    .await;
    assert!(done, "the steps were not taken");
    assert_eq!(moved_back, 0, "the server moved the player back: {path:?}");
    path
}

/// The keys the server sees the player hold, as `get_player_control_bits`
/// gives them, once the client has had a moment to report what it holds.
async fn controls(client: &mut TestClient) -> u32 {
    let _ = timeout(Duration::from_millis(300), async {
        loop {
            client.next_event().await.unwrap().unwrap();
        }
    })
    .await;
    client.send_command("ft_controls", "").await.unwrap();
    timeout(Duration::from_secs(30), async {
        loop {
            if let Event::Chat { message, .. } = client.next_event().await.unwrap().unwrap()
                && let Some(bits) = message.strip_prefix("ferris_test: controls ")
            {
                return bits.trim().parse().unwrap();
            }
        }
    })
    .await
    .expect("/ft_controls never answered")
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn live_the_server_sees_the_keys_the_player_holds() {
    use ferris_luanti_session::physics::WalkInput;
    use ferris_luanti_session::session::Keys;
    let mut client = arena_player("keys").await;
    teleport_to(&mut client, -1.0, 0.6, 5.0).await;
    settle(&mut client).await;
    assert_eq!(controls(&mut client).await, 0);

    // walking the way it looks holds up (bit 0)
    client.set_look(0.0, EAST_HEADING);
    walk_for(&mut client, WalkInput::new(EAST_HEADING, 1.0), 0.3).await;
    assert_eq!(controls(&mut client).await, 0b1);
    // and to its left, left (bit 2), sneaking (bit 6)
    walk_for(
        &mut client,
        WalkInput::new(EAST_HEADING + 90.0, 1.0).with_sneak(true),
        0.3,
    )
    .await;
    assert_eq!(controls(&mut client).await, 0b100_0100);

    // held standing still: jump (bit 4) and aux1 (bit 5)
    client.set_held_keys(Keys {
        jump: true,
        aux1: true,
        ..Keys::default()
    });
    assert_eq!(controls(&mut client).await, 0b11_0000);
    client.set_held_keys(Keys::default());
    assert_eq!(controls(&mut client).await, 0);
    client.disconnect().await.unwrap();
}

/// Lets the player fall and come to rest.
async fn settle(client: &mut TestClient) {
    walk_for(
        client,
        ferris_luanti_session::physics::WalkInput::default(),
        1.0,
    )
    .await;
}

fn last(path: &[ferris_luanti_proto::wire::V3f]) -> ferris_luanti_proto::wire::V3f {
    *path.last().expect("a step")
}

/// Heading 270 is east, towards +x.
const EAST_HEADING: f32 = 270.0;

async fn movement_privileges(client: &mut TestClient) {
    command(client, "ft_movement_privs", "grant", "privileges set").await;
    wait_until(client, "the movement privileges", |c| {
        ["fly", "fast", "noclip"]
            .iter()
            .all(|p| c.session().player().has_privilege(p))
    })
    .await;
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn live_swimming_sinks_slowly_dives_and_comes_up() {
    let _turn = WORLD_CHANGES.lock().await;
    use ferris_luanti_session::physics::WalkInput;
    let mut client = arena_player("sw").await;
    // into the pool, three deep: its floor is 2.5 below the corner
    teleport_to(&mut client, 2.0, 0.0, 2.0).await;
    let idle = walk_for(&mut client, WalkInput::default(), 2.0).await;
    println!("idle in water from 0: {}", height(last(&idle)));
    assert!(height(last(&idle)) < 0.0, "does not sink");
    assert!(height(last(&idle)) > -2.0, "falls as through air");
    let down = walk_for(&mut client, WalkInput::default().with_sneak(true), 3.0).await;
    println!("after diving: {}", height(last(&down)));
    assert!(height(last(&down)) < -2.0, "did not dive");
    let up = walk_for(&mut client, WalkInput::default().with_jump(true), 3.0).await;
    println!("after swimming up: {}", height(last(&up)));
    assert!(
        up.iter().any(|&p| height(p) > 0.0),
        "did not reach the surface"
    );
    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn live_ice_is_slippery_and_stone_is_not() {
    let _turn = WORLD_CHANGES.lock().await;
    use ferris_luanti_session::physics::WalkInput;
    let mut client = arena_player("ic").await;
    // how far it slides on after walking east for a moment
    let mut slide = [0.0f32; 2];
    for (n, (x, z)) in [(10.5, 2.0), (0.0, 5.0)].into_iter().enumerate() {
        teleport_to(&mut client, x, 0.6, z).await;
        settle(&mut client).await;
        let going = walk_for(&mut client, WalkInput::new(EAST_HEADING, 1.0), 0.45).await;
        let still = walk_for(&mut client, WalkInput::default(), 1.5).await;
        slide[n] = last(&still).x - last(&going).x;
    }
    println!("slid {} on ice, {} on stone", slide[0], slide[1]);
    assert!(
        slide[0] > slide[1] + 0.3,
        "ice is no more slippery: {slide:?}"
    );
    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn live_bouncy_floor_throws_the_player_back_up() {
    let _turn = WORLD_CHANGES.lock().await;
    use ferris_luanti_session::physics::WalkInput;
    let mut client = arena_player("bo").await;
    // the highest it gets after first touching down, on bouncy floor and stone
    let mut rebound = [0.0f32; 2];
    for (n, z) in [8.0, 5.0].into_iter().enumerate() {
        teleport_to(&mut client, 2.0, 5.0, z).await;
        let path = walk_for(&mut client, WalkInput::default(), 2.5).await;
        let down = path
            .iter()
            .position(|&p| height(p) < 1.0)
            .expect("never came down");
        // the first low point, then what follows it
        let low = (down..path.len() - 1)
            .find(|&i| height(path[i + 1]) > height(path[i]) + 0.01)
            .unwrap_or(path.len() - 1);
        rebound[n] = path[low..]
            .iter()
            .map(|&p| height(p))
            .fold(f32::MIN, f32::max);
    }
    println!("rebound {} on bouncy, {} on stone", rebound[0], rebound[1]);
    assert!(rebound[0] > 1.5, "no bounce: {rebound:?}");
    assert!(rebound[1] < 0.7, "stone bounced: {rebound:?}");
    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn live_a_no_jump_floor_stops_jumping() {
    let _turn = WORLD_CHANGES.lock().await;
    use ferris_luanti_session::physics::WalkInput;
    let mut client = arena_player("nj").await;
    let mut highest = [0.0f32; 2];
    for (n, z) in [8.0, 5.0].into_iter().enumerate() {
        teleport_to(&mut client, 7.0, 0.6, z).await;
        settle(&mut client).await;
        let path = walk_for(&mut client, WalkInput::default().with_jump(true), 1.2).await;
        highest[n] = path.iter().map(|&p| height(p)).fold(f32::MIN, f32::max);
    }
    println!(
        "jumped to {} on no_jump, {} on stone",
        highest[0], highest[1]
    );
    assert!(highest[0] < 0.7, "jumped: {highest:?}");
    assert!(highest[1] > 1.2, "stone: {highest:?}");
    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn live_fast_movement_with_the_privilege() {
    let _turn = WORLD_CHANGES.lock().await;
    use ferris_luanti_session::physics::WalkInput;
    let mut client = arena_player("fa").await;
    let input = WalkInput::new(EAST_HEADING, 1.0)
        .with_fast_move(true)
        .with_aux1(true);
    let mut went = [0.0f32; 2];
    for (n, on) in [false, true].into_iter().enumerate() {
        // without the privilege first, then with it
        if on {
            movement_privileges(&mut client).await;
        }
        teleport_to(&mut client, -1.0, 0.6, 5.0).await;
        settle(&mut client).await;
        let start = client.session().player().position().unwrap();
        went[n] = last(&walk_for(&mut client, input, 0.7).await).x - start.x;
    }
    println!("went {} without fast, {} with", went[0], went[1]);
    assert!(went[0] < 3.5, "fast without the privilege: {went:?}");
    assert!(went[1] > 7.0, "not fast: {went:?}");
    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn live_flying_goes_up_hovers_and_comes_down() {
    let _turn = WORLD_CHANGES.lock().await;
    use ferris_luanti_session::physics::WalkInput;
    let mut client = arena_player("fl").await;
    movement_privileges(&mut client).await;
    teleport_to(&mut client, 4.0, 0.6, 5.0).await;
    settle(&mut client).await;
    let fly = WalkInput::default().with_free_move(true);
    let up = last(&walk_for(&mut client, fly.with_jump(true), 1.2).await);
    assert!(height(up) > 3.5, "did not climb: {up:?}");
    walk_for(&mut client, fly, 0.5).await;
    let held = last(&walk_for(&mut client, fly, 0.5).await);
    let later = last(&walk_for(&mut client, fly, 1.5).await);
    assert!(
        (later.y - held.y).abs() < 0.2,
        "drifted: {held:?} {later:?}"
    );
    let down = last(&walk_for(&mut client, fly.with_sneak(true), 0.6).await);
    assert!(down.y < later.y - 1.5, "did not descend: {down:?}");
    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn live_noclip_goes_through_a_wall() {
    let _turn = WORLD_CHANGES.lock().await;
    use ferris_luanti_session::physics::WalkInput;
    let mut client = arena_player("nc").await;
    movement_privileges(&mut client).await;
    // flying east at the column of stone, which stands at x 8
    let fly = WalkInput::new(EAST_HEADING, 1.0).with_free_move(true);
    let mut reached = [0.0f32; 2];
    for (n, noclip) in [false, true].into_iter().enumerate() {
        teleport_to(&mut client, 5.0, 2.0, 0.0).await;
        let path = walk_for(&mut client, fly.with_noclip(noclip), 1.5).await;
        reached[n] = last(&path).x - f32::from(ARENA.0);
    }
    println!("reached {} flying, {} with noclip", reached[0], reached[1]);
    assert!(reached[0] < 7.5, "went through without noclip: {reached:?}");
    assert!(reached[1] > 9.0, "stopped with noclip: {reached:?}");
    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn live_autojump_gets_up_a_ledge() {
    let _turn = WORLD_CHANGES.lock().await;
    use ferris_luanti_session::physics::WalkInput;
    let mut client = arena_player("aj").await;
    // east at a ledge one node high, which stands at x 12
    let mut reached = [0.0f32; 2];
    for (n, autojump) in [false, true].into_iter().enumerate() {
        teleport_to(&mut client, 9.0, 0.6, 11.0).await;
        settle(&mut client).await;
        let input = WalkInput::new(EAST_HEADING, 1.0).with_autojump(autojump);
        let path = walk_for(&mut client, input, 1.8).await;
        reached[n] = last(&path).x - f32::from(ARENA.0);
    }
    println!(
        "reached {} without autojump, {} with",
        reached[0], reached[1]
    );
    assert!(reached[0] < 11.5, "got past without: {reached:?}");
    assert!(reached[1] > 12.5, "did not get up: {reached:?}");
    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn live_pitch_move_flies_where_the_player_looks() {
    let _turn = WORLD_CHANGES.lock().await;
    use ferris_luanti_session::physics::WalkInput;
    let mut client = arena_player("pm").await;
    movement_privileges(&mut client).await;
    let fly = WalkInput::new(EAST_HEADING, 1.0)
        .with_free_move(true)
        .with_pitch(-45.0);
    let mut rose = [0.0f32; 2];
    for (n, pitch_move) in [false, true].into_iter().enumerate() {
        teleport_to(&mut client, -1.0, 2.0, 5.0).await;
        let start = client.session().player().position().unwrap();
        let path = walk_for(&mut client, fly.with_pitch_move(pitch_move), 1.2).await;
        rose[n] = last(&path).y - start.y;
    }
    println!("rose {} level, {} with pitch_move", rose[0], rose[1]);
    assert!(rose[0].abs() < 0.2, "level flight rose: {rose:?}");
    assert!(rose[1] > 2.0, "did not follow the pitch: {rose:?}");
    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn live_the_games_physics_override_is_applied() {
    let _turn = WORLD_CHANGES.lock().await;
    use ferris_luanti_session::physics::WalkInput;
    let mut client = arena_player("po").await;
    let mut went = [0.0f32; 2];
    for (n, on) in [false, true].into_iter().enumerate() {
        if on {
            command(&mut client, "ft_physics", "fast", "physics set").await;
            wait_until(&mut client, "the override", |c| {
                let o = c.session().physics_override();
                o.sneak_glitch && (o.speed - 2.0).abs() < 1e-3
            })
            .await;
        }
        teleport_to(&mut client, -1.0, 0.6, 5.0).await;
        settle(&mut client).await;
        let start = client.session().player().position().unwrap();
        let path = walk_for(&mut client, WalkInput::new(EAST_HEADING, 1.0), 1.0).await;
        went[n] = last(&path).x - start.x;
    }
    println!("went {} at normal speed, {} at double", went[0], went[1]);
    assert!(went[1] > went[0] * 1.6, "not faster: {went:?}");
    command(&mut client, "ft_physics", "reset", "physics set").await;
    client.disconnect().await.expect("disconnect failed");
}

/// The control for the tests above: the server does move back a player who
/// reports moving faster than it can.
#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn live_the_server_moves_back_a_player_who_cheats() {
    let _turn = WORLD_CHANGES.lock().await;
    let mut client = arena_player("ch").await;
    teleport_to(&mut client, -1.0, 0.6, 5.0).await;
    settle(&mut client).await;
    // two nodes every step is over twenty a second, five times walking
    let (corrected, _) = {
        let mut moved_back = 0;
        let mut tick = tokio::time::interval(Duration::from_millis(90));
        let mut x = 0.0;
        let found = timeout(Duration::from_secs(15), async {
            while moved_back == 0 {
                tokio::select! {
                    _ = tick.tick() => {
                        x = if x > 14.0 { 0.0 } else { x + 2.0 };
                        client.set_position(in_arena(x, 0.5, 5.0));
                    }
                    event = client.next_event() => {
                        if let Some(Event::Moved { .. }) = event.expect("client error") {
                            moved_back += 1;
                        }
                    }
                }
            }
        })
        .await;
        (found.is_ok(), moved_back)
    };
    assert!(corrected, "the server never objected, so its check is off");
    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the server from docker/luanti-test"]
async fn a_sign_is_written_through_its_form_and_a_chest_shows_one() {
    use ferris_luanti_proto::formspec::{Element, ListLocation};
    use ferris_luanti_proto::inventory::InventoryLocation;
    use ferris_luanti_proto::wire::V3s16;
    use ferris_luanti_session::client::Client;

    let _turn = WORLD_CHANGES.lock().await;
    let mut config = Config::new(unique_name("s"));
    config.media = MediaPolicy::None;
    config.view_range = 2;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");

    async fn wait_for(
        client: &mut Client<SrpLogin>,
        what: &str,
        mut done: impl FnMut(&Client<SrpLogin>) -> bool,
    ) {
        timeout(Duration::from_secs(30), async {
            while !done(client) {
                client
                    .next_event()
                    .await
                    .expect("client error")
                    .expect("the connection closed");
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
    }

    land_on_fresh_ground(&mut client).await;
    wait_for(&mut client, "the inventory", |c| {
        c.session().inventory().list("main").is_some()
    })
    .await;
    for item in ["default:dirt", "default:sign_wall_wood", "default:chest"] {
        client.send_command("giveme", item).await.unwrap();
    }
    wait_for(&mut client, "the items", |c| {
        let main = c.session().inventory().list("main").unwrap();
        ["default:dirt", "default:sign_wall_wood", "default:chest"]
            .iter()
            .all(|n| main.items.iter().any(|i| i.name == *n))
    })
    .await;
    let slot = |client: &Client<SrpLogin>, name: &str| {
        client
            .session()
            .inventory()
            .list("main")
            .unwrap()
            .items
            .iter()
            .position(|i| i.name == name)
            .unwrap() as u16
    };

    // a block of dirt on the ground, with a sign on its east side
    let (dx, dz) = run_column();
    let ground = timeout(Duration::from_secs(30), async {
        loop {
            if let Some(pos) = surface_at(&client, dx, dz) {
                return pos;
            }
            client
                .next_event()
                .await
                .expect("client error")
                .expect("closed");
        }
    })
    .await
    .expect("no ground to build on");
    let block = V3s16 {
        y: ground.y + 1,
        ..ground
    };
    // free spots beside the block, for the sign and then the chest
    let free_sides: Vec<V3s16> = [(1, 0), (-1, 0), (0, 1), (0, -1)]
        .into_iter()
        .map(|(dx, dz)| V3s16 {
            x: block.x + dx,
            z: block.z + dz,
            ..block
        })
        .filter(|&p| {
            client
                .session()
                .world()
                .node(p)
                .and_then(|n| client.session().node_name(n.content))
                == Some("air")
        })
        .collect();
    assert!(free_sides.len() >= 2, "no room beside the block");
    let sign = free_sides[0];
    let dirt = slot(&client, "default:dirt");
    client.set_wield_index(dirt).await.unwrap();
    client.place(ground, block).await.unwrap();
    wait_for(&mut client, "the dirt", |c| {
        c.session()
            .world()
            .node(block)
            .and_then(|n| c.session().node_name(n.content))
            == Some("default:dirt")
    })
    .await;
    let sign_slot = slot(&client, "default:sign_wall_wood");
    client.set_wield_index(sign_slot).await.unwrap();
    client.place(block, sign).await.unwrap();
    wait_for(&mut client, "the sign's form in its metadata", |c| {
        c.session().node_formspec(sign).is_some()
    })
    .await;

    // fill in the sign and send it
    let mut form = client.session().node_formspec(sign).unwrap();
    println!("sign form: {:?}", form.formspec().elements);
    assert!(form.input_names().any(|n| n == "text"));
    assert!(form.set_text("text", "hello from ferris"));
    // Enter in the field submits and closes, which is what saves a sign
    let answer = form.enter("text").unwrap();
    assert!(answer.quits());
    client.send_node_fields(sign, "", &answer).await.unwrap();
    wait_for(&mut client, "the sign's new text", |c| {
        c.session()
            .world()
            .metadata(sign)
            .and_then(|m| m.text("text"))
            .is_some_and(|t| t == "hello from ferris")
    })
    .await;
    // and opening the form again shows it
    let mut again = client.session().node_formspec(sign).unwrap();
    assert_eq!(again.submit().fields["text"], "hello from ferris");

    // a chest shows its form from the server when it is right-clicked
    let chest = free_sides[1];
    let chest_slot = slot(&client, "default:chest");
    client.set_wield_index(chest_slot).await.unwrap();
    client
        .place(
            V3s16 {
                y: chest.y - 1,
                ..chest
            },
            chest,
        )
        .await
        .unwrap();
    wait_for(&mut client, "the chest", |c| {
        c.session().world().metadata(chest).is_some()
    })
    .await;
    client
        .place(
            chest,
            V3s16 {
                y: chest.y + 1,
                ..chest
            },
        )
        .await
        .unwrap();
    let (formname, text) = timeout(Duration::from_secs(20), async {
        loop {
            if let Some(Event::ShowFormspec { formname, formspec }) =
                client.next_event().await.expect("client error")
            {
                return (formname, formspec);
            }
        }
    })
    .await
    .expect("the chest never showed its form");
    println!("form {formname:?}: {text}");
    let form = client.session().open_form(&text);
    let lists: Vec<_> = form
        .formspec()
        .elements
        .iter()
        .filter_map(|e| match e {
            Element::List { location, name, .. } => Some((location.clone(), name.clone())),
            _ => None,
        })
        .collect();
    println!("lists in it: {lists:?}");
    // a real game's form, prepend included, is understood in full
    let unread: Vec<_> = form
        .formspec()
        .elements
        .iter()
        .filter(|e| matches!(e, Element::Other { .. }))
        .collect();
    assert!(unread.is_empty(), "{unread:?}");
    assert!(
        lists.iter().any(|(l, n)| n == "main"
            && matches!(
                l,
                ListLocation::Inventory(InventoryLocation::NodeMeta(_)) | ListLocation::Context
            )),
        "{lists:?}"
    );
    assert!(lists.iter().any(
        |(l, n)| n == "main" && *l == ListLocation::Inventory(InventoryLocation::CurrentPlayer)
    ));
    // close it, as the Escape key does
    let mut form = form;
    client
        .send_form_fields(&formname, &form.close())
        .await
        .unwrap();
    client.disconnect().await.expect("disconnect failed");
}

/// Reads events until one is `wanted`, passing over the rest.
async fn event_where(
    client: &mut TestClient,
    what: &str,
    wanted: impl Fn(&Event) -> bool,
) -> Event {
    timeout(Duration::from_secs(60), async {
        loop {
            let event = client
                .next_event()
                .await
                .expect("client error")
                .expect("the connection closed");
            if wanted(&event) {
                return event;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("never saw {what}"))
}

/// A client that has joined and reconnects when the server asks.
async fn reconnecting_player(name: &str) -> TestClient {
    use ferris_luanti_session::client::Client;
    let mut config = Config::new(name);
    config.media = MediaPolicy::None;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");
    let mut policy = Reconnect::new();
    policy.server_request = true;
    policy.delay = Duration::from_secs(1);
    client.set_reconnect(policy, || SrpLogin::new("pw"));
    client
}

#[tokio::test]
#[ignore = "needs the test server in docker/luanti-test"]
async fn live_a_kick_that_asks_to_reconnect_is_followed_back_in() {
    let mut client = reconnecting_player(&unique_name("rejoin")).await;
    client.wait_ready().await.unwrap();

    // twice, as the count starts over once back in
    for _ in 0..2 {
        client.send_command("ft_kick", "reconnect").await.unwrap();
        let denied = event_where(&mut client, "the kick", |e| {
            matches!(e, Event::Denied { .. })
        })
        .await;
        assert!(
            matches!(
                &denied,
                Event::Denied {
                    reason: DenyReason::CustomString,
                    reconnect: true,
                    ..
                }
            ),
            "{denied:?}"
        );
        let next = client.next_event().await.unwrap();
        assert!(
            matches!(
                next,
                Some(Event::Reconnecting {
                    cause: ReconnectCause::ServerRequest,
                    attempt: 1,
                    attempts: 3,
                    ..
                })
            ),
            "{next:?}"
        );
        event_where(&mut client, "the rejoin", |e| *e == Event::Ready).await;
    }

    // without the flag, and kicks not covered, that is the end
    client.send_command("ft_kick", "stay").await.unwrap();
    event_where(&mut client, "the last kick", |e| {
        matches!(
            e,
            Event::Denied {
                reconnect: false,
                ..
            }
        )
    })
    .await;
    assert!(client.next_event().await.unwrap().is_none());
}

/// Leaving and coming straight back. A server before 5.18.0 stops if it gets
/// `CLIENT_READY` too soon, which the client holds back for; 5.18.0 refuses
/// the name instead while it still knows the player who left.
#[tokio::test]
#[ignore = "needs the test server in docker/luanti-test"]
async fn live_rejoining_at_once_leaves_the_server_serving() {
    use ferris_luanti_session::client::Client;
    let name = unique_name("again");
    for attempt in 0..10 {
        let mut config = Config::new(name.clone());
        config.media = MediaPolicy::None;
        let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
            .await
            .expect("could not reach the test server; is docker/luanti-test running?");
        client.wait_ready().await.unwrap();
        client.send_command("ft_controls", "").await.unwrap();
        let refused = timeout(Duration::from_secs(30), async {
            loop {
                match client.next_event().await {
                    Ok(Some(Event::Chat { message, .. }))
                        if message.starts_with("ferris_test: controls ") =>
                    {
                        return false;
                    }
                    Ok(Some(Event::Denied {
                        reason: DenyReason::AlreadyConnected,
                        ..
                    })) => return true,
                    Ok(Some(_)) => {}
                    other => panic!("attempt {attempt}: {other:?}"),
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("attempt {attempt}: the server stopped answering"));
        if refused {
            let protocol = client.session().server_protocol();
            assert!(
                protocol >= Some(54),
                "attempt {attempt}: {protocol:?} refused"
            );
            assert!(attempt > 0, "the first join was refused");
        } else {
            client.disconnect().await.unwrap();
        }
    }
}

#[tokio::test]
#[ignore = "needs the test server in docker/luanti-test"]
async fn live_a_name_in_use_is_tried_once_more() {
    let name = unique_name("twice");
    let mut holder = reconnecting_player(&name).await;
    holder.wait_ready().await.unwrap();

    let mut second = reconnecting_player(&name).await;
    let refused = |e: &Event| {
        matches!(
            e,
            Event::Denied {
                reason: DenyReason::AlreadyConnected,
                ..
            }
        )
    };
    event_where(&mut second, "the refusal", refused).await;
    let next = second.next_event().await.unwrap();
    assert!(
        matches!(
            next,
            Some(Event::Reconnecting {
                cause: ReconnectCause::AlreadyConnected,
                attempt: 1,
                ..
            })
        ),
        "{next:?}"
    );
    event_where(&mut second, "the second refusal", refused).await;
    let end = second.next_event().await;
    assert!(
        matches!(
            end,
            Err(ClientError::Denied {
                reason: DenyReason::AlreadyConnected,
                ..
            })
        ),
        "{end:?}"
    );
    holder.disconnect().await.unwrap();
}

/// The id of the one object of that entity name, if there is one.
fn entity(client: &TestClient, name: &str) -> Option<u16> {
    let mut found = client
        .session()
        .world()
        .objects()
        .filter(|o| o.name == name);
    found.next().map(|o| o.id)
}

#[tokio::test]
#[ignore = "needs the server in docker/luanti-test"]
async fn live_a_models_looks_tracks_bones_and_child_arrive() {
    use ferris_luanti_proto::object::{Sprite, TrackId};
    use ferris_luanti_session::client::Client;

    let mut config = Config::new(unique_name("model"));
    config.media = MediaPolicy::None;
    config.view_range = 2;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");
    wait_until(&mut client, "a position", |c| {
        c.session().player().position().is_some()
    })
    .await;

    command(&mut client, "ft_model", "spawn", "model spawn").await;
    wait_until(&mut client, "the model and its child", |c| {
        let (Some(model), Some(child)) = (
            entity(c, "ferris_test:model"),
            entity(c, "ferris_test:model_child"),
        ) else {
            return false;
        };
        let world = c.session().world();
        world
            .object(model)
            .is_some_and(|m| m.children.contains(&child))
    })
    .await;
    let id = entity(&client, "ferris_test:model").unwrap();
    let named = TrackId::Name("wave".into());
    // named animation tracks came with 5.17
    let tracks = client.session().server_protocol().unwrap() >= 53;

    command(&mut client, "ft_model", "dress", "model dress").await;
    wait_until(&mut client, "the changes", |c| {
        let o = c.session().world().object(id).unwrap();
        (o.animations.contains_key(&named) || !tracks)
            && o.sprite.is_some()
            && !o.bones.is_empty()
            && !o.texture_modifier.is_empty()
            && o.animations
                .get(&TrackId::Number(0))
                .is_some_and(|a| a.fps == 15.0)
    })
    .await;
    let o = client.session().world().object(id).unwrap();
    assert_eq!(o.texture_modifier, "^[invert:rgb");
    assert_eq!(
        o.sprite,
        Some(Sprite {
            base: (1, 0),
            frames: 3,
            frame_length: 0.5,
            select_by_yaw_pitch: true,
        })
    );
    let head = o.bones["Head"];
    let p = head.position;
    assert_eq!((p.vector.x, p.vector.y, p.vector.z), (1.0, 2.0, 3.0));
    assert!(p.absolute && !head.rotation.absolute && !head.scale.absolute);
    // Lua gives radians; the wire carries degrees
    assert!((head.rotation.vector.y - 90.0).abs() < 0.01, "{head:?}");
    assert_eq!(head.rotation.interpolation, 0.5);
    assert_eq!(head.scale.vector.x, 2.0);
    if tracks {
        let wave = o.animations[&named];
        assert_eq!((wave.fps, wave.priority), (4.0, 2));
        assert_eq!((wave.frame_range.x, wave.frame_range.y), (0.0, 5.0));
        assert!(wave.looping && wave.current_frame == Some(0.0), "{wave:?}");
    }

    // the track that changes: the named one, or the only one there is
    let changing = if tracks {
        named.clone()
    } else {
        TrackId::Number(0)
    };
    command(&mut client, "ft_model", "faster", "model faster").await;
    wait_until(&mut client, "the new speed", |c| {
        let o = c.session().world().object(id).unwrap();
        o.animations.get(&changing).is_some_and(|a| a.fps == 9.0)
    })
    .await;
    if tracks {
        command(&mut client, "ft_model", "stop", "model stop").await;
        wait_until(&mut client, "the track to stop", |c| {
            let o = c.session().world().object(id).unwrap();
            !o.animations.contains_key(&named) && o.animations.contains_key(&TrackId::Number(0))
        })
        .await;
    }

    command(&mut client, "ft_model", "remove", "model remove").await;
    wait_until(&mut client, "the model to go", |c| {
        entity(c, "ferris_test:model").is_none()
    })
    .await;
    client.disconnect().await.expect("disconnect failed");
}

#[tokio::test]
#[ignore = "needs the test server"]
async fn live_command_replies_are_collected_and_refusals_recognized() {
    use ferris_luanti_session::client::Client;
    use ferris_luanti_session::command::{CommandFailure, ReplyTiming};

    let mut config = Config::new(unique_name("r"));
    config.media = MediaPolicy::None;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");
    client.wait_ready().await.unwrap();
    let timing = ReplyTiming::default();

    let status = client.run_command("status", "", timing).await.unwrap();
    assert!(
        status.lines.iter().any(|l| l.starts_with("# Server: ")),
        "{status:?}"
    );
    assert_eq!(status.failure, None);
    let unknown = client.run_command("no_such", "", timing).await.unwrap();
    assert_eq!(
        unknown.failure,
        Some(CommandFailure::Unknown),
        "{unknown:?}"
    );
    let denied = client.run_command("ban", "nobody", timing).await.unwrap();
    assert_eq!(
        denied.failure,
        Some(CommandFailure::NoPermission),
        "{denied:?}"
    );
    client.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "needs the test server"]
async fn live_every_command_is_listed_with_its_description() {
    use ferris_luanti_session::client::Client;
    use ferris_luanti_session::command::ReplyTiming;

    let mut config = Config::new(unique_name("h"));
    config.media = MediaPolicy::None;
    let mut client = Client::connect(server_addr(), config, SrpLogin::new("pw"))
        .await
        .expect("could not reach the test server; is docker/luanti-test running?");
    client.wait_ready().await.unwrap();

    let commands = client.list_commands(ReplyTiming::default()).await.unwrap();
    println!("{} commands", commands.len());
    let find = |name: &str| commands.iter().find(|c| c.name == name).unwrap();
    assert!(find("help").allowed && find("help").mod_name == "*builtin*");
    assert!(!find("ban").allowed);
    assert_eq!(find("ft_arena").mod_name, "ferris_test");
    assert_eq!(
        find("ft_arena").description,
        "Build the Ferris Luanti test arena"
    );
    assert_eq!(find("ft_kick").params, "reconnect | stay");
    assert!(
        commands.iter().all(|c| !c.description.is_empty()),
        "{:?}",
        commands
            .iter()
            .filter(|c| c.description.is_empty())
            .collect::<Vec<_>>()
    );
    client.disconnect().await.unwrap();
}
