//! Pictures of what the client sees (the `screenshot` feature).
//!
//! The picture is made by the CPU from what the client holds: the map blocks,
//! objects and definitions the server has sent, and its textures and models.
//! Those files are not kept by the session, so the program says where they
//! are: from [`Event::MediaReceived`] with
//! [`Config::deliver_media`](crate::Config::deliver_media), a [`Media`]
//! collects them.
//!
//! ```no_run
//! use ferris_luanti::prelude::*;
//! use ferris_luanti::screenshot::{self, Media, Options};
//!
//! # async fn run() -> Result<(), Box<dyn std::error::Error>> {
//! let mut config = Config::new("ferris");
//! config.deliver_media = true;
//! let auth = ferris_luanti::srp::SrpLogin::new("secret");
//! let mut bot = Client::connect("127.0.0.1:30000", config, auth).await?;
//! let mut media = Media::default();
//! while let Some(event) = bot.next_event().await? {
//!     media.note(&event);
//!     // some time after `Event::Ready`, once the map has arrived
//! #   break;
//! }
//! let png = screenshot::take(&bot, &mut |name| media.get(name), &Options::default())?;
//! std::fs::write("view.png", png)?;
//! # Ok(())
//! # }
//! ```
//!
//! # What is not drawn
//!
//! Particles, the sky's sun, moon, stars and clouds, shadows and other
//! effects, the minimap, and what is being dug. The picture is of the world
//! as the client knows it: a block the server has not sent is not there.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use ferris_luanti_proto::content::{
    Aabb, ContentFeatures, LazyItemDefinitions, LazyNodeDefinitions,
};
use ferris_luanti_proto::hud::HUD_FLAG_WIELDITEM;
use ferris_luanti_proto::map::MapBlock;
use ferris_luanti_proto::nodebox;
use ferris_luanti_proto::wire::{V3f, V3s16};
use ferris_luanti_render::camera::Camera;
use ferris_luanti_render::image::{Image, Rgba};
use ferris_luanti_render::model::Playing;
use ferris_luanti_render::scene::Mesh;
pub use ferris_luanti_render::scene::{Cache, Chunks};
use ferris_luanti_render::{hud, picture, scene};

use crate::Client;
use crate::session::{AuthProvider, Event, Session};
use crate::world::ActiveObject;

/// The widest and tallest a picture may be, in pixels.
pub const MAX_SIDE: u32 = 4096;

/// Where the player is seen from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum View {
    /// Through its eyes.
    #[default]
    FirstPerson,
    /// From behind, as Luanti's third-person view has it.
    ThirdPerson,
}

/// How the world is lit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Light {
    /// As the server lights it: dark in caves and at night.
    #[default]
    Server,
    /// Everything as bright as its texture.
    Full,
}

/// What kind of picture to take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Options {
    /// Where the player is seen from.
    pub view: View,
    /// How the world is lit.
    pub light: Light,
    /// Whether what is on the player's screen is drawn too: the crosshair,
    /// hotbar, what the server has put there, chat and, in the first person,
    /// the held item.
    pub hud: bool,
    /// How many pixels across.
    pub width: u32,
    /// How many pixels down.
    pub height: u32,
}

impl Default for Options {
    /// First person, lit by the server, with the screen's parts, 960 by 600.
    fn default() -> Self {
        Self {
            view: View::FirstPerson,
            light: Light::Server,
            hud: true,
            width: 960,
            height: 600,
        }
    }
}

/// The server's media files, as they arrive.
#[derive(Debug, Clone, Default)]
pub struct Media {
    files: HashMap<String, Vec<u8>>,
}

impl Media {
    /// Keeps the file an event brings, if it brings one: see
    /// [`Config::deliver_media`](crate::Config::deliver_media).
    pub fn note(&mut self, event: &Event) {
        if let Event::MediaReceived {
            name,
            data: Some(data),
            ..
        } = event
        {
            self.files.insert(name.clone(), data.clone());
        }
    }

    /// The file of this name.
    pub fn get(&self, name: &str) -> Option<Vec<u8>> {
        self.files.get(name).cloned()
    }
}

