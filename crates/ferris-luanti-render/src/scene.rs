//! The faces there are to draw, worked out from map blocks.

use std::collections::HashMap;
use std::sync::Arc;

use ferris_luanti_proto::content::{
    AlphaMode, CONTENT_AIR, CONTENT_IGNORE, ContentFeatures, DrawType, TileAnimation, TileDef,
};
use ferris_luanti_proto::map::{MapBlock, Node};
use ferris_luanti_proto::nodebox::face_dir;
use ferris_luanti_proto::wire::{V3f, V3s16};

mod behind;
mod crack;
mod flat;
mod held;
mod item;
mod kept;
mod light;
mod liquid;
mod mesh;
mod objects;
mod outline;
mod shapes;
#[cfg(test)]
mod testing;
mod tint;

use ferris_luanti_proto::inventory::ItemStack;

use crate::camera::Camera;
use crate::canvas::Vertex;
use crate::image::Rgba;
use crate::texture;
pub use behind::behind;
pub use crack::crack;
pub use held::{held_light, of_held_item};
pub use item::Item;
pub(crate) use item::{said, tint};
pub use kept::{Chunks, of_world_kept};
pub use light::Light;
use light::{Lighter, Lit};
pub use objects::Object;
pub use outline::outline;
pub use tint::view_tint;

/// A flat four-cornered piece of the world.
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    /// The corners, clockwise from the texture's top left as seen from the
    /// front.
    pub corners: [Vertex; 4],
    /// Which of [`Mesh::textures`] it shows.
    pub texture: usize,
    /// Whether it cannot be seen from behind.
    pub backface_culling: bool,
    /// What the texture's alpha means.
    pub alpha: AlphaMode,
    /// Whether it is drawn as two triangles split from the second corner to
    /// the fourth rather than from the first to the third, which keeps
    /// shading even.
    pub other_diagonal: bool,
}

/// A texture a face shows: the first picture of an animated one.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Texture {
    /// The texture's name, as the node definition has it.
    pub name: String,
    /// Which part of the picture is the first frame.
    pub frame: Frame,
}

/// How much of a picture one frame of its animation is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Frame {
    /// All of it: no animation.
    Whole,
    /// The top of it, of this width to height.
    Tall(u16, u16),
    /// The top left of this many frames across and down.
    Sheet(u8, u8),
}

impl Frame {
    /// The first frame of a picture animated this way.
    fn of(animation: TileAnimation) -> Self {
        match animation {
            TileAnimation::None => Self::Whole,
            TileAnimation::VerticalFrames {
                aspect_w, aspect_h, ..
            } => Self::Tall(aspect_w, aspect_h),
            TileAnimation::Sheet2d {
                frames_w, frames_h, ..
            } => Self::Sheet(frames_w, frames_h),
        }
    }

    /// The width and height of this frame of a picture so large.
    fn size(self, width: u32, height: u32) -> (u32, u32) {
        match self {
            Self::Whole => (width, height),
            Self::Tall(w, h) => {
                let frame = u64::from(width) * u64::from(h) / u64::from(w.max(1));
                (width, frame.clamp(1, u64::from(height.max(1))) as u32)
            }
            Self::Sheet(w, h) => (
                (width / u32::from(w.max(1))).max(1),
                (height / u32::from(h.max(1))).max(1),
            ),
        }
    }
}

/// Faces and the textures they show.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mesh {
    /// The textures.
    pub textures: Vec<Texture>,
    /// The faces.
    pub faces: Vec<Face>,
}

/// The six sides of a node in the order of its tiles: +y, -y, +x, -x, +z, -z.
/// For each, where the neighbor is, and the corners as half steps from the
/// node's middle, clockwise from the texture's top left (`setupCuboidVertices`
/// in Luanti's `content_mapblock.cpp`).
const SIDES: [([i8; 3], [[i8; 3]; 4]); 6] = [
    ([0, 1, 0], [[-1, 1, 1], [1, 1, 1], [1, 1, -1], [-1, 1, -1]]),
    (
        [0, -1, 0],
        [[-1, -1, -1], [1, -1, -1], [1, -1, 1], [-1, -1, 1]],
    ),
    ([1, 0, 0], [[1, 1, -1], [1, 1, 1], [1, -1, 1], [1, -1, -1]]),
    (
        [-1, 0, 0],
        [[-1, 1, 1], [-1, 1, -1], [-1, -1, -1], [-1, -1, 1]],
    ),
    ([0, 0, 1], [[1, 1, 1], [-1, 1, 1], [-1, -1, 1], [1, -1, 1]]),
    (
        [0, 0, -1],
        [[-1, 1, -1], [1, 1, -1], [1, -1, -1], [-1, -1, -1]],
    ),
];

