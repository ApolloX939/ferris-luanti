//! Requests that only read what the session knows. They send nothing.

use ferris_luanti::client::{Client, ClientError};
use ferris_luanti::proto::content::{CONTENT_AIR, CONTENT_IGNORE, CONTENT_UNKNOWN};
use ferris_luanti::session::AuthProvider;
use ferris_luanti::world::dropped_items_near;
use serde_json::{Value, json};

use crate::worker::{Answer, json};
use crate::{Failure, Request};

/// Answers a request that changes nothing. `State` and `Player` are among
/// them.
pub(crate) fn read<A: AuthProvider>(client: &Client<A>, request: Request) -> Answer {
    let session = client.session();
    let world = session.world();
    let unreadable = |e: ferris_luanti::proto::wire::WireError| Failure::Invalid(e.to_string());
    match request {
        Request::State => json(&session.state()),
        Request::Player => json(session.player()),
        Request::Node { pos } => Ok(world.node(pos).map_or(Value::Null, |node| {
            json!({
                "name": session.node_name(node.content),
                "content": node.content,
                "param1": node.param1,
                "param2": node.param2,
            })
        })),
        Request::NodeMetadata { pos } => json(&world.metadata(pos)),
        Request::LoadedBlocks => json(&world.blocks().map(|(pos, _)| pos).collect::<Vec<_>>()),
        Request::Block { pos } => json(&world.block(pos)),
        Request::NodeNames => Ok(session.node_defs().map_or(json!([]), |defs| {
            // the built-in ones are not among those the server sends
            let built_in = [CONTENT_UNKNOWN, CONTENT_AIR, CONTENT_IGNORE];
            let built_in = built_in.map(|id| (id, defs.name_of(id).unwrap_or_default()));
            let all = built_in.into_iter().chain(defs.names());
            all.map(|(id, name)| json!({"id": id, "name": name}))
                .collect()
        })),
        Request::ItemNames => {
            let names = session.item_defs().into_iter().flat_map(|d| d.names());
            Ok(names.collect())
        }
        Request::NodeDefinition { name } => {
            let found = session.node_defs().map(|d| d.get_by_name(&name));
            json(&found.transpose().map_err(unreadable)?.flatten())
        }
        Request::ItemDefinition { name } => {
            let found = session.item_defs().map(|d| d.get(&name));
            json(&found.transpose().map_err(unreadable)?.flatten())
        }
        Request::HazardAt { pos } => json(&session.hazard_at(pos)),
        Request::Objects => json(&world.objects().collect::<Vec<_>>()),
        Request::Object { id } => json(&world.object(id)),
        Request::ObjectPosition { id } => json(&world.position_of(id)),
        Request::PlayerObject { name } => json(&world.player_object(&name)),
        Request::Players => json(world.players()),
        Request::DroppedItems { near, radius } => json(&dropped_items_near(world, near, radius)),
        Request::Inventory { location } => json(&session.inventory_at(&location)),
        Request::DetachedInventories => Ok(session.detached_inventory_names().collect()),
        Request::Status => Ok(json!({
            "server_protocol": session.server_protocol(),
            "queued_chat": session.queued_chat(),
            "hotbar_size": session.hotbar_size(),
            "wielded_item": session.wielded_item(),
            "eye_height": session.eye_height(),
            // unknown until the server has said what items there are
            "reach": session.reach().ok(),
            "attached": session.is_attached(),
            "physics_override": session.physics_override(),
            "held_keys": session.held_keys(),
        })),
        Request::InventoryFormspec => json(&session.inventory_formspec()),
        Request::FormspecPrepend => json(&session.formspec_prepend()),
        Request::DistanceToNode { pos } => json(&session.distance_to_node(pos)),
        Request::InReach { pos } => json(&session.in_reach(pos).map_err(ClientError::Dig)?),
        Request::DigParams { pos } => json(&session.dig_params(pos).map_err(ClientError::Dig)?),
        other => Err(Failure::Invalid(format!("{other:?} is not a read"))),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use serde_json::{Value, json};

    use crate::testing::Fake;
    use crate::worker::tests::{ask, event, holding, joined, standing};

    fn at(x: i16, y: i16, z: i16) -> Value {
        json!({"x": x, "y": y, "z": z})
    }

    #[test]
    fn the_world_is_read() {
        let server = Fake::start();
        let worker = standing(&server);
        let read = |request| ask(&worker, request).unwrap();

        let node = read(json!({"Node": {"pos": at(3, 7, 3)}}));
        assert_eq!(node["name"], "unknown");
        assert!(node["content"].is_u64() && node["param2"].is_u64());
        assert_eq!(read(json!({"Node": {"pos": at(300, 7, 3)}})), Value::Null);

        let chest = read(json!({"NodeMetadata": {"pos": at(1, 7, 3)}}));
        assert!(chest["fields"]["formspec"].is_array(), "{chest}");
        let plain = read(json!({"NodeMetadata": {"pos": at(3, 7, 3)}}));
        assert_eq!(plain, Value::Null);

        assert_eq!(read(json!("LoadedBlocks")), json!([at(0, 0, 0)]));
        assert!(read(json!({"Block": {"pos": at(0, 0, 0)}})).is_object());
        let away = read(json!({"Block": {"pos": at(9, 0, 0)}}));
        assert_eq!(away, Value::Null);

        // the fake server defines nothing beyond what is built in
        let names = read(json!("NodeNames"));
        let air = |n: &Value| n["name"] == "air" && n["id"].is_u64();
        assert!(names.as_array().unwrap().iter().any(air), "{names}");
        assert_eq!(read(json!("ItemNames")), json!([]));
        let none = json!({"name": "default:dirt"});
        assert_eq!(read(json!({"NodeDefinition": none.clone()})), Value::Null);
        assert_eq!(read(json!({"ItemDefinition": none})), Value::Null);
        assert_eq!(
            read(json!({"HazardAt": {"pos": at(3, 7, 3)}}))["drowning"],
            0
        );
    }

    #[test]
    fn objects_and_players_are_read() {
        let server = Fake::start();
        let worker = standing(&server);
        server.objects();
        event(&worker, |e| e["ObjectAdded"]["id"] == 2);
        let read = |request| ask(&worker, request).unwrap();

        assert_eq!(read(json!("Objects")).as_array().unwrap().len(), 2);
        assert_eq!(read(json!({"Object": {"id": 1}}))["name"], "other");
        assert_eq!(read(json!({"Object": {"id": 9}})), Value::Null);
        assert_eq!(read(json!({"ObjectPosition": {"id": 1}}))["z"], 9.0);
        assert_eq!(read(json!({"PlayerObject": {"name": "other"}}))["id"], 1);
        assert_eq!(read(json!("Players")), json!(["bot", "other"]));

        let near = json!({"x": 3.0, "y": 8.0, "z": 3.0});
        let items = read(json!({"DroppedItems": {"near": near.clone(), "radius": 2.0}}));
        assert_eq!(items[0]["name"], "default:dirt");
        assert_eq!(items[0]["count"], 3);
        let none = read(json!({"DroppedItems": {"near": near, "radius": 0.5}}));
        assert_eq!(none, json!([]));
    }

    #[test]
    fn inventories_are_read() {
        let server = Fake::start();
        let worker = holding(&server);
        server.detached("bag");
        event(&worker, |e| e.to_string().contains("bag"));
        let read = |request| ask(&worker, request).unwrap();
        let inventory = |location: Value| read(json!({"Inventory": {"location": location}}));

        let mine = inventory(json!("CurrentPlayer"));
        assert_eq!(mine["lists"][0]["name"], "main", "{mine}");
        assert!(inventory(json!({"Detached": "bag"})).is_object());
        assert_eq!(inventory(json!({"Detached": "box"})), Value::Null);
        assert_eq!(read(json!("DetachedInventories")), json!(["bag"]));
    }

    #[test]
    fn what_the_player_can_do_is_read() {
        let server = Fake::start();
        let worker = holding(&server);
        ask(&worker, json!({"SetWieldIndex": {"slot": 2}})).unwrap();
        let read = |request| ask(&worker, request).unwrap();

        let status = read(json!("Status"));
        assert_eq!(status["server_protocol"], 54);
        assert_eq!(status["wielded_item"]["name"], "default:dirt");
        assert_eq!(status["attached"], false);
        assert_eq!(status["queued_chat"], 0);
        assert!(status["hotbar_size"].is_u64());
        assert!(status["eye_height"].is_number());
        assert!(status["held_keys"].is_object());
        assert!(status.get("physics_override").is_some());
        assert!(status.get("reach").is_some());

        assert_eq!(read(json!("InventoryFormspec")), Value::Null);
        assert_eq!(read(json!("FormspecPrepend")), "");
        let near = json!({"pos": at(3, 7, 3)});
        let distance = read(json!({"DistanceToNode": near.clone()}));
        assert!(distance.as_f64().unwrap() < 3.0, "{distance}");
        assert!(read(json!({"InReach": near})).is_boolean());
        // nothing is known about the node, so nothing about digging it
        let unknown = ask(&worker, json!({"DigParams": {"pos": at(300, 0, 0)}}));
        assert_eq!(
            unknown.unwrap_err().to_json()["error"],
            json!({"Client": {"Dig": "UnknownNode"}})
        );
    }

    #[test]
    fn reads_are_answered_after_the_connection_ends() {
        let server = Fake::start();
        let worker = joined(&server);
        server.close();
        while !matches!(
            worker.next_event(std::time::Duration::from_secs(10)),
            crate::Next::Ended(_)
        ) {}
        assert_eq!(ask(&worker, json!("Players")).unwrap(), json!([]));
    }
}