/// Why no picture was taken.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ScreenshotError {
    /// The server has not placed the player yet.
    NotPlaced,
    /// The server's definitions have not arrived.
    NoDefinitions,
    /// A side of the picture is 0 or more than [`MAX_SIDE`].
    Size {
        /// The width asked for.
        width: u32,
        /// The height asked for.
        height: u32,
    },
}

impl fmt::Display for ScreenshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotPlaced => f.write_str("the server has not placed the player yet"),
            Self::NoDefinitions => f.write_str("the server's definitions have not arrived"),
            Self::Size { width, height } => write!(
                f,
                "{width} by {height} pixels: each side must be 1 to {MAX_SIDE}"
            ),
        }
    }
}

impl std::error::Error for ScreenshotError {}

/// What is seen of the world: what to draw, from where and under what sky.
#[derive(Debug, Clone)]
pub struct Scene {
    /// The faces and the textures they show.
    pub mesh: Mesh,
    /// Where it is seen from.
    pub camera: Camera,
    /// The color behind it all.
    pub sky: Rgba,
}

/// The world as `session` holds it at `now`, on the session's own clock: what
/// [`take`] draws before the player's screen. For drawing it by other means,
/// such as on a graphics card.
pub fn scene<A: AuthProvider>(
    session: &Session<A>,
    now: Duration,
    media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    view: View,
    light: Light,
) -> Result<Scene, ScreenshotError> {
    scene_redefined(session, now, media, view, light, &mut |_| ())
}

/// As [`scene()`], with each node drawn as `redefine` leaves its definition:
/// to hide or mark some kinds of node. Where the camera can be is still as
/// the server's definitions have it.
///
/// # Errors
///
/// [`ScreenshotError`] says why there is nothing to draw.
pub fn scene_redefined<A: AuthProvider>(
    session: &Session<A>,
    now: Duration,
    media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    view: View,
    light: Light,
    redefine: &mut dyn FnMut(&mut ContentFeatures),
) -> Result<Scene, ScreenshotError> {
    drawn(session, now, media, view, light, redefine, true, None)
}

/// As [`scene_redefined`] without what moves: only the nodes, which change
/// seldom. [`moving()`] draws the rest, as often as wanted.
///
/// # Errors
///
/// [`ScreenshotError`] says why there is nothing to draw.
pub fn still<A: AuthProvider>(
    session: &Session<A>,
    now: Duration,
    media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    view: View,
    light: Light,
) -> Result<Scene, ScreenshotError> {
    still_redefined(session, now, media, view, light, &mut |_| ())
}

/// As [`still()`], with each node drawn as `redefine` leaves its definition.
///
/// # Errors
///
/// [`ScreenshotError`] says why there is nothing to draw.
pub fn still_redefined<A: AuthProvider>(
    session: &Session<A>,
    now: Duration,
    media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    view: View,
    light: Light,
    redefine: &mut dyn FnMut(&mut ContentFeatures),
) -> Result<Scene, ScreenshotError> {
    drawn(session, now, media, view, light, redefine, false, None)
}

/// As [`still_redefined`], keeping in `kept` the faces of each map block, so
/// that the next time only those near what has changed are made again. Start
/// a new `kept` where `media` or `redefine` would give something else.
///
/// # Errors
///
/// [`ScreenshotError`] says why there is nothing to draw.
pub fn still_kept<A: AuthProvider>(
    session: &Session<A>,
    now: Duration,
    media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    view: View,
    light: Light,
    redefine: &mut dyn FnMut(&mut ContentFeatures),
    kept: &mut Chunks,
) -> Result<Scene, ScreenshotError> {
    drawn(
        session,
        now,
        media,
        view,
        light,
        redefine,
        false,
        Some(kept),
    )
}

/// Where a player is drawn from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    /// Where its feet are, in nodes.
    pub feet: V3f,
    /// How far it looks down.
    pub pitch: f32,
    /// Which way it faces.
    pub yaw: f32,
}