/// Where in its texture each of a side's corners is.
const CORNER_UV: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

/// For each of the 24 values of facedir, which tile each side shows and how
/// many quarter turns its texture is given, in the order of [`SIDES`]
/// (`dir_to_tile` in Luanti's `mapblock_mesh.cpp`).
const FACEDIRS: [[(usize, u8); 6]; 24] = [
    // turned about +y
    [(0, 0), (1, 0), (2, 0), (3, 0), (4, 0), (5, 0)],
    [(0, 3), (1, 1), (4, 0), (5, 0), (3, 0), (2, 0)],
    [(0, 2), (1, 2), (3, 0), (2, 0), (5, 0), (4, 0)],
    [(0, 1), (1, 3), (5, 0), (4, 0), (2, 0), (3, 0)],
    // about +z
    [(5, 0), (4, 2), (2, 3), (3, 1), (0, 2), (1, 0)],
    [(2, 0), (3, 2), (4, 3), (5, 1), (0, 1), (1, 1)],
    [(4, 0), (5, 2), (3, 3), (2, 1), (0, 0), (1, 2)],
    [(3, 0), (2, 2), (5, 3), (4, 1), (0, 3), (1, 3)],
    // about -z
    [(4, 2), (5, 0), (2, 1), (3, 3), (1, 2), (0, 0)],
    [(3, 2), (2, 0), (4, 1), (5, 3), (1, 3), (0, 3)],
    [(5, 2), (4, 0), (3, 1), (2, 3), (1, 0), (0, 2)],
    [(2, 2), (3, 0), (5, 1), (4, 3), (1, 1), (0, 1)],
    // about +x
    [(3, 3), (2, 3), (0, 3), (1, 3), (4, 1), (5, 3)],
    [(5, 3), (4, 3), (0, 2), (1, 0), (3, 1), (2, 3)],
    [(2, 3), (3, 3), (0, 1), (1, 1), (5, 1), (4, 3)],
    [(4, 3), (5, 3), (0, 0), (1, 2), (2, 1), (3, 3)],
    // about -x
    [(2, 1), (3, 1), (1, 1), (0, 1), (4, 3), (5, 1)],
    [(4, 1), (5, 1), (1, 2), (0, 0), (3, 3), (2, 1)],
    [(3, 1), (2, 1), (1, 3), (0, 3), (5, 3), (4, 1)],
    [(5, 1), (4, 1), (1, 0), (0, 2), (2, 3), (3, 1)],
    // about -y
    [(1, 2), (0, 2), (3, 2), (2, 2), (4, 2), (5, 2)],
    [(1, 3), (0, 1), (5, 2), (4, 2), (3, 2), (2, 2)],
    [(1, 0), (0, 0), (2, 2), (3, 2), (5, 2), (4, 2)],
    [(1, 1), (0, 3), (4, 2), (5, 2), (2, 2), (3, 2)],
];

/// A texture coordinate given quarter turns (`setupCuboidVertices`).
fn turned([u, v]: [f32; 2], quarters: u8) -> [f32; 2] {
    match quarters {
        1 => [1.0 - v, u],
        2 => [1.0 - u, 1.0 - v],
        3 => [v, 1.0 - u],
        _ => [u, v],
    }
}

/// The 256 colors of a palette image, which is stretched over them
/// (`TextureSource::getPalette`).
pub(crate) fn palette(
    name: &str,
    media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
) -> Option<Vec<Rgba>> {
    let image = texture::make(name, media)?;
    let count = (u64::from(image.width()) * u64::from(image.height())).min(256) as u32;
    let step = 256 / count.max(1);
    let mut colors: Vec<Rgba> = (0..count)
        .filter_map(|i| image.pixel(i % image.width(), i / image.width()))
        .flat_map(|color| std::iter::repeat_n(color, step as usize))
        .collect();
    colors.resize(256, [255; 4]);
    Some(colors)
}

/// The map blocks, looked up node by node.
struct Map<'a> {
    blocks: HashMap<V3s16, &'a MapBlock>,
    /// A node to be drawn on its own: it is at the origin with air around it,
    /// and the blocks are not looked at.
    alone: Option<Node>,
}

