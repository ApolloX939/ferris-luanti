//! Items as things in the world: dropped on the ground or held
//! (`wieldmesh.cpp`).

use std::sync::Arc;

use ferris_luanti_proto::content::{
    AlphaMode, ContentFeatures, DrawType, ItemDefinition, ItemImage, ItemType, ParamType2,
    TileAnimation, TileDef,
};
use ferris_luanti_proto::inventory::ItemStack;
use ferris_luanti_proto::map::Node;
use ferris_luanti_proto::wire::V3f;

use super::{Builder, CORNER_UV, Face, Frame, Texture};
use crate::canvas::Vertex;
use crate::image::Rgba;
use crate::{color, texture};

/// What an item's name stands for.
#[derive(Debug, Clone)]
pub struct Item {
    /// Its definition.
    pub definition: Arc<ItemDefinition>,
    /// The content id of the node of that name, if it is a node.
    pub node: Option<u16>,
}

/// How large a flat picture and a node are made, in tenths of a node before
/// the size of whatever shows them (`WIELD_SCALE_FACTOR_EXTRUDED` and
/// `WIELD_SCALE_FACTOR`).
const PICTURE_SIZE: f32 = 40.0;
const NODE_SIZE: f32 = 30.0;

/// The depth of a flat picture, of its width.
const THICKNESS: f32 = 0.1;

/// The fewest and most columns and rows of pixels a picture is given sides
/// for.
const PIXELS: (u32, u32) = (16, 512);

const WHITE: Rgba = [255; 4];

/// A flat piece of a picture given a thickness: its corners and where in the
/// picture each is.
type Quad = ([[f32; 3]; 4], [[f32; 2]; 4]);

/// A picture to be given a thickness.
struct Picture {
    texture: Texture,
    color: Rgba,
}

impl Picture {
    fn new(name: &str, animation: TileAnimation, color: Rgba) -> Option<Self> {
        (!name.is_empty()).then(|| Self {
            texture: Texture {
                name: name.to_string(),
                frame: Frame::of(animation),
            },
            color,
        })
    }

    fn of_tile(tile: &TileDef, color: Rgba) -> Option<Self> {
        let color = tile.color.map_or(color, |c| [c.r, c.g, c.b, c.a]);
        Self::new(&tile.name, tile.animation, color)
    }
}

/// The columns and rows of pixels to make sides for, for a picture this large
/// (`ExtrusionMeshCache::create`).
fn resolution(width: u32, height: u32) -> [u32; 2] {
    let (few, many) = PIXELS;
    if width.is_power_of_two() && height.is_power_of_two() {
        [width.max(height).clamp(few, many); 2]
    } else {
        [width, height].map(|n| n.clamp(1, many))
    }
}

/// The corners and texture coordinates of a flat picture given a thickness,
/// one unit wide and high (`createExtrusionMesh`).
fn extrusion([across, down]: [u32; 2]) -> Vec<Quad> {
    const R: f32 = 0.5;
    const D: f32 = R * THICKNESS;
    let mut quads = vec![
        (
            [[-R, R, -D], [R, R, -D], [R, -R, -D], [-R, -R, -D]],
            CORNER_UV,
        ),
        (
            [[-R, R, D], [-R, -R, D], [R, -R, D], [R, R, D]],
            [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]],
        ),
    ];
    let wide = 1.0 / across as f32;
    for i in 0..across {
        let (x0, x1) = (i as f32 * wide - R, (i + 1) as f32 * wide - R);
        let (u0, u1) = ((i as f32 + 0.1) * wide, (i as f32 + 0.9) * wide);
        quads.push((
            [[x0, -R, -D], [x0, -R, D], [x0, R, D], [x0, R, -D]],
            [[u0, 1.0], [u1, 1.0], [u1, 0.0], [u0, 0.0]],
        ));
        quads.push((
            [[x1, -R, -D], [x1, R, -D], [x1, R, D], [x1, -R, D]],
            [[u0, 1.0], [u0, 0.0], [u1, 0.0], [u1, 1.0]],
        ));
    }
    let high = 1.0 / down as f32;
    for i in 0..down {
        let (y0, y1) = (R - (i + 1) as f32 * high, R - i as f32 * high);
        let (v0, v1) = ((i as f32 + 0.1) * high, (i as f32 + 0.9) * high);
        quads.push((
            [[-R, y0, -D], [R, y0, -D], [R, y0, D], [-R, y0, D]],
            [[0.0, v0], [1.0, v0], [1.0, v1], [0.0, v1]],
        ));
        quads.push((
            [[-R, y1, -D], [-R, y1, D], [R, y1, D], [R, y1, -D]],
            [[0.0, v0], [0.0, v1], [1.0, v1], [1.0, v0]],
        ));
    }
    quads
}

