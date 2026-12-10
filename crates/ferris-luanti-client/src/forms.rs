//! The forms drawn in the window: the player's inventory screen in its tab,
//! and what the bot has open over the view.

use std::sync::Arc;

use ferris_luanti::proto::formspec::{Formspec, ListLocation};
use ferris_luanti::proto::wire::V3s16;
use ferris_luanti::session::{AuthProvider, Session};
use ferris_luanti::viewer::link::Menu;
use ferris_luanti_render::form::{self, Drawn};
use ferris_luanti_render::hud::Resources;
use ferris_luanti_render::scene::Item;

/// The most pixels a slot has across, at a scale of 1: about what Luanti
/// gives one on a screen of 96 dots to the inch.
const LARGEST_SLOT: f32 = 56.0;

/// How much of the view a form over it may take up.
const OF_THE_VIEW: f32 = 0.9;

type Media<'a> = dyn FnMut(&str) -> Option<Vec<u8>> + 'a;

/// The inventory screen of `session`, no wider than `width` pixels, on a
/// window with `scale` pixels to the point. `None` if the server has sent no
/// form for it, or no definitions.
pub(crate) fn inventory<A: AuthProvider>(
    session: &Session<A>,
    media: &mut Media<'_>,
    width: u32,
    scale: f32,
) -> Option<Drawn> {
    let text = session
        .inventory_formspec()
        .filter(|text| !text.is_empty())?;
    let spec = Formspec::parse_with_prepend(text, session.formspec_prepend());
    // on this screen, what a form calls its own is the player's
    let room = [width as f32, f32::INFINITY];
    draw(session, media, &spec, None, room, scale)
}

/// The form `menu` stands for, to lie over a view of `size` pixels. `None`
/// if there is nothing to draw it from.
pub(crate) fn popup<A: AuthProvider>(
    session: &Session<A>,
    media: &mut Media<'_>,
    menu: &Menu,
    size: [u32; 2],
    scale: f32,
) -> Option<Drawn> {
    let room = size.map(|side| side as f32 * OF_THE_VIEW);
    match menu {
        Menu::Server { formspec, .. } => {
            let spec = Formspec::parse_with_prepend(formspec, session.formspec_prepend());
            draw(session, media, &spec, None, room, scale)
        }
        &Menu::Node {
            position: [x, y, z],
        } => {
            let pos = V3s16 { x, y, z };
            let form = session.node_formspec(pos)?;
            draw(session, media, form.formspec(), Some(pos), room, scale)
        }
    }
}

/// `spec` as large as fits in `room`. `node` is the node it is of, whose
/// lists a form calls its own; without one, those are the player's.
fn draw<A: AuthProvider>(
    session: &Session<A>,
    media: &mut Media<'_>,
    spec: &Formspec,
    node: Option<V3s16>,
    [width, height]: [f32; 2],
    scale: f32,
) -> Option<Drawn> {
    let units = form::size(spec)?;
    // whole pixels, so that the slots are all alike
    let slot = (width / units.w)
        .min(height / units.h)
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
    let lists = |location: &ListLocation, name: &str| {
        let inventory = match location {
            ListLocation::Context => match node {
                Some(pos) => &session.world().metadata(pos)?.inventory,
                None => session.inventory(),
            },
            ListLocation::Inventory(location) => session.inventory_at(location)?,
        };
        inventory.list(name).map(|list| list.items.as_slice())
    };
    form::draw(
        spec,
        slot as u32,
        &lists,
        &mut Resources {
            definition: &mut definition,
            items: &mut items,
            media,
        },
    )
}