impl<'a> Map<'a> {
    /// The map made of these blocks.
    fn of(blocks: &[(V3s16, &'a MapBlock)]) -> Self {
        Self {
            blocks: blocks.iter().copied().collect(),
            alone: None,
        }
    }

    /// The node at a node position, if its block is there.
    fn node(&self, p: [i32; 3]) -> Option<Node> {
        if let Some(node) = self.alone {
            return Some(if p == [0; 3] {
                node
            } else {
                Node::new(CONTENT_AIR)
            });
        }
        let [x, y, z] = p.map(|c| i16::try_from(c.div_euclid(16)));
        let block = self.blocks.get(&V3s16 {
            x: x.ok()?,
            y: y.ok()?,
            z: z.ok()?,
        })?;
        let [x, y, z] = p.map(|c| c.rem_euclid(16) as usize);
        block.nodes().get(x + y * 16 + z * 256).copied()
    }
}

/// The node whose faces are being made.
struct Here {
    at: [i32; 3],
    node: Node,
    features: Arc<ContentFeatures>,
    /// Its color, where a tile has none of its own.
    color: Rgba,
}

impl Here {
    /// The position of the neighbor `toward` this way.
    fn next(&self, toward: [i8; 3]) -> [i32; 3] {
        std::array::from_fn(|i| self.at[i] + i32::from(toward[i]))
    }

    /// For each side, which tile it shows and the quarter turns of it, for
    /// the way this node faces.
    fn turns(&self) -> &'static [(usize, u8); 6] {
        &FACEDIRS[usize::from(face_dir(&self.features, self.node))]
    }
}

/// The faces as they are gathered.
struct Builder<'m, 'a> {
    mesh: Mesh,
    textures: HashMap<Texture, usize>,
    map: &'m Map<'a>,
    lighter: Lighter,
    /// How many more faces models may make.
    model_faces: usize,
    models: objects::Models,
    /// The palettes read so far, by name.
    palettes: HashMap<String, Option<Vec<Rgba>>>,
}

impl Builder<'_, '_> {
    fn texture(&mut self, tile: &TileDef) -> usize {
        self.named_texture(Texture {
            name: tile.name.clone(),
            frame: Frame::of(tile.animation),
        })
    }

    /// The number of a texture among the mesh's, added if it is not yet.
    fn named_texture(&mut self, texture: Texture) -> usize {
        *self.textures.entry(texture.clone()).or_insert_with(|| {
            self.mesh.textures.push(texture);
            self.mesh.textures.len() - 1
        })
    }

    /// Adds a face showing a tile of the node. `corners` are from the node's
    /// middle.
    fn face(
        &mut self,
        here: &Here,
        tile: &TileDef,
        backface_culling: bool,
        corners: [[f32; 3]; 4],
        uv: [[f32; 2]; 4],
        lit: Lit,
    ) {
        if tile.name.is_empty() {
            return;
        }
        let color = tile.color.map_or(here.color, |c| [c.r, c.g, c.b, c.a]);
        let light = self.lighter.corners(self.map, here.at, lit, &corners);
        // split between the two corners whose light differs least
        let other_diagonal = light.filter(|_| lit.picks_diagonal()).is_some_and(|light| {
            let apart = |a: usize, b: usize| -> u16 {
                (0..2)
                    .map(|bank| u16::from(light[a][bank].abs_diff(light[b][bank])))
                    .sum()
            };
            apart(1, 3) < apart(0, 2)
        });
        let source = here.features.light_source;
        let corners = std::array::from_fn(|i| {
            let [x, y, z] = std::array::from_fn(|a| here.at[a] as f32 + corners[i][a]);
            Vertex {
                position: V3f { x, y, z },
                uv: uv[i],
                color: self
                    .lighter
                    .color(light.map(|light| light[i]), source, lit, i, color),
            }
        });
        let texture = self.texture(tile);
        self.mesh.faces.push(Face {
            corners,
            texture,
            backface_culling,
            alpha: here.features.alpha,
            other_diagonal,
        });
    }