/// Where a picture of the world from `view` is taken from, without drawing
/// the world.
///
/// # Errors
///
/// [`ScreenshotError`] says why there is nothing to draw.
pub fn camera<A: AuthProvider>(
    session: &Session<A>,
    view: View,
) -> Result<Camera, ScreenshotError> {
    let (pose, nodes, _) = ready(session, &Shown::default())?;
    let mut definition = definitions(nodes);
    let blocks: Vec<_> = session.world().blocks().collect();
    let third = view == View::ThirdPerson;
    Ok(seen_from(session, third, pose, &blocks, &mut definition))
}

/// Where things are to be drawn, for what is not where the session has it:
/// something shown on its way from one place to the next.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shown {
    /// The session's own player.
    pub player: Option<Pose>,
    /// The place and the turn of objects, by their ids.
    pub objects: HashMap<u16, (V3f, V3f)>,
    /// The boxes of what is pointed at, which are drawn around it.
    pub outline: Vec<Aabb>,
    /// A node being dug, and how much of its dig is over, from 0 to 1.
    pub crack: Option<(V3s16, f32)>,
}

/// What moves: the players, mobs and other objects, and where the player's
/// view is from. What [`still()`] draws is the rest of the picture. `cache`
/// keeps what is read once, for as long as `media` is the same server's.
///
/// # Errors
///
/// [`ScreenshotError`] says why there is nothing to draw.
pub fn moving<A: AuthProvider>(
    session: &Session<A>,
    now: Duration,
    media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    view: View,
    light: Light,
    shown: &Shown,
    cache: &mut scene::Cache,
) -> Result<(Mesh, Camera), ScreenshotError> {
    let third = view == View::ThirdPerson;
    let (pose, nodes, item_defs) = ready(session, shown)?;
    let mut definition = definitions(nodes);
    let mut items = items(nodes, item_defs);
    let blocks: Vec<_> = session.world().blocks().collect();
    let light = lit(session, now, light);
    let camera = seen_from(session, third, pose, &blocks, &mut definition);
    let mut mesh = with_objects(session, now, third, pose, shown, |objects| {
        scene::of_objects(
            &blocks,
            objects,
            &camera,
            &mut definition,
            &mut items,
            media,
            light,
            cache,
        )
    });
    if let Some((at, done)) = shown.crack
        && let Some(node) = session.world().node(at)
        && let Some(features) = definition(node.content)
    {
        let middle = V3f {
            x: f32::from(at.x),
            y: f32::from(at.y),
            z: f32::from(at.z),
        };
        // a node connected to its neighbors cracks without its arms
        let boxes: Vec<_> = nodebox::boxes(&features.selection_box, &features, node, 0)
            .into_iter()
            .map(|b| Aabb {
                min: V3f {
                    x: b.min.x + middle.x,
                    y: b.min.y + middle.y,
                    z: b.min.z + middle.z,
                },
                max: V3f {
                    x: b.max.x + middle.x,
                    y: b.max.y + middle.y,
                    z: b.max.z + middle.z,
                },
            })
            .collect();
        scene::crack(&mut mesh, middle, &boxes, done, media);
    }
    scene::outline(&mut mesh, &shown.outline, camera.position);
    Ok((mesh, camera))
}

/// The whole of a scene, or all of it but the objects.
#[allow(clippy::too_many_arguments)]
fn drawn<A: AuthProvider>(
    session: &Session<A>,
    now: Duration,
    media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    view: View,
    light: Light,
    redefine: &mut dyn FnMut(&mut ContentFeatures),
    moves: bool,
    kept: Option<&mut Chunks>,
) -> Result<Scene, ScreenshotError> {
    let third = view == View::ThirdPerson;
    let shown = Shown::default();
    let (pose, nodes, item_defs) = ready(session, &shown)?;
    let mut definition = definitions(nodes);
    let mut items = items(nodes, item_defs);
    let blocks: Vec<_> = session.world().blocks().collect();
    let light = lit(session, now, light);
    let camera = seen_from(session, third, pose, &blocks, &mut definition);

    let mut redrawn: HashMap<u16, Option<Arc<ContentFeatures>>> = HashMap::new();
    let mut redefined = |content: u16| {
        redrawn
            .entry(content)
            .or_insert_with(|| {
                let mut node = definition(content)?;
                redefine(Arc::make_mut(&mut node));
                Some(node)
            })
            .clone()
    };
    let mut mesh_with = |objects: &[scene::Object<'_>]| {
        scene::of_world(
            &blocks,
            objects,
            &camera,
            &mut redefined,
            &mut items,
            media,
            light,
        )
    };
    let mesh = match kept {
        _ if moves => with_objects(session, now, third, pose, &shown, mesh_with),
        Some(kept) => scene::of_world_kept(kept, &blocks, &mut redefined, media, light).0,
        None => mesh_with(&[]),
    };
    Ok(Scene {
        mesh,
        camera,
        sky: light.sky(),
    })
}

