//! A sample of every answer and event, which the Go package's types are
//! tested against: `go/testdata/samples.json`. The test here fails when the
//! shape of one changes; `FERRIS_LUANTI_UPDATE_SAMPLES=1` writes the file anew,
//! and then the Go tests say what no longer fits.

#![allow(clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use ferris_luanti::Config;
use ferris_luanti::command::{CommandFailure, CommandInfo, CommandReply};
use ferris_luanti::player::Player;
use ferris_luanti::proto::content::{
    Aabb, ConnectedBoxes, ContentFeatures, ItemDefinition, NodeBox, TileAnimation,
};
use ferris_luanti::proto::map::{MapBlock, Node};
use ferris_luanti::proto::message::{AuthMethods, ChatKind, DenyReason, Movement, ToClient};
use ferris_luanti::proto::object::{ObjectProperties, PhysicsOverride};
use ferris_luanti::proto::wire::{Color, V3f, V3s16};
use ferris_luanti::reconnect::{Reconnect, ReconnectCause};
use ferris_luanti::session::{Event, MediaSource};
use ferris_luanti::world::ActiveObject;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::testing::{Fake, StubAuth};
use crate::worker::tests::{ask, event, holding, joined, login};
use crate::{Login, MemorySettings, Request, Worker, events};

type Samples = BTreeMap<String, Vec<Value>>;

fn at(x: i16, y: i16, z: i16) -> Value {
    json!({"x": x, "y": y, "z": z})
}

