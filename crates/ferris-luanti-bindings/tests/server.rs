//! The bindings' requests against a real Luanti server.
//!
//! Opt-in (`#[ignore]`), and needs the throwaway server from
//! `docker/luanti-test` to be running:
//!
//! ```sh
//! cargo test -p ferris-luanti-bindings --test server -- --ignored --nocapture
//! ```
//!
//! Set `FERRIS_LUANTI_TEST_SERVER` to override the address (default
//! `127.0.0.1:30010`). Only ever point this at a throwaway server.

// Test code: panicking on unexpected results is the point.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ferris_luanti_bindings::{Login, Next, Worker};
use serde_json::{Value, json};

const LIMIT: Duration = Duration::from_secs(60);

fn ask(worker: &Worker, request: Value) -> Value {
    let shown = request.to_string();
    let request = serde_json::from_value(request).unwrap();
    match worker.request(request) {
        Ok(answer) => answer,
        Err(e) => panic!("{shown}: {e}"),
    }
}

/// Reads events until `found` gives something.
fn until<T>(worker: &Worker, mut found: impl FnMut(&Worker) -> Option<T>) -> T {
    let end = Instant::now() + LIMIT;
    loop {
        if let Some(found) = found(worker) {
            return found;
        }
        assert!(Instant::now() < end, "it never happened");
        let next = worker.next_event(Duration::from_millis(100));
        assert!(!matches!(next, Next::Ended(_)), "{next:?}");
    }
}

#[test]
#[ignore = "needs the Docker test server"]
fn a_program_plays_through_json() {
    let address =
        std::env::var("FERRIS_LUANTI_TEST_SERVER").unwrap_or_else(|_| "127.0.0.1:30010".into());
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let folder = std::env::temp_dir().join(format!("ferris-luanti-live-{nanos}"));
    std::fs::create_dir_all(&folder).unwrap();
    let database = format!("sqlite:{}", folder.join("memory.db").display());
    let login: Login = serde_json::from_value(json!({
        "server": address,
        "password": "bindings",
        "config": {"player_name": format!("bnd{}", nanos % 100_000_000)},
        "memory": {"url": database, "name": "test", "save_changes_every": 0},
        "media_cache": folder.join("media"),
    }))
    .unwrap();
    let worker = Worker::login(login).unwrap();
    assert_eq!(ask(&worker, json!("State")), "Ready");

    // the ground arrives, and the player falls onto it: as in the library,
    // there is gravity only while the program walks
    let (below, ground) = until(&worker, |worker| {
        let fall = json!({"Walk": {"input": {"speed": 0}, "dt": 0.1}});
        // refused until there is a position and a map
        let _ = worker.request(serde_json::from_value(fall).unwrap());
        let at = ask(worker, json!("Player"))["position"].clone();
        let node =
            |axis: &str, down: f64| (at[axis].as_f64().unwrap_or_default() - down + 0.5).floor();
        // half a node under the feet
        let below = json!({
            "x": node("x", 0.0) as i64, "y": node("y", 0.5) as i64, "z": node("z", 0.0) as i64
        });
        let ground = ask(worker, json!({"Node": {"pos": below}}));
        let solid = ground["name"].as_str().is_some_and(|name| name != "air");
        solid.then_some((below, ground))
    });
    println!("standing on {ground}");

    // what the server defines
    let name = ground["name"].clone();
    assert!(ask(&worker, json!({"NodeDefinition": {"name": name}})).is_object());
    assert!(ask(&worker, json!("NodeNames")).as_array().unwrap().len() > 100);
    let pick = json!({"ItemDefinition": {"name": "default:pick_steel"}});
    assert!(ask(&worker, pick)["tool_capabilities"].is_object());
    assert!(ask(&worker, json!("Status"))["reach"].is_number());

    // its media, kept in the folder
    let media = ask(&worker, json!("MediaNames"));
    let first = media[0].as_str().unwrap();
    let file = ask(&worker, json!({"Media": {"name": first}}));
    assert!(std::fs::metadata(file["path"].as_str().unwrap()).is_ok());

    // its forms and commands
    let inventory = until(&worker, |worker| {
        let form = ask(worker, json!("InventoryFormspec"));
        form.as_str().map(str::to_string)
    });
    let form = ask(&worker, json!({"OpenForm": {"formspec": inventory}}));
    assert!(form["buttons"].is_array(), "{form}");
    let commands = ask(&worker, json!({"ListCommands": {}}));
    assert!(commands.to_string().contains("ft_inventory"), "{commands}");
    ask(
        &worker,
        json!({"RunCommand": {"command": "ft_inventory", "args": "3"}}),
    );
    until(&worker, |worker| {
        let names = ask(worker, json!("DetachedInventories"));
        names.to_string().contains("ferris").then_some(())
    });

    // walking
    let mut to = below.clone();
    to["x"] = json!(below["x"].as_i64().unwrap() + 3);
    to["y"] = json!(below["y"].as_i64().unwrap() + 1);
    until(&worker, |worker| {
        let request = serde_json::from_value(json!({"FindPath": {"to": to}})).unwrap();
        worker.request(request).ok()
    });
    ask(&worker, json!({"GoTo": {"to": to, "limit": 20}}));

    // a walk given up on the way back, with the server none the worse
    let mut back = below.clone();
    back["y"] = to["y"].clone();
    let x = |worker: &Worker| {
        ask(worker, json!("Player"))["position"]["x"]
            .as_f64()
            .unwrap()
    };
    let from = x(&worker);
    let walk = json!({"GoTo": {"to": back, "limit": 20}});
    let id = worker.start(serde_json::from_value(walk.clone()).unwrap());
    until(&worker, |worker| (x(worker) < from - 1.0).then_some(()));
    assert_eq!(ask(&worker, json!({"Cancel": {"id": id}})), 1);
    let stopped = x(&worker);
    assert!(stopped > back["x"].as_f64().unwrap() + 0.5, "{stopped}");
    ask(&worker, json!({"RunCommand": {"command": "status"}}));
    assert!((x(&worker) - stopped).abs() < 0.5);
    ask(&worker, walk);

    // what it remembers
    ask(&worker, json!("FlushMemory"));
    let remembered = ask(&worker, json!({"RememberedNode": {"pos": below}}));
    assert_eq!(remembered["name"], ground["name"]);

    ask(&worker, json!("Disconnect"));
    assert_eq!(worker.dropped_events(), 0);
    drop(worker);
    let _ = std::fs::remove_dir_all(folder);
}
