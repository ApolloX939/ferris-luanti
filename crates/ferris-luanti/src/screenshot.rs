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

use ferris_luanti_proto::content::ContentFeatures;
use ferris_luanti_proto::hud::HUD_FLAG_WIELDITEM;
use ferris_luanti_proto::wire::V3f;
use ferris_luanti_render::camera::Camera;
use ferris_luanti_render::image::{Image, Rgba};
use ferris_luanti_render::model::Playing;
use ferris_luanti_render::scene::Mesh;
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
    let third = view == View::ThirdPerson;
    let (Some(feet), Some(eye)) = (session.player().position(), session.camera_position(third))
    else {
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

    let blocks: Vec<_> = session.world().blocks().collect();
    let light = lit(session, now, light);
    let mut camera = Camera::at(eye);
    (camera.pitch, camera.yaw) = (session.player().pitch(), session.player().yaw());
    if third {
        camera = scene::behind(&blocks, camera, feet, &mut definition);
    }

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
                let yaw = session.player().yaw();
                (
                    feet,
                    V3f {
                        x: 0.0,
                        y: yaw,
                        z: 0.0,
                    },
                )
            } else {
                (o.position, o.rotation)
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

    let mut drawn: HashMap<u16, Option<Arc<ContentFeatures>>> = HashMap::new();
    let mut redefined = |content: u16| {
        drawn
            .entry(content)
            .or_insert_with(|| {
                let mut node = definition(content)?;
                redefine(Arc::make_mut(&mut node));
                Some(node)
            })
            .clone()
    };

    let mesh = scene::of_world(
        &blocks,
        &objects,
        &camera,
        &mut redefined,
        &mut items,
        media,
        light,
    );
    Ok(Scene {
        mesh,
        camera,
        sky: light.sky(),
    })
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
    let tint = scene::view_tint(&blocks, camera.position, feet, &mut definition, light);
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
    use super::*;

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