/// Three numbers as a stack's metadata writes them, in brackets or not
/// (`str_to_v3f`).
fn three(text: &str) -> Option<[f32; 3]> {
    let text = text.trim();
    let inside = text
        .strip_prefix('(')
        .and_then(|t| t.strip_suffix(')'))
        .unwrap_or(text);
    let mut numbers = inside.split(',').map(|n| n.trim().parse().ok());
    let all = [numbers.next()??, numbers.next()??, numbers.next()??];
    numbers.next().is_none().then_some(all)
}

/// The color an item's pictures are tinted (`getItemstackColor`): the stack's
/// own, or its palette's, or the definition's. `palette` gives the colors of
/// a palette image by name.
pub(crate) fn tint(
    stack: &ItemStack,
    def: &ItemDefinition,
    node: Option<&ContentFeatures>,
    palette: &mut dyn FnMut(&str) -> Option<Vec<Rgba>>,
) -> Rgba {
    if let Some(color) = said(stack, "color").and_then(color::parse) {
        return color;
    }
    let name = match node {
        Some(features) if def.palette_image.is_empty() => &features.palette_name,
        _ => &def.palette_image,
    };
    let index = said(stack, "palette_index").and_then(|t| t.trim().parse::<i32>().ok());
    if let Some(index) = index
        && !name.is_empty()
        && let Some(colors) = palette(name)
    {
        return colors[index.clamp(0, 255) as usize];
    }
    [def.color.r, def.color.g, def.color.b, def.color.a]
}

/// A text a stack's metadata holds, if it is not empty.
pub(crate) fn said<'a>(stack: &'a ItemStack, key: &str) -> Option<&'a str> {
    let text = std::str::from_utf8(stack.metadata.get(key)?).ok()?;
    (!text.is_empty()).then_some(text)
}

impl Builder<'_, '_> {
    /// The faces of an item around the origin, in tenths of a node, as it is
    /// held: with its wield image where `held` and it has one
    /// (`WieldMeshSceneNode::setItem`).
    pub(super) fn item(
        &mut self,
        stack: &ItemStack,
        held: bool,
        definition: &mut impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
        items: &mut dyn FnMut(&str) -> Option<Item>,
        media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) -> Vec<Face> {
        let Some(item) = items(&stack.name) else {
            let unknown = Picture::new("unknown_item.png", TileAnimation::None, WHITE);
            return self.pictures([unknown, None], [PICTURE_SIZE; 3], media);
        };
        let def = &*item.definition;
        let node = item.node.and_then(|id| Some((id, definition(id)?)));
        let color = self.stack_color(stack, def, node.as_ref().map(|(_, f)| &**f), media);
        let scale = said(stack, "wield_scale").and_then(three).unwrap_or([
            def.wield_scale.x,
            def.wield_scale.y,
            def.wield_scale.z,
        ]);
        let size = scale.map(|s| s * PICTURE_SIZE);
        // the image the stack names, or else the definition's
        let image = |key, from: &ItemImage, color| match said(stack, key) {
            Some(name) => Picture::new(name, TileAnimation::None, color),
            None => Picture::new(&from.name, from.animation, color),
        };

        if held && let Some(wield) = image("wield_image", &def.wield_image, color) {
            let overlay = image("wield_overlay", &def.wield_overlay, WHITE);
            return self.pictures([Some(wield), overlay], size, media);
        }
        let Some((id, features)) = node.filter(|_| def.item_type == ItemType::Node) else {
            let picture = image("inventory_image", &def.inventory_image, color)
                .or_else(|| Picture::new("no_texture.png", TileAnimation::None, color));
            let overlay = image("inventory_overlay", &def.inventory_overlay, WHITE);
            return self.pictures([picture, overlay], size, media);
        };
        let tiles = [&features.tiles[0], &features.overlay_tiles[0]];
        match features.draw_type {
            DrawType::Airlike => {
                let none = Picture::new("no_texture_airlike.png", TileAnimation::None, WHITE);
                self.pictures([none, None], [PICTURE_SIZE; 3], media)
            }
            DrawType::Signlike
            | DrawType::Torchlike
            | DrawType::Raillike
            | DrawType::Plantlike
            | DrawType::FlowingLiquid => {
                let mut size = size;
                if features.draw_type == DrawType::FlowingLiquid {
                    size[2] *= 0.1;
                }
                let pictures = tiles.map(|tile| Picture::of_tile(tile, color));
                self.pictures(pictures, size, media)
            }
            DrawType::PlantlikeRooted => {
                let plant = Picture::of_tile(&features.special_tiles[0], color);
                self.pictures([plant, None], size, media)
            }
            _ => {
                let on_a_wall =
                    matches!(
                        features.param_type_2,
                        ParamType2::Wallmounted | ParamType2::ColoredWallmounted
                    ) && matches!(features.draw_type, DrawType::Nodebox | DrawType::Mesh);
                let param2 = match def.place_param2 {
                    Some(param2) if param2 != 0 => param2,
                    _ if on_a_wall => 4,
                    _ => 0,
                };
                let node = Node {
                    content: id,
                    param1: 0xff,
                    param2,
                };
                let mut faces = self.lone_node(node, Some(color), definition, media);
                let size = scale.map(|s| s * NODE_SIZE / features.visual_scale);
                for corner in faces.iter_mut().flat_map(|f| &mut f.corners) {
                    let p = corner.position;
                    corner.position = V3f {
                        x: p.x * size[0],
                        y: p.y * size[1],
                        z: p.z * size[2],
                    };
                }
                faces
            }
        }
    }

