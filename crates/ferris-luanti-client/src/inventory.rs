//! The player's inventory screen, drawn as the server's form says.

use std::sync::Arc;

use ferris_luanti::proto::formspec::{Formspec, ListLocation};
use ferris_luanti::session::{AuthProvider, Session};
use ferris_luanti_render::form::{self, Drawn};
use ferris_luanti_render::hud::Resources;
use ferris_luanti_render::scene::Item;

/// The most pixels a slot has across, at a scale of 1: about what Luanti
/// gives one on a screen of 96 dots to the inch.
const LARGEST_SLOT: f32 = 56.0;

/// The inventory screen of `session`, no wider than `width` pixels, on a
/// window with `scale` pixels to the point. `None` if the server has sent no
/// form for it, or no definitions.
pub(crate) fn draw<A: AuthProvider>(
    session: &Session<A>,
    media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    width: u32,
    scale: f32,
) -> Option<Drawn> {
    let text = session
        .inventory_formspec()
        .filter(|text| !text.is_empty())?;
    let spec = Formspec::parse_with_prepend(text, session.formspec_prepend());
    let across = spec.layout().size?.w;
    // whole pixels, so that the slots are all alike
    let slot = (width as f32 / across)
        .min(LARGEST_SLOT * scale)
        .floor()
        .max(1.0);
    let (nodes, item_defs) = (session.node_defs()?, session.item_defs()?);
    let mut definition = |content: u16| nodes.get(content).ok().flatten().map(Arc::new);
    let mut items = |name: &str| {
        let definition = item_defs.get(name).ok().flatten()?;
        let node = nodes.id_of(&definition.name);
        Some(Item {
            definition: Arc::new(definition),
            node,
        })
    };
    // on this screen, what a form calls its own is the player's
    let lists = |location: &ListLocation, name: &str| {
        let inventory = match location {
            ListLocation::Context => session.inventory(),
            ListLocation::Inventory(location) => session.inventory_at(location)?,
        };
        inventory.list(name).map(|list| list.items.as_slice())
    };
    form::draw(
        &spec,
        slot as u32,
        &lists,
        &mut Resources {
            definition: &mut definition,
            items: &mut items,
            media,
        },
    )
}