/// Where the player is drawn from, and what the world is drawn with.
fn ready<'s, A: AuthProvider>(
    session: &'s Session<A>,
    shown: &Shown,
) -> Result<(Pose, &'s LazyNodeDefinitions, &'s LazyItemDefinitions), ScreenshotError> {
    let pose = shown.player.or_else(|| {
        let player = session.player();
        Some(Pose {
            feet: player.position()?,
            pitch: player.pitch(),
            yaw: player.yaw(),
        })
    });
    let Some(pose) = pose else {
        return Err(ScreenshotError::NotPlaced);
    };
    let (Some(nodes), Some(items)) = (session.node_defs(), session.item_defs()) else {
        return Err(ScreenshotError::NoDefinitions);
    };
    Ok((pose, nodes, items))
}

/// Node definitions, each read once.
fn definitions(nodes: &LazyNodeDefinitions) -> impl FnMut(u16) -> Option<Arc<ContentFeatures>> {
    let mut known: HashMap<u16, Option<Arc<ContentFeatures>>> = HashMap::new();
    move |content| {
        known
            .entry(content)
            .or_insert_with(|| nodes.get(content).ok().flatten().map(Arc::new))
            .clone()
    }
}

/// What an item's name stands for.
fn items<'a>(
    nodes: &'a LazyNodeDefinitions,
    item_defs: &'a LazyItemDefinitions,
) -> impl FnMut(&str) -> Option<scene::Item> + 'a {
    move |name| {
        let definition = item_defs.get(name).ok().flatten()?;
        let node = nodes.id_of(&definition.name);
        Some(scene::Item {
            definition: Arc::new(definition),
            node,
        })
    }
}

/// The camera of a player so placed.
fn seen_from<A: AuthProvider>(
    session: &Session<A>,
    third: bool,
    pose: Pose,
    blocks: &[(V3s16, &MapBlock)],
    definition: &mut dyn FnMut(u16) -> Option<Arc<ContentFeatures>>,
) -> Camera {
    let mut camera = Camera::at(session.camera_position_at(pose.feet, pose.yaw, third));
    (camera.pitch, camera.yaw) = (pose.pitch, pose.yaw);
    if third {
        camera = scene::behind(blocks, camera, pose.feet, definition);
    }
    camera
}