    /// The faces of an item's icon, around the origin, one node across for a
    /// node, if it is drawn as a mesh: an item with no inventory image
    /// (`createItemMesh`). The second is whether the faces are shaded by the
    /// way they point.
    pub(super) fn icon(
        &mut self,
        stack: &ItemStack,
        definition: &mut impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
        items: &mut dyn FnMut(&str) -> Option<Item>,
        media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) -> Option<(Vec<Face>, bool)> {
        let item = items(&stack.name)?;
        let def = &*item.definition;
        let image = said(stack, "inventory_image").unwrap_or(&def.inventory_image.name);
        if !image.is_empty() || def.item_type != ItemType::Node {
            return None;
        }
        let (id, features) = item.node.and_then(|id| Some((id, definition(id)?)))?;
        let color = self.stack_color(stack, def, Some(&features), media);
        let one = [1.0; 3];
        match features.draw_type {
            DrawType::Airlike => {
                let none = Picture::new("no_texture_airlike.png", TileAnimation::None, WHITE);
                Some((self.pictures([none, None], one, media), false))
            }
            DrawType::Plantlike => {
                let tiles = [&features.tiles[0], &features.overlay_tiles[0]];
                let pictures = tiles.map(|tile| Picture::of_tile(tile, color));
                Some((self.pictures(pictures, one, media), false))
            }
            DrawType::PlantlikeRooted => {
                let plant = Picture::of_tile(&features.special_tiles[0], color);
                Some((self.pictures([plant, None], one, media), false))
            }
            _ => {
                let node = Node {
                    content: id,
                    param1: 0xff,
                    param2: def.place_param2.unwrap_or(0),
                };
                let mut faces = self.lone_node(node, Some(color), definition, media);
                // a node is shown 1.2 across
                for corner in faces.iter_mut().flat_map(|f| &mut f.corners) {
                    let p = corner.position;
                    corner.position = V3f {
                        x: p.x * 1.2,
                        y: p.y * 1.2,
                        z: p.z * 1.2,
                    };
                }
                Some((faces, true))
            }
        }
    }

    /// The color of an item that its pictures are tinted
    /// (`getItemstackColor`).
    fn stack_color(
        &mut self,
        stack: &ItemStack,
        def: &ItemDefinition,
        node: Option<&ContentFeatures>,
        media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) -> Rgba {
        tint(stack, def, node, &mut |name| {
            self.palette(name, media).cloned()
        })
    }