/// What a real client answers, with a made-up server.
fn answers(samples: &mut Samples) {
    let mut add = |name: &str, value: Value| {
        assert!(!value.is_null(), "{name}");
        samples.entry(name.into()).or_default().push(value);
    };

    let server = Fake::start();
    let worker = holding(&server);
    server.floor();
    event(&worker, |e| e.get("Moved").is_some());
    server.objects();
    event(&worker, |e| e["ObjectAdded"]["id"] == 2);
    server.detached("bag");
    event(&worker, |e| e.to_string().contains("bag"));
    ask(&worker, json!({"SetWieldIndex": {"slot": 2}})).unwrap();
    let mut read = |name: &str, request: Value| add(name, ask(&worker, request).unwrap());

    read("State", json!("State"));
    read("Player", json!("Player"));
    read("Node", json!({"Node": {"pos": at(3, 7, 3)}}));
    read(
        "NodeMetadata",
        json!({"NodeMetadata": {"pos": at(1, 7, 3)}}),
    );
    read("LoadedBlocks", json!("LoadedBlocks"));
    read("Block", json!({"Block": {"pos": at(0, 0, 0)}}));
    read("NodeNames", json!("NodeNames"));
    read("HazardAt", json!({"HazardAt": {"pos": at(3, 7, 3)}}));
    read("Objects", json!("Objects"));
    read("ObjectPosition", json!({"ObjectPosition": {"id": 1}}));
    read("Players", json!("Players"));
    let near = json!({"x": 3.0, "y": 8.0, "z": 3.0});
    read(
        "DroppedItems",
        json!({"DroppedItems": {"near": near, "radius": 2.0}}),
    );
    read(
        "Inventory",
        json!({"Inventory": {"location": "CurrentPlayer"}}),
    );
    read("DetachedInventories", json!("DetachedInventories"));
    read("Status", json!("Status"));
    read(
        "DistanceToNode",
        json!({"DistanceToNode": {"pos": at(3, 7, 3)}}),
    );
    read("InReach", json!({"InReach": {"pos": at(3, 7, 3)}}));
    read("DigParams", json!({"DigParams": {"pos": at(3, 7, 3)}}));
    // straight down, at the floor
    read("Pointed", json!({"Pointed": {"pitch": 90.0, "yaw": 0.0}}));
    let formspec = "field[note;Note;]textlist[0,0;4,4;rows;a,b]button[0,5;1,1;ok;OK]";
    read("OpenForm", json!({"OpenForm": {"formspec": formspec}}));
    let steps = json!([{"SetText": {"name": "note", "text": "x"}}, {"Press": {"button": "ok"}}]);
    read(
        "Answers",
        json!({"AnswerForm": {"formname": "f", "formspec": formspec, "steps": steps}}),
    );
    read("Departure", json!("Disconnect"));

    // memory and media
    let folder = std::env::temp_dir().join(format!("ferris-luanti-samples-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let database = folder.join("memory.db");
    let _ = std::fs::remove_file(&database);
    let server = Fake::with_media("a.png", [7; 20]);
    std::fs::write(folder.join("07".repeat(20)), b"abc").unwrap();
    let mut how = login(&server);
    how.media_cache = Some(folder.clone());
    let mut memory = MemorySettings::new(format!("sqlite:{}", database.display()), "samples");
    memory.save_changes_every = Some(0.0);
    how.memory = Some(memory);
    let worker = Worker::login_with(how, || StubAuth).unwrap();
    server.floor();
    event(&worker, |e| e.get("Moved").is_some());
    ask(&worker, json!("FlushMemory")).unwrap();
    let mut read = |name: &str, request: Value| add(name, ask(&worker, request).unwrap());
    let given = json!({"AcceptViewers": {"token": "made-up"}});
    read("AcceptViewers", given);
    read("MediaNames", json!("MediaNames"));
    read("Media", json!({"Media": {"name": "a.png"}}));
    read(
        "RememberedNode",
        json!({"RememberedNode": {"pos": at(1, 7, 3)}}),
    );
    read(
        "RememberedBlock",
        json!({"RememberedBlock": {"pos": at(0, 0, 0)}}),
    );
    let region = json!({"min": at(-1, -1, -1), "max": at(1, 1, 1)});
    read(
        "RememberedBlocks",
        json!({"RememberedBlocks": {"region": region}}),
    );
    read(
        "RememberedInventory",
        json!({"RememberedInventory": {"pos": at(1, 7, 3)}}),
    );
    read(
        "FindRememberedItems",
        json!({"FindRememberedItems": {"name": "default:dirt"}}),
    );
    drop(worker);
    let _ = std::fs::remove_dir_all(folder);

    // a command's answer and the list of commands
    let server = Fake::start();
    let worker = joined(&server);
    let run = json!({"RunCommand": {"command": "nope", "timing": {"quiet": 0.1}}});
    let reply = std::thread::scope(|scope| {
        let asking = scope.spawn(|| ask(&worker, run).unwrap());
        server.gets(0x32);
        server.says("-!- Invalid command: nope");
        asking.join().unwrap()
    });
    add("CommandReply", reply);
}

/// What the made-up server cannot bring about, built here instead.
fn built(samples: &mut Samples) {
    let mut add = |name: &str, value: Value| {
        samples.entry(name.into()).or_default().push(value);
    };
    let to_json = |value: &dyn erased::ToValue| value.to_value();

    add("State", json!({"Authenticating": "Srp"}));
    add(
        "CommandReply",
        to_json(&CommandReply {
            lines: vec!["done".into()],
            failure: Some(CommandFailure::NoPermission),
        }),
    );
    add(
        "CommandInfo",
        through::<CommandInfo>(json!({"mod_name": "*builtin*", "name": "help",
                                      "params": "[all]", "allowed": true,
                                      "description": "Get help"})),
    );
    // a player the server has told everything
    let zero = json!({"x": 0.0, "y": 0.0, "z": 0.0});
    add(
        "Player",
        through::<Player>(json!({
            "position": zero, "speed": zero, "pitch": 0.0, "yaw": 0.0, "fov": 1.5,
            "view_range": 4, "hp": 20, "breath": 10, "privileges": ["shout"],
            "wield_index": 0, "hotbar_itemcount": 8, "movement": Movement::default(),
            "on_ground": true
        })),
    );

    let cube = Aabb {
        min: V3f {
            x: -0.5,
            y: -0.5,
            z: -0.5,
        },
        max: V3f {
            x: 0.5,
            y: 0.5,
            z: 0.5,
        },
    };
    let color = Color {
        a: 255,
        r: 1,
        g: 2,
        b: 3,
    };
    let node = |node_box: NodeBox, animation: TileAnimation| {
        let mut features = ContentFeatures {
            name: "mod:node".into(),
            node_box,
            connects_to_ids: vec![3],
            ..ContentFeatures::default()
        };
        features.groups.insert("cracky".into(), 3);
        features.tiles[0].animation = animation;
        features.tiles[0].color = Some(color);
        features
    };
    let connected = ConnectedBoxes {
        fixed: vec![cube],
        ..ConnectedBoxes::default()
    };
    for (node_box, animation) in [
        (NodeBox::Regular, TileAnimation::None),
        (
            NodeBox::Fixed(vec![cube]),
            TileAnimation::VerticalFrames {
                aspect_w: 16,
                aspect_h: 16,
                length: 2.0,
            },
        ),
        (
            NodeBox::Leveled(vec![cube]),
            TileAnimation::Sheet2d {
                frames_w: 2,
                frames_h: 2,
                frame_length: 0.5,
            },
        ),
        (
            NodeBox::WallMounted {
                top: cube,
                bottom: cube,
                side: cube,
            },
            TileAnimation::None,
        ),
        (NodeBox::Connected(Box::new(connected)), TileAnimation::None),
    ] {
        add("NodeDefinition", to_json(&node(node_box, animation)));
    }
    add(
        "ItemDefinition",
        through::<ItemDefinition>(item_definition()),
    );
    add("Object", through::<ActiveObject>(object()));

    for happened in all_events() {
        let json = events::to_json(&happened, false).unwrap();
        add("Event", json);
    }
    let whole = Event::BlocksForgotten {
        blocks: vec![(V3s16::default(), MapBlock::filled(Node::new(7)))],
    };
    add("Event", events::to_json(&whole, true).unwrap());
}

/// Hand-written JSON read as the library's type and written again, so that it
/// is what the library would send.
fn through<T: DeserializeOwned + Serialize>(value: Value) -> Value {
    let read: T = serde_json::from_value(value).unwrap();
    serde_json::to_value(read).unwrap()
}

fn item_definition() -> Value {
    let sound = json!({"name": "s", "gain": 1.0, "pitch": 1.0, "fade": 0.0});
    let image = json!({"name": "i.png", "animation": "None"});
    let colour = json!({"a": 255, "r": 1, "g": 2, "b": 3});
    json!({
        "item_type": "Tool", "name": "mod:pick", "description": "A pick",
        "short_description": "Pick", "inventory_image": image, "wield_image": image,
        "inventory_overlay": image, "wield_overlay": image,
        "wield_scale": {"x": 1.0, "y": 1.0, "z": 1.0}, "stack_max": 1, "usable": false,
        "liquids_pointable": false,
        "tool_capabilities": {
            "full_punch_interval": 1.0, "max_drop_level": 1,
            "group_caps": {"cracky": {"uses": 10, "max_level": 1, "times": [[1, 4.0]]}},
            "damage_groups": {"fleshy": 4}, "punch_attack_uses": 0
        },
        "groups": {"pickaxe": 1}, "node_placement_prediction": "",
        "sound_place": sound, "sound_place_failed": sound, "sound_use": sound,
        "sound_use_air": sound, "range": 4.0, "palette_image": "", "color": colour,
        "place_param2": 1, "wallmounted_rotate_vertical": false,
        "touch_interaction": {"pointed_nothing": "User", "pointed_node": "User",
                              "pointed_object": "LongDigShortPlace"},
        "pointabilities": {"nodes": {"a:b": "Blocking"}, "node_groups": {}, "objects": {},
                           "object_groups": {}},
        "wear_bar": {"blend_linear": true, "stops": [[0.5, colour]]}
    })
}

/// An object with everything an object can have.
fn object() -> Value {
    let colour = Color {
        a: 255,
        r: 1,
        g: 2,
        b: 3,
    };
    let properties = ObjectProperties {
        textures: vec!["a.png".into()],
        colors: vec![colour],
        show_on_minimap: Some(true),
        nametag_bgcolor: Some(colour),
        nametag_font_size: Some(12),
        ..ObjectProperties::default()
    };
    let zero = json!({"x": 0.0, "y": 0.0, "z": 0.0});
    let bone = json!({"vector": zero, "absolute": false, "interpolation": 0.0});
    let animation = json!({"frame_range": {"x": 0.0, "y": 9.0}, "fps": 15.0, "blend": 0.0,
                           "looping": true, "priority": 0, "current_frame": 1.0});
    json!({
        "id": 1, "name": "other", "is_player": true, "position": zero, "velocity": zero,
        "acceleration": zero, "rotation": zero, "hp": 20, "properties": properties,
        "attachment": {"parent": 2, "bone": "Head", "position": zero, "rotation": zero,
                       "force_visible": false},
        "animations": [[{"Number": 1}, animation], [{"Name": "walk"}, animation]],
        "bones": {"Head": {"position": bone, "rotation": bone, "scale": bone}},
        "texture_modifier": "", "children": [3],
        "sprite": {"base": [0, 1], "frames": 2, "frame_length": 0.5,
                   "select_by_yaw_pitch": false},
        "armor_groups": [["fleshy", 100]], "physics_override": PhysicsOverride::default()
    })
}

fn all_events() -> Vec<Event> {
    let pos = V3s16 { x: 1, y: 2, z: 3 };
    vec![
        Event::Authenticated {
            map_seed: u64::MAX,
            send_interval: 0.5,
            sudo_auth_methods: AuthMethods(2),
        },
        Event::Denied {
            reason: DenyReason::WrongPassword,
            custom_reason: String::new(),
            reconnect: false,
        },
        Event::Denied {
            reason: DenyReason::Unknown(99),
            custom_reason: "why".into(),
            reconnect: true,
        },
        Event::Reconnecting {
            cause: ReconnectCause::TimedOut,
            attempt: 1,
            attempts: 3,
            delay: Duration::from_millis(1500),
        },
        Event::ItemDefinitions { count: 1 },
        Event::NodeDefinitions { count: 1 },
        Event::MediaAnnounced {
            count: 2,
            wanted: 1,
            remote_servers: "http://host/".into(),
        },
        Event::MediaReceived {
            name: "a.png".into(),
            sha1: [7; 20],
            size: 3,
            data: Some(vec![0, 1, 255]),
            source: MediaSource::Http,
        },
        Event::MediaRejected { name: "a".into() },
        Event::Ready,
        Event::BlockReceived { pos },
        Event::NodeChanged {
            pos,
            node: Node::new(9),
        },
        Event::DigFinishSent { pos },
        Event::ObjectAdded { id: 1 },
        Event::ObjectRemoved { id: 1 },
        Event::ObjectMoved { id: 1 },
        Event::ObjectChanged { id: 1 },
        Event::PlayerListChanged,
        Event::ShowFormspec {
            formname: "f".into(),
            formspec: "size[1,1]".into(),
        },
        Event::Died,
        Event::InventoryFormspecChanged,
        Event::NodeMetadataChanged { pos },
        Event::BlocksForgotten {
            blocks: vec![(pos, MapBlock::filled(Node::new(7)))],
        },
        Event::Moved {
            position: V3f::default(),
            pitch: 1.0,
            yaw: 90.0,
        },
        Event::InventoryChanged {
            skip_wield_anim: true,
        },
        Event::HotbarSizeChanged { slots: 8 },
        Event::DetachedInventoryChanged { name: "bag".into() },
        Event::HealthChanged {
            hp: 19,
            damage_effect: true,
        },
        Event::BreathChanged { breath: 9 },
        Event::PrivilegesChanged,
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
    ]
}

/// Serializing without naming each type.
mod erased {
    pub(super) trait ToValue {
        fn to_value(&self) -> serde_json::Value;
    }

    impl<T: serde::Serialize> ToValue for T {
        fn to_value(&self) -> serde_json::Value {
            serde_json::to_value(self).unwrap()
        }
    }
}

/// Long lists carry nothing more than their first two entries, and a block has
/// thousands.
fn shorten(value: &mut Value) {
    match value {
        Value::Array(items) => {
            if items.len() > 8 {
                items.truncate(2);
            }
            items.iter_mut().for_each(shorten);
        }
        // a hash is not a list to cut short
        Value::Object(fields) => fields
            .iter_mut()
            .filter(|(name, _)| *name != "sha1")
            .for_each(|(_, value)| shorten(value)),
        _ => {}
    }
}

/// Takes out what differs from one run and one machine to the next.
fn settle(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(settle),
        Value::Object(fields) => {
            for (name, value) in fields {
                match name.as_str() {
                    "last_seen" => *value = json!(1_700_000_000),
                    // a media file's place in the cache folder
                    "path" if value.is_string() => *value = json!("cache/0707"),
                    _ => settle(value),
                }
            }
        }
        _ => {}
    }
}

/// What there is, without the values, which change from run to run.
fn shape(value: &Value) -> Value {
    match value {
        Value::Null => json!("null"),
        Value::Bool(_) => json!("bool"),
        Value::Number(_) => json!("number"),
        Value::String(_) => json!("string"),
        Value::Array(items) => items.iter().take(1).map(shape).collect(),
        Value::Object(fields) => fields
            .iter()
            .map(|(name, value)| (name.clone(), shape(value)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
    }
}

fn shapes(samples: &Samples) -> BTreeMap<&str, Vec<Value>> {
    samples
        .iter()
        .map(|(name, values)| (name.as_str(), values.iter().map(shape).collect()))
        .collect()
}

fn file() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../go/testdata/samples.json")
}

#[test]
fn the_samples_for_go_are_up_to_date() {
    let mut samples = Samples::new();
    answers(&mut samples);
    built(&mut samples);
    // objects come in no particular order
    for list in samples.get_mut("Objects").into_iter().flatten() {
        if let Value::Array(objects) = list {
            objects.sort_by_key(|object| object["id"].as_u64());
        }
    }
    for values in samples.values_mut() {
        values.iter_mut().for_each(shorten);
        values.iter_mut().for_each(settle);
    }
    if std::env::var_os("FERRIS_LUANTI_UPDATE_SAMPLES").is_some() {
        let text = serde_json::to_string_pretty(&samples).unwrap();
        std::fs::create_dir_all(file().parent().unwrap()).unwrap();
        std::fs::write(file(), text + "\n").unwrap();
    }
    let kept = std::fs::read_to_string(file()).unwrap_or_default();
    let kept: Samples = serde_json::from_str(&kept).unwrap_or_default();
    let (kept, new) = (shapes(&kept), shapes(&samples));
    for name in kept.keys().chain(new.keys()) {
        assert_eq!(
            kept.get(name),
            new.get(name),
            "{name}: run with FERRIS_LUANTI_UPDATE_SAMPLES=1, then see that the Go tests pass"
        );
    }
}

#[test]
fn every_event_has_a_sample() {
    let source = include_str!("../../ferris-luanti-session/src/session.rs");
    let body = source.split("pub enum Event {").nth(1).unwrap();
    let body = body.split("\n}").next().unwrap();
    let named: Vec<&str> = body
        .lines()
        .filter_map(|line| line.strip_prefix("    "))
        .filter(|line| line.starts_with(|c: char| c.is_ascii_uppercase()))
        .map(|line| line.split(|c: char| !c.is_alphanumeric()).next().unwrap())
        // only a client's observer gets this one
        .filter(|name| *name != "Disconnecting")
        .collect();
    assert!(named.len() > 30, "{named:?}");
    let sampled: Vec<String> = all_events()
        .iter()
        .map(|e| match serde_json::to_value(e).unwrap() {
            Value::String(name) => name,
            Value::Object(fields) => fields.keys().next().unwrap().clone(),
            other => panic!("{other}"),
        })
        .collect();
    for name in named {
        assert!(sampled.iter().any(|s| s == name), "no sample of {name}");
    }
}

/// `go/testdata/requests.json` is what the Go package's methods send, written
/// by one of its tests.
#[test]
fn every_request_go_sends_is_understood_and_none_is_missing() {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../go/testdata/requests.json");
    let text = std::fs::read_to_string(file).unwrap();
    let sent: Vec<Value> = serde_json::from_str(&text).unwrap();
    let mut names = Vec::new();
    for request in sent {
        let read: Result<Request, _> = serde_json::from_value(request.clone());
        assert!(read.is_ok(), "{request}: {read:?}");
        names.push(match request {
            Value::String(name) => name,
            Value::Object(fields) => fields.keys().next().unwrap().clone(),
            other => panic!("{other}"),
        });
    }
    let source = include_str!("request.rs");
    let body = source.split("pub enum Request {").nth(1).unwrap();
    let body = body.split("\n}").next().unwrap();
    let variants: Vec<&str> = body
        .lines()
        .filter_map(|line| line.strip_prefix("    "))
        .filter(|line| line.starts_with(|c: char| c.is_ascii_uppercase()))
        .map(|line| line.split(|c: char| !c.is_alphanumeric()).next().unwrap())
        .collect();
    assert!(variants.len() > 60, "{variants:?}");
    for variant in variants {
        assert!(
            names.iter().any(|n| n == variant),
            "no Go method for {variant}"
        );
    }
}

/// `go/testdata/logins.json` is what the Go package sends to log in.
#[test]
fn every_login_go_sends_is_understood_and_no_setting_is_missing() {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../go/testdata/logins.json");
    let text = std::fs::read_to_string(file).unwrap();
    let sent: Vec<Value> = serde_json::from_str(&text).unwrap();
    for login in &sent {
        let read: Result<Login, _> = serde_json::from_value(login.clone());
        assert!(read.is_ok(), "{login}: {read:?}");
    }
    // one of them sets everything there is
    let has_all = |part: &str, names: Vec<String>| {
        let all = sent.iter().any(|login| {
            let at = login.pointer(part).and_then(Value::as_object);
            at.is_some_and(|at| names.iter().all(|name| at.contains_key(name)))
        });
        assert!(all, "no login sets all of {part:?}: {names:?}");
    };
    // the fields of a struct, from its source
    let fields = |source: &str, name: &str| -> Vec<String> {
        let body = source
            .split(&format!("pub struct {name} {{"))
            .nth(1)
            .unwrap();
        let body = body.split("\n}").next().unwrap();
        let fields: Vec<String> = body
            .lines()
            .filter_map(|line| line.strip_prefix("    pub "))
            .map(|line| line.split(':').next().unwrap().to_string())
            .collect();
        assert!(!fields.is_empty(), "{name}");
        fields
    };
    let login = include_str!("login.rs");
    has_all("", fields(login, "Login"));
    has_all("/memory", fields(login, "MemorySettings"));
    let keys = |value: Value| value.as_object().unwrap().keys().cloned().collect();
    let config = serde_json::to_value(Config::new("bot")).unwrap();
    has_all("/config/chat", keys(config["chat"].clone()));
    has_all("/config", keys(config));
    has_all(
        "/reconnect",
        keys(serde_json::to_value(Reconnect::new()).unwrap()),
    );
}