    /// Adds a side showing one of the node's six tiles, and the overlay over
    /// it.
    fn quad(
        &mut self,
        here: &Here,
        tile: usize,
        corners: [[f32; 3]; 4],
        uv: [[f32; 2]; 4],
        lit: Lit,
    ) {
        let features = &here.features;
        let base = &features.tiles[tile];
        self.face(here, base, base.backface_culling, corners, uv, lit);
        let overlay = &features.overlay_tiles[tile];
        let drawn = self.mesh.faces.len();
        self.face(here, overlay, overlay.backface_culling, corners, uv, lit);
        // an overlay shows the tile under it where it is clear
        for face in &mut self.mesh.faces[drawn..] {
            if face.alpha == AlphaMode::Opaque {
                face.alpha = AlphaMode::Clip;
            }
        }
    }

    /// The faces of the nodes of the block at `position`.
    fn block(
        &mut self,
        position: V3s16,
        block: &MapBlock,
        definition: &mut impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
        media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) {
        for (index, node) in block.nodes().iter().enumerate() {
            if matches!(node.content, CONTENT_AIR | CONTENT_IGNORE) {
                continue;
            }
            let Some(features) = definition(node.content) else {
                continue;
            };
            let at = [
                i32::from(position.x) * 16 + (index % 16) as i32,
                i32::from(position.y) * 16 + (index / 16 % 16) as i32,
                i32::from(position.z) * 16 + (index / 256) as i32,
            ];
            self.node(at, *node, features, definition, media);
        }
    }

    /// The faces of the node at `at`.
    fn node(
        &mut self,
        at: [i32; 3],
        node: Node,
        features: Arc<ContentFeatures>,
        definition: &mut impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
        media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) {
        let own = features.color;
        let color = (!features.palette_name.is_empty())
            .then(|| self.palette(&features.palette_name, media))
            .flatten()
            .map_or([own.r, own.g, own.b, own.a], |colors| {
                colors[usize::from(node.param2)]
            });
        self.node_colored(at, node, features, color, definition, media);
    }

    /// The colors of a palette, read once.
    fn palette(
        &mut self,
        name: &str,
        media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) -> Option<&Vec<Rgba>> {
        self.palettes
            .entry(name.to_string())
            .or_insert_with(|| palette(name, media))
            .as_ref()
    }

    /// The faces of the node at `at`, its tiles without a color of their own
    /// tinted `color`.
    fn node_colored(
        &mut self,
        at: [i32; 3],
        node: Node,
        features: Arc<ContentFeatures>,
        color: Rgba,
        definition: &mut impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
        media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) {
        let here = Here {
            at,
            node,
            features,
            color,
        };
        let map = self.map;
        match here.features.draw_type {
            DrawType::Normal => self.cube(&here, map, definition),
            DrawType::Nodebox => self.node_box(&here, map, definition),
            DrawType::Allfaces | DrawType::AllfacesOptional => self.all_faces(&here),
            // connected glass is off in Luanti unless a player turns it on
            DrawType::Glasslike | DrawType::GlasslikeFramedOptional => self.glass(&here, map),
            DrawType::Liquid => self.still_liquid(&here, map, definition),
            DrawType::FlowingLiquid => self.flowing_liquid(&here, map, definition),
            DrawType::GlasslikeFramed => self.framed_glass(&here, map),
            DrawType::Fencelike => self.fence(&here, map, definition),
            DrawType::Plantlike => self.plantlike(&here),
            DrawType::PlantlikeRooted => {
                self.cube(&here, map, definition);
                self.rooted(&here);
            }
            DrawType::Torchlike => self.torch(&here),
            DrawType::Signlike => self.sign(&here),
            DrawType::Firelike => self.fire(&here, map),
            DrawType::Raillike => self.rail(&here, map, definition),
            DrawType::Mesh => {
                // the models are set aside while one of them is being drawn
                let mut models = std::mem::take(&mut self.models);
                if let Some(model) = objects::model(&mut models, &here.features.mesh, media) {
                    self.model(&here, model);
                }
                self.models = models;
            }
            _ => {}
        }
    }

    /// The faces of one node by itself, around the origin, without any light
    /// or shade, in `color` or else its own colors.
    fn lone_node(
        &mut self,
        node: Node,
        color: Option<Rgba>,
        definition: &mut impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
        media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) -> Vec<Face> {
        if matches!(node.content, CONTENT_AIR | CONTENT_IGNORE) {
            return Vec::new();
        }
        let Some(features) = definition(node.content) else {
            return Vec::new();
        };
        let map = Map {
            blocks: HashMap::new(),
            alone: Some(node),
        };
        let mut alone = Builder {
            mesh: std::mem::take(&mut self.mesh),
            textures: std::mem::take(&mut self.textures),
            map: &map,
            lighter: Lighter::unshaded(),
            model_faces: self.model_faces,
            models: std::mem::take(&mut self.models),
            palettes: std::mem::take(&mut self.palettes),
        };
        let before = alone.mesh.faces.len();
        match color {
            Some(color) => {
                alone.node_colored([0; 3], node, features, color, definition, media);
            }
            None => alone.node([0; 3], node, features, definition, media),
        }
        let faces = alone.mesh.faces.split_off(before);
        self.mesh = alone.mesh;
        self.textures = alone.textures;
        self.models = alone.models;
        self.palettes = alone.palettes;
        faces
    }