    /// Flat pictures given a thickness, one over another, `size` large.
    fn pictures(
        &mut self,
        pictures: [Option<Picture>; 2],
        size: [f32; 3],
        media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) -> Vec<Face> {
        let mut faces = Vec::new();
        let mut shape = None;
        for picture in pictures.into_iter().flatten() {
            // the first picture's pixels give the shape of both
            let quads = shape.get_or_insert_with(|| {
                let (width, height) = texture::make(&picture.texture.name, media)
                    .map_or((PIXELS.0, PIXELS.0), |image| {
                        picture.texture.frame.size(image.width(), image.height())
                    });
                extrusion(resolution(width, height))
            });
            let quads = quads.clone();
            let color: [f32; 3] = std::array::from_fn(|c| f32::from(picture.color[c]) / 255.0);
            let texture = self.named_texture(picture.texture);
            faces.extend(quads.into_iter().map(|(corners, uv)| Face {
                corners: std::array::from_fn(|i| {
                    let [x, y, z] = std::array::from_fn(|a| corners[i][a] * size[a]);
                    Vertex {
                        position: V3f { x, y, z },
                        uv: uv[i],
                        color,
                    }
                }),
                texture,
                backface_culling: true,
                alpha: AlphaMode::Clip,
                other_diagonal: false,
            }));
        }
        faces
    }
}

#[cfg(test)]
pub(super) mod tests {
    #![allow(clippy::unwrap_used)]

    use std::collections::BTreeMap;

    use ferris_luanti_proto::content::{
        Aabb, CONTENT_AIR, ContentFeatures, DrawType, ItemImage, ItemType, NodeBox, ParamType2,
        SoundSpec, TileAnimation, TouchInteraction,
    };
    use ferris_luanti_proto::inventory::ItemStack;
    use ferris_luanti_proto::map::{MapBlock, Node};
    use ferris_luanti_proto::object::ObjectProperties;
    use ferris_luanti_proto::wire::{Color, V3f};

    use super::super::testing::{bounds, faces, near, shaped};
    use super::super::tests::{STONE, at, definition};
    use super::super::{Light, Mesh, Object, of_world};
    use super::*;
    use crate::camera::Camera;
    use crate::image::Image;

    const FLOWER: u16 = 20;
    const PLATE: u16 = 21;

    fn v(x: f32, y: f32, z: f32) -> V3f {
        V3f { x, y, z }
    }

    fn image(name: &str) -> ItemImage {
        ItemImage {
            name: name.to_string(),
            animation: TileAnimation::None,
        }
    }

    fn silent() -> SoundSpec {
        SoundSpec {
            name: String::new(),
            gain: 1.0,
            pitch: 1.0,
            fade: 0.0,
        }
    }

    fn plain(name: &str, item_type: ItemType) -> ItemDefinition {
        ItemDefinition {
            item_type,
            name: name.to_string(),
            description: String::new(),
            short_description: String::new(),
            inventory_image: image(""),
            wield_image: image(""),
            inventory_overlay: image(""),
            wield_overlay: image(""),
            wield_scale: v(1.0, 1.0, 1.0),
            stack_max: 99,
            usable: false,
            liquids_pointable: false,
            tool_capabilities: None,
            groups: BTreeMap::new(),
            node_placement_prediction: String::new(),
            sound_place: silent(),
            sound_place_failed: silent(),
            sound_use: silent(),
            sound_use_air: silent(),
            range: -1.0,
            palette_image: String::new(),
            color: Color {
                a: 255,
                r: 255,
                g: 255,
                b: 255,
            },
            place_param2: None,
            wallmounted_rotate_vertical: false,
            touch_interaction: TouchInteraction::default(),
            pointabilities: None,
            wear_bar: None,
        }
    }

    pub(in super::super) fn items(name: &str) -> Option<Item> {
        let (definition, node) = match name {
            "stick" => {
                let mut stick = plain(name, ItemType::Craft);
                stick.inventory_image = image("stick.png");
                (stick, None)
            }
            "sword" => {
                let mut sword = plain(name, ItemType::Tool);
                sword.inventory_image = image("sword.png");
                sword.wield_image = image("held.png");
                sword.wield_overlay = image("shine.png");
                sword.wield_scale = v(2.0, 1.0, 1.0);
                (sword, None)
            }
            "film" => {
                let mut film = plain(name, ItemType::Craft);
                film.inventory_image = ItemImage {
                    name: "film.png".to_string(),
                    animation: TileAnimation::VerticalFrames {
                        aspect_w: 1,
                        aspect_h: 1,
                        length: 1.0,
                    },
                };
                (film, None)
            }
            "stone" => (plain(name, ItemType::Node), Some(STONE)),
            "flower" => (plain(name, ItemType::Node), Some(FLOWER)),
            "plate" => (plain(name, ItemType::Node), Some(PLATE)),
            _ => return None,
        };
        Some(Item {
            definition: Arc::new(definition),
            node,
        })
    }