/// Gives `draw` the objects as they are to be drawn.
fn with_objects<A: AuthProvider, T>(
    session: &Session<A>,
    now: Duration,
    third: bool,
    pose: Pose,
    shown: &Shown,
    draw: impl FnOnce(&[scene::Object<'_>]) -> T,
) -> T {
    let own = |o: &ActiveObject| o.is_player && o.name == session.player_name();
    let seen: Vec<_> = session
        .world()
        .objects()
        .filter_map(|o| Some((o, o.properties.as_ref()?)))
        .collect();
    let playing: Vec<_> = seen.iter().map(|(o, _)| playing(session, now, o)).collect();
    let objects: Vec<_> = seen
        .iter()
        .zip(&playing)
        .map(|(&(o, properties), playing)| {
            // the server hears of the player's own place and look from the
            // client, so the client's are the ones that count
            let (position, rotation) = if own(o) {
                (
                    pose.feet,
                    V3f {
                        x: 0.0,
                        y: pose.yaw,
                        z: 0.0,
                    },
                )
            } else {
                shown
                    .objects
                    .get(&o.id)
                    .copied()
                    .unwrap_or((o.position, o.rotation))
            };
            scene::Object {
                position,
                velocity: o.velocity,
                rotation,
                is_player: o.is_player,
                properties,
                texture_modifier: &o.texture_modifier,
                playing,
                bones: &o.bones,
                sprite: o.sprite,
                attached: o.attachment.as_ref().and_then(|how| {
                    let parent = seen.iter().position(|(p, _)| p.id == how.parent)?;
                    Some((parent, how))
                }),
                hidden: own(o) && !third,
            }
        })
        .collect();
    draw(&objects)
}

/// How the scene is to be lit, as `render` has it.
fn lit<A: AuthProvider>(session: &Session<A>, now: Duration, light: Light) -> scene::Light {
    match light {
        Light::Full => scene::Light::Full,
        Light::Server => scene::Light::Server {
            day_night_ratio: session.day_night_ratio(now),
            lighting: *session.lighting(),
        },
    }
}

/// A picture of what the client sees now, as the bytes of a PNG file.
/// `media` gives the file of a name; what it does not give is drawn as
/// Luanti draws a missing texture.
///
/// It takes as long as drawing the loaded map does, on the calling thread.
///
/// # Errors
///
/// [`ScreenshotError`] says why there is nothing to draw.
pub fn take<A: AuthProvider>(
    client: &Client<A>,
    media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    options: &Options,
) -> Result<Vec<u8>, ScreenshotError> {
    let Options {
        view,
        light,
        hud,
        width,
        height,
    } = *options;
    if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) {
        return Err(ScreenshotError::Size { width, height });
    }
    let session = client.session();
    let now = client.elapsed();
    let Scene { mesh, camera, sky } = scene(session, now, media, view, light)?;
    let mut image = picture::take(&mesh, &camera, width, height, sky, &mut *media);
    let on_screen = Screen {
        view,
        light,
        hud,
        scale: 1.0,
    };
    screen(&mut image, session, now, media, &camera, &on_screen)?;
    Ok(image.to_png())
}

/// How [`screen`] draws what is over the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Screen {
    /// Where the player is seen from.
    pub view: View,
    /// How the world is lit, which the held item follows.
    pub light: Light,
    /// Whether the player's screen is drawn: without it only the color that
    /// being inside something gives the view.
    pub hud: bool,
    /// How much larger things are than Luanti's `hud_scaling` of 1 on a
    /// screen of 96 dots to the inch.
    pub scale: f32,
}

/// Draws over `image` what [`take`] puts over the world: the player's screen
/// as `session` holds it at `now`. `camera` is the one the world is seen
/// from, as [`scene()`] gives it. On a see-through picture, the result can be
/// laid over a world drawn by other means.
///
/// # Errors
///
/// [`ScreenshotError`] says why there is nothing to draw.
pub fn screen<A: AuthProvider>(
    image: &mut Image,
    session: &Session<A>,
    now: Duration,
    media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    camera: &Camera,
    how: &Screen,
) -> Result<(), ScreenshotError> {
    let Screen {
        view,
        light,
        hud,
        scale,
    } = *how;
    let camera = *camera;
    let third = view == View::ThirdPerson;
    let Some(feet) = session.player().position() else {
        return Err(ScreenshotError::NotPlaced);
    };
    let (Some(nodes), Some(item_defs)) = (session.node_defs(), session.item_defs()) else {
        return Err(ScreenshotError::NoDefinitions);
    };
    // each definition is read once
    let mut known: HashMap<u16, Option<Arc<ContentFeatures>>> = HashMap::new();
    let mut definition = |content: u16| {
        known
            .entry(content)
            .or_insert_with(|| nodes.get(content).ok().flatten().map(Arc::new))
            .clone()
    };
    let mut items = |name: &str| {
        let definition = item_defs.get(name).ok().flatten()?;
        let node = nodes.id_of(&definition.name);
        Some(scene::Item {
            definition: Arc::new(definition),
            node,
        })
    };
    let chat: Vec<&str> = session.hud().chat(now).collect();
    let light = lit(session, now, light);
    let blocks: Vec<_> = session.world().blocks().collect();
    // what is on the player's screen, which without the HUD is only the tint
    let on_screen = session.hud();
    let nothing = BTreeMap::new();
    let mut flags = if hud { on_screen.flags() } else { 0 };
    if third {
        flags &= !HUD_FLAG_WIELDITEM;
    }
    // as Luanti has it (`ClientMap::renderPostFx`)
    let blinding = !third && !session.noclip();
    let tint = scene::view_tint(
        &blocks,
        camera.position,
        feet,
        &mut definition,
        light,
        blinding,
    );
    let held_light = scene::held_light(&blocks, feet, &mut definition, light);
    hud::draw(
        image,
        &hud::Screen {
            scale,
            elements: if hud { on_screen.elements() } else { &nothing },
            flags,
            pointing_at_object: false,
            camera,
            position: feet,
            inventory: Some(session.inventory()),
            hotbar_slots: session.hotbar_size(),
            selected: usize::from(session.player().wield_index()),
            held_light,
            tint,
            chat: &chat,
            hotbar_image: on_screen.hotbar_image(),
            hotbar_selected_image: on_screen.hotbar_selected_image(),
        },
        &mut hud::Resources {
            definition: &mut definition,
            items: &mut items,
            media,
        },
    );
    Ok(())
}

