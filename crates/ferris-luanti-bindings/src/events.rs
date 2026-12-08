//! What an event is in JSON.

use ferris_luanti::Event;
use serde_json::{Value, json};

/// An event as the bindings give it: the library's own JSON, except that
/// forgotten map blocks are only named unless `block_contents` asks for them.
/// `None` for what is no event to a program.
pub(crate) fn to_json(event: &Event, block_contents: bool) -> Option<Value> {
    match event {
        // only a client's observer gets this one
        Event::Disconnecting => None,
        Event::BlocksForgotten { blocks } if !block_contents => {
            let positions: Vec<_> = blocks.iter().map(|(pos, _)| pos).collect();
            Some(json!({"BlocksForgotten": {"positions": positions}}))
        }
        other => serde_json::to_value(other).ok(),
    }
}

#[cfg(test)]
mod tests {
    use ferris_luanti::Event;
    use ferris_luanti::proto::map::{MapBlock, Node};
    use ferris_luanti::proto::wire::V3s16;
    use serde_json::json;

    use super::*;

    fn forgotten() -> Event {
        Event::BlocksForgotten {
            blocks: vec![(V3s16 { x: 1, y: 2, z: 3 }, MapBlock::filled(Node::new(7)))],
        }
    }

    #[test]
    fn forgotten_blocks_are_only_named_unless_asked_for() {
        assert_eq!(
            to_json(&forgotten(), false),
            Some(json!({"BlocksForgotten": {"positions": [{"x": 1, "y": 2, "z": 3}]}}))
        );
        let whole = to_json(&forgotten(), true);
        assert_eq!(whole, serde_json::to_value(forgotten()).ok());
    }

    #[test]
    fn what_only_the_client_is_told_is_not_an_event() {
        assert_eq!(to_json(&Event::Disconnecting, false), None);
    }
}