    pub(in super::super) fn nodes(content: u16) -> Option<Arc<ContentFeatures>> {
        match content {
            CONTENT_AIR => Some(Arc::new(ContentFeatures::air())),
            FLOWER => Some(Arc::new(shaped("flower", DrawType::Plantlike, |f| {
                f.overlay_tiles[0].name = "dew.png".to_string();
            }))),
            // a wallmounted plate lies flat on the floor and thin on a wall
            PLATE => Some(Arc::new(shaped("plate", DrawType::Nodebox, |f| {
                f.param_type_2 = ParamType2::Wallmounted;
                let flat = |min: [f32; 3], max: [f32; 3]| Aabb {
                    min: v(min[0], min[1], min[2]),
                    max: v(max[0], max[1], max[2]),
                };
                let floor = flat([-0.5, -0.5, -0.5], [0.5, -0.4, 0.5]);
                f.node_box = NodeBox::WallMounted {
                    top: floor,
                    bottom: floor,
                    side: flat([-0.5, -0.5, -0.5], [-0.3, 0.5, 0.5]),
                };
            }))),
            _ => definition(content),
        }
    }

    /// A square picture 16 pixels wide, for any name.
    pub(in super::super) fn media(name: &str) -> Option<Vec<u8>> {
        // except a strip of four, as an animation has
        let height = if name == "film.png" { 64 } else { 16 };
        Some(Image::new(16, height, [255; 4]).to_png())
    }

    fn dropped(visual: &str, item: &str, size: f32) -> ObjectProperties {
        ObjectProperties {
            visual: visual.into(),
            wield_item: item.into(),
            visual_size: v(size, size, size),
            ..ObjectProperties::default()
        }
    }

    fn draw(properties: &ObjectProperties) -> Mesh {
        let block = MapBlock::filled(Node::new(CONTENT_AIR));
        let bones = BTreeMap::new();
        let object = Object {
            position: v(0.0, 0.0, 0.0),
            velocity: V3f::default(),
            rotation: V3f::default(),
            is_player: false,
            properties,
            texture_modifier: "^[brighten",
            playing: &[],
            bones: &bones,
            sprite: None,
            attached: None,
            hidden: false,
        };
        of_world(
            &[(at(0, 0, 0), &block)],
            &[object],
            &Camera::at(v(0.0, 0.0, -5.0)),
            nodes,
            &mut items,
            &mut media,
            Light::Full,
        )
    }

    /// The least and greatest of each coordinate of the faces showing a
    /// texture are these either way from the middle.
    fn reaches(mesh: &Mesh, texture: &str, [x, y, z]: [f32; 3]) {
        let (low, high) = bounds(mesh, texture);
        assert!(
            near(low, [-x, -y, -z]) && near(high, [x, y, z]),
            "{texture}: {low:?} {high:?}"
        );
    }

    #[test]
    fn a_dropped_item_is_its_picture_given_a_thickness() {
        let mesh = draw(&dropped("wielditem", "stick 5", 0.25));
        reaches(&mesh, "stick.png", [0.25, 0.25, 0.025]);
        // a front, a back, and two sides for each column and row of pixels
        assert_eq!(mesh.faces.len(), 2 + 4 * 16);
        // the object's texture modifier is not for items
        assert_eq!(mesh.textures[0].name, "stick.png");
        assert!(mesh.faces[0].backface_culling);
        // the front is seen from -z with the picture the right way round
        let front = &mesh.faces[0];
        assert_eq!(front.corners[0].uv, [0.0, 0.0]);
        let top_left = front.corners[0].position;
        assert!(top_left.x < 0.0 && top_left.y > 0.0 && top_left.z < 0.0);
    }

    #[test]
    fn an_animated_picture_is_shown_by_its_first_frame() {
        let mesh = draw(&dropped("wielditem", "film", 0.25));
        // a frame is 16 pixels high, not the 64 of the strip
        assert_eq!(mesh.faces.len(), 2 + 4 * 16);
        assert_eq!(mesh.textures[0].frame, Frame::Tall(1, 1));
    }

    #[test]
    fn only_a_held_item_object_shows_the_wield_image() {
        let held = draw(&dropped("wielditem", "sword", 0.25));
        reaches(&held, "held.png", [0.5, 0.25, 0.025]);
        reaches(&held, "shine.png", [0.5, 0.25, 0.025]);
        assert_eq!(faces(&held, "sword.png").count(), 0);
        let icon = draw(&dropped("item", "sword", 0.25));
        reaches(&icon, "sword.png", [0.5, 0.25, 0.025]);
        assert_eq!(faces(&icon, "held.png").count(), 0);
    }