    /// A solid cube, leaving out the sides that cannot be seen.
    fn cube(
        &mut self,
        here: &Here,
        map: &Map<'_>,
        definition: &mut impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
    ) {
        for (side, (toward, corners)) in SIDES.iter().enumerate() {
            let Some(next) = map.node(here.next(*toward)) else {
                continue;
            };
            let hidden = next.content == here.node.content
                || next.content == CONTENT_IGNORE
                || (next.content != CONTENT_AIR
                    && definition(next.content).is_some_and(|f| {
                        matches!(f.draw_type, DrawType::Normal | DrawType::PlantlikeRooted)
                    }));
            if hidden {
                continue;
            }
            let (tile, quarters) = here.turns()[side];
            let corners = corners.map(|c| c.map(|v| f32::from(v) * 0.5));
            self.quad(
                here,
                tile,
                corners,
                CORNER_UV.map(|uv| turned(uv, quarters)),
                Lit::Side(side),
            );
        }
    }
}

/// The faces of the nodes in `blocks`, each block with its block position,
/// lit as `light` says.
/// `definition` gives the definition of a content id, and `media` the file of
/// a name, for palettes and models.
///
/// Sides that cannot be seen are left out, as Luanti leaves them out: a cube's
/// against another cube or more of the same node, or against a block that is
/// not in `blocks`.
pub fn of_blocks(
    blocks: &[(V3s16, &MapBlock)],
    definition: impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
    media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    light: Light,
) -> Mesh {
    let camera = Camera::at(V3f::default());
    of_world(
        blocks,
        &[],
        &camera,
        definition,
        &mut |_| None,
        media,
        light,
    )
}

/// What is read once for the objects drawn again and again: their models and
/// palettes. It is good for one server's media only.
#[derive(Debug, Default)]
pub struct Cache {
    models: objects::Models,
    palettes: HashMap<String, Option<Vec<Rgba>>>,
}

/// The faces of `objects` alone, lit by the nodes in `blocks` as
/// [`of_world`] lights them, for drawing what moves apart from what stays.
#[allow(clippy::too_many_arguments)]
pub fn of_objects(
    blocks: &[(V3s16, &MapBlock)],
    objects: &[Object<'_>],
    camera: &Camera,
    mut definition: impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
    items: &mut dyn FnMut(&str) -> Option<Item>,
    media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    light: Light,
    cache: &mut Cache,
) -> Mesh {
    // this is done for every frame: reading all of a large world would take
    // longer than that
    let near = objects::near(blocks, objects);
    let map = Map::of(&near);
    let mut built = Builder {
        mesh: Mesh::default(),
        textures: HashMap::new(),
        map: &map,
        lighter: Lighter::new(light, &near, &mut definition),
        model_faces: mesh::MAX_MODEL_FACES,
        models: std::mem::take(&mut cache.models),
        palettes: std::mem::take(&mut cache.palettes),
    };
    built.objects(objects, camera, &mut definition, items, media);
    cache.models = built.models;
    cache.palettes = built.palettes;
    built.mesh
}

/// The faces of the nodes in `blocks` and of `objects`, as [`of_blocks`]
/// makes them. `camera` is where they are seen from, which sprites turn to,
/// and `items` says what an item's name stands for.
pub fn of_world(
    blocks: &[(V3s16, &MapBlock)],
    objects: &[Object<'_>],
    camera: &Camera,
    mut definition: impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
    items: &mut dyn FnMut(&str) -> Option<Item>,
    media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    light: Light,
) -> Mesh {
    let map = Map::of(blocks);
    let mut built = Builder {
        mesh: Mesh::default(),
        textures: HashMap::new(),
        map: &map,
        lighter: Lighter::new(light, blocks, &mut definition),
        model_faces: mesh::MAX_MODEL_FACES,
        models: objects::Models::new(),
        palettes: HashMap::new(),
    };
    for &(position, block) in blocks {
        built.block(position, block, &mut definition, media);
    }
    built.objects(objects, camera, &mut definition, items, media);
    built.mesh
}

/// The faces of the icon of an item that has no inventory image, as Luanti
/// shows it in an inventory: turned 45 degrees about the vertical and then
/// tipped 30 degrees, and shaded by a light from above and the right. Seen
/// straight on, the icon fills a square from -1 to 1 across and up
/// (`createItemMesh` and `drawItemStack`). Empty if the item has a picture
/// to show instead.
pub fn of_item_icon(
    stack: &ItemStack,
    definition: impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
    items: &mut dyn FnMut(&str) -> Option<Item>,
    media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
) -> Mesh {
    let map = Map::of(&[]);
    let mut definition = definition;
    let mut built = Builder {
        mesh: Mesh::default(),
        textures: HashMap::new(),
        map: &map,
        lighter: Lighter::unshaded(),
        model_faces: mesh::MAX_MODEL_FACES,
        models: objects::Models::new(),
        palettes: HashMap::new(),
    };
    let Some((faces, shaded)) = built.icon(stack, &mut definition, items, media) else {
        return Mesh::default();
    };
    // the light's direction, from the surface to the light
    const TOWARD_LIGHT: [f32; 3] = [0.3, 0.6, -0.2];
    let turn = |[x, y, z]: [f32; 3]| {
        // 45 degrees in the XZ plane, then 30 in the YZ plane
        let (s1, c1) = (-45f32).to_radians().sin_cos();
        let (s2, c2) = (-30f32).to_radians().sin_cos();
        let (x, z) = (c1 * x - s1 * z, s1 * x + c1 * z);
        let (y, z) = (c2 * y - s2 * z, s2 * y + c2 * z);
        [x, y, z]
    };
    for mut face in faces {
        let [a, b, c, _] = face
            .corners
            .map(|c| [c.position.x, c.position.y, c.position.z]);
        let (one, two): ([f32; 3], [f32; 3]) = (
            std::array::from_fn(|i| b[i] - a[i]),
            std::array::from_fn(|i| c[i] - a[i]),
        );
        let normal = turn([
            one[1] * two[2] - one[2] * two[1],
            one[2] * two[0] - one[0] * two[2],
            one[0] * two[1] - one[1] * two[0],
        ]);
        let length = normal.iter().map(|v| v * v).sum::<f32>().sqrt();
        let light = if shaded && length > 0.0 {
            let along: f32 = (0..3).map(|i| normal[i] / length * TOWARD_LIGHT[i]).sum();
            (0.5 + along.abs()).min(1.0)
        } else {
            1.0
        };
        for corner in &mut face.corners {
            let [x, y, z] = turn([corner.position.x, corner.position.y, corner.position.z]);
            corner.position = V3f { x, y, z };
            corner.color = corner.color.map(|v| v * light);
        }
        built.mesh.faces.push(face);
    }
    built.mesh
}

#[cfg(test)]
pub(crate) mod tests {
    #![allow(clippy::unwrap_used)]

    use ferris_luanti_proto::content::ParamType2;
    use ferris_luanti_proto::wire::Color;

    use super::*;
    use crate::image::Image;

    pub(crate) const STONE: u16 = 1;
    pub(crate) const DIRT: u16 = 2;
    pub(crate) const EMPTY: u16 = 3;

    /// Stone and dirt are cubes whose tiles are named after the node and the
    /// side; "empty" draws nothing.
    pub(crate) fn definition(content: u16) -> Option<Arc<ContentFeatures>> {
        let (name, draw_type) = match content {
            STONE => ("stone", DrawType::Normal),
            DIRT => ("dirt", DrawType::Normal),
            EMPTY => ("empty", DrawType::Airlike),
            // as a session answers for an id without a definition
            _ => return Some(Arc::new(ContentFeatures::unknown())),
        };
        let mut f = ContentFeatures {
            name: name.to_string(),
            draw_type,
            ..ContentFeatures::default()
        };
        let sides = ["top", "bottom", "east", "west", "north", "south"];
        for (tile, side) in f.tiles.iter_mut().zip(sides) {
            tile.name = format!("{name}_{side}.png");
        }
        Some(Arc::new(f))
    }

    pub(crate) fn at(x: i16, y: i16, z: i16) -> V3s16 {
        V3s16 { x, y, z }
    }

    /// A block of air with `nodes` in it.
    pub(crate) fn block(nodes: &[(V3s16, u16)]) -> MapBlock {
        let mut block = MapBlock::filled(Node::new(CONTENT_AIR));
        for &(p, content) in nodes {
            block.set_node(p, Node::new(content));
        }
        block
    }

    fn faces(nodes: &[(V3s16, u16)]) -> usize {
        let block = block(nodes);
        of_blocks(
            &[(at(0, 0, 0), &block)],
            definition,
            &mut |_| None,
            Light::Full,
        )
        .faces
        .len()
    }

    #[test]
    fn a_node_alone_has_six_faces() {
        assert_eq!(faces(&[(at(5, 5, 5), STONE)]), 6);
        assert_eq!(faces(&[]), 0);
    }

    #[test]
    fn faces_between_cubes_are_left_out() {
        for neighbor in [STONE, DIRT] {
            assert_eq!(faces(&[(at(5, 5, 5), STONE), (at(6, 5, 5), neighbor)]), 10);
        }
    }

    #[test]
    fn a_face_next_to_what_is_not_a_cube_is_kept() {
        assert_eq!(faces(&[(at(5, 5, 5), STONE), (at(6, 5, 5), EMPTY)]), 6);
    }

    #[test]
    fn an_undefined_node_is_drawn_as_unknown() {
        let block = block(&[(at(5, 5, 5), 999)]);
        let mesh = of_blocks(
            &[(at(0, 0, 0), &block)],
            definition,
            &mut |_| None,
            Light::Full,
        );
        assert_eq!(mesh.textures.len(), 1);
        assert_eq!(mesh.textures[0].name, "unknown_node.png");
        assert_eq!(mesh.faces.len(), 6);
    }

    #[test]
    fn a_face_toward_an_unreceived_block_is_left_out() {
        // as in Luanti, where what has not arrived is "ignore"
        assert_eq!(faces(&[(at(0, 5, 5), STONE)]), 5);
        assert_eq!(faces(&[(at(0, 0, 0), STONE)]), 3);
    }

    #[test]
    fn neighbors_are_found_across_blocks() {
        let (west, east) = (
            block(&[(at(15, 5, 5), STONE)]),
            block(&[(at(0, 5, 5), DIRT)]),
        );
        let blocks = [(at(0, 0, 0), &west), (at(1, 0, 0), &east)];
        assert_eq!(
            of_blocks(&blocks, definition, &mut |_| None, Light::Full)
                .faces
                .len(),
            10
        );
    }

    #[test]
    fn a_face_is_where_its_node_is() {
        // node 2 of block -1 along x is at x = -14
        let block = block(&[(at(2, 5, 7), STONE)]);
        let mesh = of_blocks(
            &[(at(-1, 0, 0), &block)],
            definition,
            &mut |_| None,
            Light::Full,
        );
        for face in &mesh.faces {
            for corner in face.corners {
                let p = corner.position;
                assert_eq!(
                    [(p.x + 14.0).abs(), (p.y - 5.0).abs(), (p.z - 7.0).abs()],
                    [0.5; 3]
                );
            }
        }
    }

    /// The mesh of one stone at 5, 5, 5 with its definition changed.
    fn stone(param2: u8, change: impl Fn(&mut ContentFeatures)) -> Mesh {
        let mut block = block(&[]);
        let node = Node {
            param2,
            ..Node::new(STONE)
        };
        block.set_node(at(5, 5, 5), node);
        let mut changed = ContentFeatures::clone(&definition(STONE).unwrap());
        change(&mut changed);
        let changed = Arc::new(changed);
        let mut palette = |name: &str| {
            let mut image = Image::new(2, 1, [0, 0, 255, 255]);
            image.set_pixel(1, 0, [0, 255, 0, 255]);
            (name == "palette.png").then(|| image.to_png())
        };
        of_blocks(
            &[(at(0, 0, 0), &block)],
            |_| Some(changed.clone()),
            &mut palette,
            Light::Full,
        )
    }

    /// The face on the side of 5, 5, 5 toward `toward`.
    fn side(mesh: &Mesh, toward: [f32; 3]) -> &Face {
        let middle = toward.map(|t| 5.0 + t * 0.5);
        mesh.faces
            .iter()
            .find(|face| {
                let corners = face
                    .corners
                    .map(|c| [c.position.x, c.position.y, c.position.z]);
                (0..3).all(|a| corners.iter().map(|c| c[a]).sum::<f32>() == middle[a] * 4.0)
            })
            .unwrap()
    }

    fn name<'a>(mesh: &'a Mesh, face: &Face) -> &'a str {
        &mesh.textures[face.texture].name
    }

    #[test]
    fn facedir_turns_the_tiles() {
        // facedir 1 is a quarter turn about +y
        let mesh = stone(1, |f| f.param_type_2 = ParamType2::Facedir);
        assert_eq!(name(&mesh, side(&mesh, [1.0, 0.0, 0.0])), "stone_north.png");
        assert_eq!(name(&mesh, side(&mesh, [0.0, 0.0, -1.0])), "stone_east.png");
        let top = side(&mesh, [0.0, 1.0, 0.0]);
        assert_eq!(name(&mesh, top), "stone_top.png");
        assert_eq!(top.corners[0].uv, [0.0, 1.0]);
        // other bits of param2 are not the direction
        let mesh = stone(1 + 4, |f| f.param_type_2 = ParamType2::ColoredFourDir);
        assert_eq!(name(&mesh, side(&mesh, [1.0, 0.0, 0.0])), "stone_north.png");
    }

    #[test]
    fn a_wallmounted_cube_turns_too() {
        // 0 is mounted on the ceiling: upside down
        let mesh = stone(0, |f| f.param_type_2 = ParamType2::Wallmounted);
        assert_eq!(
            name(&mesh, side(&mesh, [0.0, 1.0, 0.0])),
            "stone_bottom.png"
        );
    }

    #[test]
    fn param2_means_no_direction_unless_the_definition_says() {
        let mesh = stone(1, |_| {});
        assert_eq!(name(&mesh, side(&mesh, [1.0, 0.0, 0.0])), "stone_east.png");
    }

    #[test]
    fn the_nodes_color_tints_it_unless_a_tile_has_its_own() {
        let mesh = stone(0, |f| {
            f.color = Color {
                a: 255,
                r: 255,
                g: 0,
                b: 0,
            };
            f.tiles[0].color = Some(Color {
                a: 255,
                r: 0,
                g: 255,
                b: 0,
            });
        });
        let color = |toward| side(&mesh, toward).corners[0].color;
        // a side facing east is shaded
        assert_eq!(color([1.0, 0.0, 0.0]), [0.670_82, 0.0, 0.0]);
        assert_eq!(color([0.0, 1.0, 0.0]), [0.0, 1.0, 0.0]);
    }

    #[test]
    fn a_palette_gives_the_color_param2_picks() {
        // two colors, so the first 128 values of param2 have the first
        for (param2, expected) in [(127, [0.0, 0.0, 1.0]), (128, [0.0, 1.0, 0.0])] {
            let mesh = stone(param2, |f| {
                f.param_type_2 = ParamType2::Color;
                f.palette_name = "palette.png".to_string();
            });
            assert_eq!(mesh.faces[0].corners[0].color, expected);
        }
    }

    #[test]
    fn an_overlay_is_a_face_of_its_own_after_the_tile() {
        let mesh = stone(0, |f| {
            f.overlay_tiles[0].name = "moss.png".to_string();
            f.overlay_tiles[0].color = Some(Color {
                a: 255,
                r: 0,
                g: 255,
                b: 0,
            });
        });
        assert_eq!(mesh.faces.len(), 7);
        assert_eq!(name(&mesh, &mesh.faces[0]), "stone_top.png");
        assert_eq!(name(&mesh, &mesh.faces[1]), "moss.png");
        assert_eq!(
            mesh.faces[0].corners.map(|c| c.position),
            mesh.faces[1].corners.map(|c| c.position)
        );
        assert_eq!(mesh.faces[1].corners[0].color, [0.0, 1.0, 0.0]);
    }

    #[test]
    fn a_face_has_the_nodes_alpha_mode_and_an_overlay_always_has_holes() {
        let mesh = stone(0, |f| f.alpha = AlphaMode::Blend);
        assert!(mesh.faces.iter().all(|f| f.alpha == AlphaMode::Blend));
        let mesh = stone(0, |f| f.overlay_tiles[0].name = "moss.png".to_string());
        assert_eq!(mesh.faces[0].alpha, AlphaMode::Opaque);
        assert_eq!(mesh.faces[1].alpha, AlphaMode::Clip);
    }
}
