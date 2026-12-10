//! The forms drawn in the window: the player's inventory screen in its tab,
//! and what the bot has open over the view.

use std::sync::Arc;

use ferris_luanti::proto::formspec::{Formspec, ListLocation};
use ferris_luanti::proto::inventory::InventoryList;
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

/// The lists an ender or void chest keeps a player's things in, and how many
/// slots are in a row: Mineclonia's and `void_chest`'s.
const CHESTS: [(&str, usize); 2] = [("enderchest", 9), ("void_chest:void_chest", 8)];

/// Where the armor of a game is kept.
enum Armor<'a> {
    /// In a detached inventory of the player's name, as `3d_armor` has it.
    Detached(String, &'a InventoryList),
    /// In a list of the player's, whose first slot is not worn, as Mineclonia
    /// has it.
    Own(&'a InventoryList),
}

fn worn<A: AuthProvider>(session: &Session<A>) -> Option<Armor<'_>> {
    let name = format!("{}_armor", session.player_name());
    let detached = session
        .detached_inventory(&name)
        .and_then(|inventory| inventory.list("armor"));
    match detached {
        Some(list) => Some(Armor::Detached(name, list)),
        None => session.inventory().list("armor").map(Armor::Own),
    }
}

/// Whether the game has armor.
pub(crate) fn has_armor<A: AuthProvider>(session: &Session<A>) -> bool {
    worn(session).is_some()
}

/// Whether there is an ender or void chest.
pub(crate) fn has_ender_chest<A: AuthProvider>(session: &Session<A>) -> bool {
    CHESTS
        .iter()
        .any(|(name, _)| session.inventory().list(name).is_some())
}

/// The armor worn: the player's model in it, and the slots beside.
pub(crate) fn armor<A: AuthProvider>(
    session: &Session<A>,
    media: &mut Media<'_>,
    width: u32,
    scale: f32,
) -> Option<Drawn> {
    // where the slots are, in the form beside the model
    let slots = match worn(session)? {
        Armor::Detached(name, list) => {
            let rows = list.items.len().div_ceil(2);
            format!("list[detached:{};armor;3,0.25;2,{rows};]", escaped(&name))
        }
        Armor::Own(list) => {
            let worn = list.items.len().saturating_sub(1);
            format!("list[current_player;armor;3.625,0.25;1,{worn};1]")
        }
    };
    let own = session
        .world()
        .objects()
        .find(|object| object.is_player && object.name == session.player_name())
        .and_then(|object| object.properties.as_ref())
        .filter(|properties| properties.visual == "mesh");
    let model = own.map_or_else(String::new, |properties| {
        let textures: Vec<_> = properties.textures.iter().map(|t| escaped(t)).collect();
        format!(
            "model[0,0.25;2.75,4.75;worn;{};{};0,180;false;false]",
            escaped(&properties.mesh),
            textures.join(",")
        )
    });
    // 5.25 high holds four slots under one another
    let text = format!("formspec_version[4]size[5.5,5.25]{model}{slots}");
    let room = [width as f32, f32::INFINITY];
    draw(session, media, &Formspec::parse(&text), None, room, scale)
}

/// What is in the ender or void chest.
pub(crate) fn ender<A: AuthProvider>(
    session: &Session<A>,
    media: &mut Media<'_>,
    width: u32,
    scale: f32,
) -> Option<Drawn> {
    let (name, across, list) = CHESTS
        .iter()
        .find_map(|&(name, across)| Some((name, across, session.inventory().list(name)?)))?;
    let rows = list.items.len().div_ceil(across).max(1);
    // slots a quarter apart, with as much around them
    let side = |slots: usize| slots as f32 * 1.25 + 0.25;
    let text = format!(
        "formspec_version[4]size[{},{}]list[current_player;{};0.25,0.25;{across},{rows};]",
        side(across),
        side(rows),
        escaped(name),
    );
    let room = [width as f32, f32::INFINITY];
    draw(session, media, &Formspec::parse(&text), None, room, scale)
}

/// `text` as it is written inside a formspec.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '\\' | '[' | ']' | ';' | ',') {
            out.push('\\');
        }
        out.push(c);
    }
    out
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