    #[test]
    fn a_node_item_is_a_small_node() {
        let mesh = draw(&dropped("wielditem", "stone", 0.5));
        reaches(&mesh, "stone_", [0.375; 3]);
        assert_eq!(mesh.faces.len(), 6);
    }

    #[test]
    fn a_node_that_is_flat_is_its_tile_given_a_thickness() {
        let mesh = draw(&dropped("wielditem", "flower", 0.25));
        reaches(&mesh, "flower_top", [0.25, 0.25, 0.025]);
        reaches(&mesh, "dew.png", [0.25, 0.25, 0.025]);
    }

    #[test]
    fn a_wallmounted_item_is_shown_as_if_on_a_wall() {
        let mesh = draw(&dropped("wielditem", "plate", 1.0));
        let (low, high) = bounds(&mesh, "plate_");
        // param2 4 puts it on the wall toward +z, not on the floor
        assert!(
            near(low, [-0.75, -0.75, 0.45]) && near(high, [0.75, 0.75, 0.75]),
            "{low:?} {high:?}"
        );
    }

    #[test]
    fn what_the_stack_says_of_itself_comes_first() {
        let mut stack = ItemStack::new("sword", 1);
        for (key, value) in [
            ("wield_image", "gold.png"),
            ("wield_overlay", "rust.png"),
            ("wield_scale", "(1,1,1)"),
            ("color", "#ff0000"),
        ] {
            stack.metadata.insert(key.to_string(), value.into());
        }
        let text = String::from_utf8(stack.to_item_string()).unwrap();
        let mesh = draw(&dropped("wielditem", &text, 0.25));
        reaches(&mesh, "gold.png", [0.25, 0.25, 0.025]);
        // the color is the picture's, not the overlay's
        let color = |name| faces(&mesh, name).next().unwrap().corners[0].color;
        assert_eq!(color("gold.png")[1], 0.0);
        assert!(color("rust.png")[1] > 0.0);
    }

    #[test]
    fn an_item_may_be_named_by_the_first_texture() {
        let mut properties = dropped("wielditem", "", 0.25);
        properties.textures = vec!["stick".into()];
        reaches(&draw(&properties), "stick.png", [0.25, 0.25, 0.025]);
    }

    /// The mesh of an item's icon.
    fn icon(item: &str) -> Mesh {
        let stack = ItemStack::new(item, 1);
        super::super::of_item_icon(&stack, nodes, &mut items, &mut media)
    }

    #[test]
    fn a_node_icon_is_a_cube_seen_from_above_and_a_corner() {
        let mesh = icon("stone");
        assert_eq!(mesh.faces.len(), 6);
        // a cube 1.2 across turned 45 degrees about the vertical, then tipped
        // 30 degrees: its corners reach 0.6 * 1.414 across and 0.944 up
        let (low, high) = bounds(&mesh, "stone_");
        assert!(near(high, [0.8485, 0.9439, high[2]]), "{high:?}");
        assert!(near(low, [-0.8485, -0.9439, low[2]]), "{low:?}");
    }

    #[test]
    fn the_faces_of_an_icon_are_shaded_by_their_new_directions() {
        let mesh = icon("stone");
        let shade = |name| faces(&mesh, name).next().unwrap().corners[0].color[0];
        assert!((shade("stone_top") - 1.0).abs() < 0.001);
        assert!(
            (shade("stone_north") - 0.8017).abs() < 0.001,
            "{}",
            shade("stone_north")
        );
        assert!(
            (shade("stone_west") - 0.6225).abs() < 0.001,
            "{}",
            shade("stone_west")
        );
    }

    #[test]
    fn an_item_with_a_picture_has_no_icon_mesh() {
        // its inventory image is drawn flat instead
        assert!(icon("stick").faces.is_empty());
        assert!(icon("nothing:here").faces.is_empty());
    }

    #[test]
    fn a_flat_node_icon_is_its_picture_given_a_thickness() {
        let mesh = icon("flower");
        assert!(faces(&mesh, "flower_top").count() > 2);
        assert_eq!(
            faces(&mesh, "dew.png").count(),
            faces(&mesh, "flower_top").count()
        );
    }

    #[test]
    fn an_item_without_a_definition_is_drawn_as_unknown() {
        let mesh = draw(&dropped("wielditem", "nothing:here", 0.25));
        reaches(&mesh, "unknown_item.png", [0.25, 0.25, 0.025]);
    }
}