/// The animations of an object, the one that counts most first.
fn playing<A: AuthProvider>(
    session: &Session<A>,
    now: Duration,
    object: &ActiveObject,
) -> Vec<Playing> {
    let mut tracks: Vec<_> = object.animations.iter().collect();
    tracks.sort_by_key(|(_, a)| std::cmp::Reverse(a.priority));
    tracks
        .into_iter()
        .map(|(track, a)| {
            let (one, other) = (a.frame_range.x.max(0.0), a.frame_range.y.max(0.0));
            let (low, high) = (one.min(other), one.max(other));
            Playing {
                track: track.clone(),
                frames: [low, high],
                looping: a.looping,
                start: a
                    .current_frame
                    .unwrap_or(if a.fps >= 0.0 { low } else { high }),
                gone: session
                    .animation_progress(object.id, track, now)
                    .unwrap_or(0.0),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use ferris_luanti_proto::content::{CONTENT_AIR, CONTENT_UNKNOWN};
    use ferris_luanti_proto::map::{MapBlock, Node};
    use ferris_luanti_proto::message::{AddedObject, ObjectMessage, ToClient};
    use ferris_luanti_proto::object::{
        ACTIVEOBJECT_TYPE_GENERIC, ObjectCommand, ObjectInit, ObjectProperties,
    };
    use ferris_luanti_proto::wire::V3s16;

    use super::*;
    use crate::session::Mirror;

    const NOW: Duration = Duration::ZERO;

    /// A bot at the origin, with a node in the world and a cube ahead.
    fn bot() -> Mirror {
        let init = ObjectInit {
            name: "cube".into(),
            is_player: false,
            id: 2,
            position: V3f {
                x: 0.0,
                y: 16.0,
                z: 20.0,
            },
            rotation: V3f::default(),
            hp: 1,
            messages: Vec::new(),
        };
        let properties = ObjectProperties {
            visual: "cube".into(),
            textures: vec!["red.png".into(); 6],
            ..ObjectProperties::default()
        };
        let mut block = MapBlock::filled(Node::new(CONTENT_AIR));
        block.set_node(V3s16 { x: 5, y: 5, z: 5 }, Node::new(CONTENT_UNKNOWN));
        let mut bot = Mirror::new("ada", 51, NOW).unwrap();
        for message in [
            ToClient::ItemDef {
                data: vec![0, 0, 0, 0, 0],
            },
            ToClient::NodeDef {
                data: vec![1, 0, 0, 0, 0, 0, 0],
            },
            ToClient::BlockData {
                pos: V3s16 { x: 0, y: 0, z: 0 },
                data: block.encode_network(),
            },
            ToClient::ActiveObjectRemoveAdd {
                removed: Vec::new(),
                added: vec![AddedObject {
                    id: 2,
                    kind: ACTIVEOBJECT_TYPE_GENERIC,
                    init: init.encode().unwrap(),
                }],
            },
            ToClient::ActiveObjectMessages(vec![ObjectMessage {
                id: 2,
                data: ObjectCommand::SetProperties(Box::new(properties)).encode(),
            }]),
            ToClient::MovePlayer {
                position: V3f::default(),
                pitch: 0.0,
                yaw: 0.0,
            },
        ] {
            bot.apply(message, NOW).unwrap();
        }
        bot
    }

    fn moving_in(bot: &Mirror, shown: &Shown) -> (Mesh, Camera) {
        moving(
            bot.session(),
            NOW,
            &mut |_| None,
            View::FirstPerson,
            Light::Full,
            shown,
            &mut Cache::default(),
        )
        .unwrap()
    }

    /// The middle of all the corners.
    fn middle(mesh: &Mesh) -> V3f {
        let corners: Vec<_> = mesh.faces.iter().flat_map(|f| f.corners).collect();
        let count = corners.len() as f32;
        let sum = |of: fn(V3f) -> f32| corners.iter().map(|c| of(c.position)).sum::<f32>() / count;
        V3f {
            x: sum(|p| p.x),
            y: sum(|p| p.y),
            z: sum(|p| p.z),
        }
    }

    #[test]
    fn what_is_still_and_what_moves_make_up_the_whole_view() {
        let bot = bot();
        let media = &mut |_: &str| None;
        let whole = scene(bot.session(), NOW, media, View::FirstPerson, Light::Full).unwrap();
        let still = still(bot.session(), NOW, media, View::FirstPerson, Light::Full).unwrap();
        let (moving, camera) = moving_in(&bot, &Shown::default());
        // the node's sides, and the cube's
        assert_eq!((still.mesh.faces.len(), moving.faces.len()), (6, 6));
        assert_eq!(whole.mesh.faces.len(), 12);
        assert_eq!(camera, whole.camera);
        assert_eq!(still.camera, whole.camera);
    }

    #[test]
    fn inside_a_node_nothing_is_seen_without_noclip() {
        let mut bot = bot();
        // the eye in the node
        let feet = V3f {
            x: 5.0,
            y: 3.4,
            z: 5.0,
        };
        bot.place(feet, 0.0, 0.0, 0);
        let middle = |bot: &Mirror, view| {
            let media = &mut |_: &str| None;
            let scene = scene(bot.session(), NOW, media, view, Light::Full).unwrap();
            let how = Screen {
                view,
                light: Light::Full,
                hud: false,
                scale: 1.0,
            };
            let mut image = Image::new(9, 9, [0; 4]);
            screen(&mut image, bot.session(), NOW, media, &scene.camera, &how).unwrap();
            image.pixel(4, 4).unwrap()
        };
        assert_eq!(middle(&bot, View::FirstPerson), [0, 0, 0, 255]);
        // as Luanti has it, only through one's own eyes
        assert_eq!(middle(&bot, View::ThirdPerson), [0; 4]);
        bot.set_noclip(true);
        assert_eq!(middle(&bot, View::FirstPerson), [0; 4]);
    }

    #[test]
    fn things_are_drawn_where_they_are_shown_to_be() {
        let bot = bot();
        let (there, camera) = moving_in(&bot, &Shown::default());
        let mut shown = Shown::default();
        let at = V3f {
            x: 4.0,
            y: 1.6,
            z: 2.0,
        };
        shown.objects.insert(2, (at, V3f::default()));
        shown.player = Some(Pose {
            feet: V3f {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            },
            pitch: 10.0,
            yaw: 90.0,
        });
        let (moved, from) = moving_in(&bot, &shown);
        assert_eq!((middle(&there).x, middle(&moved).x), (0.0, 4.0));
        assert_eq!((from.position.x, from.pitch, from.yaw), (1.0, 10.0, 90.0));
        assert_eq!(from.position.y, camera.position.y);
    }

    #[test]
    fn media_is_what_the_events_brought() {
        let mut media = Media::default();
        let event = |data| Event::MediaReceived {
            name: "a.png".into(),
            size: 0,
            sha1: [0; 20],
            source: crate::session::MediaSource::Server,
            data,
        };
        media.note(&event(None));
        assert_eq!(media.get("a.png"), None);
        media.note(&event(Some(vec![1, 2])));
        assert_eq!(media.get("a.png"), Some(vec![1, 2]));
    }
}
