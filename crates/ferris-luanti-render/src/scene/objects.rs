//! Players, mobs and the other things in the world that are not nodes
//! (`content_cao.cpp`).

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use ferris_luanti_proto::content::{AlphaMode, ContentFeatures};
use ferris_luanti_proto::inventory::ItemStack;
use ferris_luanti_proto::map::{MapBlock, Node};
use ferris_luanti_proto::object::{Attachment, BoneOverride, ObjectProperties, Sprite};
use ferris_luanti_proto::wire::{V3f, V3s16};

use super::{Builder, CORNER_UV, Face, Frame, Item, SIDES, Texture};
use crate::camera::Camera;
use crate::canvas::Vertex;
use crate::model::{self, Model, Placing, Playing, Pose, unit};

/// A thing to draw that is not a node.
#[derive(Debug, Clone, Copy)]
pub struct Object<'a> {
    /// Where it is, in nodes.
    pub position: V3f,
    /// Nodes per second, which some objects turn to face.
    pub velocity: V3f,
    /// Pitch, yaw and roll in degrees.
    pub rotation: V3f,
    /// Whether it is a player.
    pub is_player: bool,
    /// What it looks like.
    pub properties: &'a ObjectProperties,
    /// The texture modifier put on all its textures.
    pub texture_modifier: &'a str,
    /// The animations playing, the one that counts most first.
    pub playing: &'a [Playing],
    /// The bones the server has moved.
    pub bones: &'a BTreeMap<String, BoneOverride>,
    /// The part of a sprite sheet the server has chosen.
    pub sprite: Option<Sprite>,
    /// What it is attached to: the number of that object among those given,
    /// and how.
    pub attached: Option<(usize, &'a Attachment)>,
    /// Whether it is the one looking: not drawn, nor is what is attached to
    /// it unless that is forced to show.
    pub hidden: bool,
}

/// The longest chain of attachments followed; a ring, which Luanti refuses to
/// make, ends here too.
const MAX_DEPTH: u8 = 16;

/// Units of a model, and of Luanti's insides, to a node.
const UNITS: f32 = 10.0;

fn three(v: V3f) -> [f32; 3] {
    [v.x, v.y, v.z]
}

/// An object's own turn: `setPitchYawRoll`, which is given the angles
/// negated. The yaw turns toward the movement where the object does that.
fn turn(object: &Object<'_>) -> [[f32; 3]; 3] {
    let properties = object.properties;
    let mut rotation = object.rotation;
    let velocity = object.velocity;
    if properties.automatic_face_movement_dir
        && object.attached.is_none()
        && (velocity.x.abs() > 0.001 || velocity.z.abs() > 0.001)
    {
        rotation.y = velocity.z.atan2(velocity.x).to_degrees()
            + properties.automatic_face_movement_dir_offset;
    }
    let [(s2, c2), (s3, c3), (s1, c1)] = three(rotation).map(|d| (-d).to_radians().sin_cos());
    [
        [s1 * s2 * s3 + c1 * c3, c1 * s2 * s3 - s1 * c3, c2 * s3],
        [s1 * c2, c1 * c2, -s2],
        [s1 * s2 * c3 - c1 * s3, c1 * s2 * c3 + s1 * s3, c2 * c3],
    ]
}

/// The turn of an attachment (`CMatrix4::setRotationDegrees`).
fn attachment_turn(rotation: V3f) -> [[f32; 3]; 3] {
    let [(sp, cp), (sy, cy), (sr, cr)] = three(rotation).map(|d| d.to_radians().sin_cos());
    [
        [cy * cr, sp * sy * cr - cp * sr, cp * sy * cr + sp * sr],
        [cy * sr, sp * sy * sr + cp * cr, cp * sy * sr - sp * cr],
        [-sy, sp * cy, cp * cy],
    ]
}

/// How large an object's visual makes what hangs from it.
fn scale(properties: &ObjectProperties) -> [f32; 3] {
    match properties.visual.as_str() {
        "mesh" | "cube" | "node" => three(properties.visual_size),
        "item" | "wielditem" => three(properties.visual_size).map(|v| v / 2.0),
        _ => [1.0; 3],
    }
}

fn is_sprite(properties: &ObjectProperties) -> bool {
    !matches!(
        properties.visual.as_str(),
        "mesh" | "cube" | "node" | "item" | "wielditem" | "upright_sprite"
    )
}

/// How far from an object's box, in nodes, a block may still light it: what
/// hangs from it stands a little way off.
const REACH: f32 = 4.0;

/// The blocks that may light any of `objects`.
pub(super) fn near<'a>(
    blocks: &[(V3s16, &'a MapBlock)],
    objects: &[Object<'_>],
) -> Vec<(V3s16, &'a MapBlock)> {
    let block = |node: f32| ((node.round() as i32).div_euclid(16)) as i16;
    let spans: Vec<[(i16, i16); 3]> = objects
        .iter()
        .map(|object| {
            let at = three(object.position);
            let collision = &object.properties.collision_box;
            let (min, max) = (three(collision.min), three(collision.max));
            std::array::from_fn(|a| (block(at[a] + min[a] - REACH), block(at[a] + max[a] + REACH)))
        })
        .collect();
    blocks
        .iter()
        .copied()
        .filter(|(position, _)| {
            let position = [position.x, position.y, position.z];
            spans.iter().any(|span| {
                span.iter()
                    .zip(position)
                    .all(|(&(from, to), at)| (from..=to).contains(&at))
            })
        })
        .collect()
}

/// Whether an object is out of sight of the one looking.
fn hidden(objects: &[Object<'_>], i: usize, depth: u8) -> bool {
    let object = &objects[i];
    object.hidden
        || object.attached.is_some_and(|(parent, how)| {
            depth < MAX_DEPTH
                && objects.get(parent).is_some_and(|p| {
                    if p.hidden {
                        !how.force_visible
                    } else {
                        hidden(objects, parent, depth + 1)
                    }
                })
        })
}

/// The column of a sprite sheet that shows an object from where it is seen.
fn side_seen(from: V3f, to: [f32; 3], yaw: f32) -> i16 {
    let toward = unit([to[0] - from.x, to[1] - from.y, to[2] - from.z]);
    if toward[1] > 0.75 {
        return 5;
    } else if toward[1] < -0.75 {
        return 4;
    }
    let direction = toward[2].atan2(toward[0]).to_degrees() - yaw;
    let near = |angle: f32| ((direction - angle + 180.0).rem_euclid(360.0) - 180.0).abs() <= 45.1;
    [(0.0, 2), (90.0, 3), (180.0, 0), (-90.0, 1)]
        .into_iter()
        .find(|&(angle, _)| near(angle))
        .map_or(4, |(_, column)| column)
}

/// The models read so far, by name.
pub(super) type Models = HashMap<String, Option<Model>>;

/// A model of that name, if there is one that can be read.
pub(super) fn model<'a>(
    models: &'a mut Models,
    name: &str,
    media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
) -> Option<&'a Model> {
    models
        .entry(name.to_string())
        .or_insert_with(|| media(name).and_then(|bytes| model::load(name, &bytes)))
        .as_ref()
}

/// How one object is drawn: where it is and what lights it.
struct Placed<'o, 'a> {
    object: &'o Object<'a>,
    /// Its place and turn, in units of a tenth of a node.
    placing: Placing,
    light: Option<[u8; 2]>,
}

impl Placed<'_, '_> {
    /// A point of the object's visual in the world.
    fn point(&self, own: &Placing, at: [f32; 3]) -> [f32; 3] {
        own.point(at).map(|v| v / UNITS)
    }
}

impl Builder<'_, '_> {
    /// Where an object is and which way it faces, following what it is
    /// attached to.
    fn placing(
        objects: &[Object<'_>],
        i: usize,
        models: &mut Models,
        media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
        depth: u8,
    ) -> Placing {
        let object = &objects[i];
        let attached = object
            .attached
            .filter(|&(parent, _)| depth < MAX_DEPTH && parent < objects.len() && parent != i);
        let Some((parent, how)) = attached else {
            // a sprite does not turn
            let rows = if is_sprite(object.properties) {
                Placing::NONE.rows
            } else {
                turn(object)
            };
            let moved = three(object.position).map(|v| v * UNITS);
            return Placing { rows, moved };
        };
        let around = Self::placing(objects, parent, models, media, depth + 1);
        let carrier = &objects[parent];
        let mut around = around.scaled(scale(carrier.properties));
        if carrier.properties.visual == "mesh" && !how.bone.is_empty() {
            let pose = Pose {
                playing: carrier.playing,
                bones: Some(carrier.bones),
            };
            let bone = model(models, &carrier.properties.mesh, media)
                .and_then(|m| m.joint_placing(&pose, &how.bone));
            if let Some(bone) = bone {
                around = around.within(&bone);
            }
        }
        around.within(&Placing {
            rows: attachment_turn(how.rotation),
            moved: three(how.position),
        })
    }

    pub(super) fn objects(
        &mut self,
        objects: &[Object<'_>],
        camera: &Camera,
        definition: &mut impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
        items: &mut dyn FnMut(&str) -> Option<Item>,
        media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) {
        for (i, object) in objects.iter().enumerate() {
            let properties = object.properties;
            if !properties.is_visible || hidden(objects, i, 0) {
                continue;
            }
            let placing = Self::placing(objects, i, &mut self.models, media, 0);
            let at = placing.moved.map(|v| v / UNITS);
            let light = self.object_light(properties, at);
            let placed = Placed {
                object,
                placing,
                light,
            };
            match properties.visual.as_str() {
                "mesh" => {
                    let mut models = std::mem::take(&mut self.models);
                    if let Some(model) = model(&mut models, &properties.mesh, media) {
                        self.object_model(&placed, model);
                    }
                    self.models = models;
                }
                "cube" => self.object_cube(&placed),
                "upright_sprite" => self.upright_sprite(&placed),
                "node" => self.object_node(&placed, definition, media),
                "item" | "wielditem" => self.object_item(&placed, definition, items, media),
                _ => self.sprite(&placed, camera),
            }
        }
    }

    /// The light an object stands in (`GenericCAO::updateLight`).
    fn object_light(&self, properties: &ObjectProperties, at: [f32; 3]) -> Option<[u8; 2]> {
        let (min, max) = (
            three(properties.collision_box.min),
            three(properties.collision_box.max),
        );
        let place = |offset: [f32; 3]| std::array::from_fn(|a| (at[a] + offset[a]).round() as i32);
        let span: f32 = (0..3).map(|a| (max[a] - min[a]).powi(2)).sum();
        let mut places = vec![place(min), place(max)];
        if span >= 3.0 {
            places.push(place(std::array::from_fn(|a| (min[a] + max[a]) / 2.0)));
        }
        self.lighter.at_object(self.map, &places, properties.glow)
    }

    /// Adds a face of an object, its corners clockwise from the texture's top
    /// left, facing `normals`.
    fn object_face(
        &mut self,
        placed: &Placed<'_, '_>,
        name: &str,
        backface_culling: bool,
        corners: [[f32; 3]; 4],
        uv: [[f32; 2]; 4],
        normals: [[f32; 3]; 4],
    ) {
        let properties = placed.object.properties;
        let corners = std::array::from_fn(|i| {
            let [x, y, z] = corners[i];
            let color = self.lighter.object_color(
                placed.light,
                properties.glow,
                properties.shaded,
                unit(normals[i]),
            );
            Vertex {
                position: V3f { x, y, z },
                uv: uv[i],
                color,
            }
        });
        let texture = self.named_texture(Texture {
            name: format!("{name}{}", placed.object.texture_modifier),
            frame: Frame::Whole,
        });
        self.mesh.faces.push(Face {
            corners,
            texture,
            backface_culling,
            alpha: if properties.use_texture_alpha {
                AlphaMode::Blend
            } else {
                AlphaMode::Clip
            },
            other_diagonal: false,
        });
    }

    fn object_model(&mut self, placed: &Placed<'_, '_>, model: &Model) {
        let properties = placed.object.properties;
        let triangles: usize = model.parts.iter().map(|p| p.triangles.len()).sum();
        let Some(left) = self.model_faces.checked_sub(triangles) else {
            return;
        };
        self.model_faces = left;
        let own = placed.placing.scaled(three(properties.visual_size));
        let parts = model.posed(&Pose {
            playing: placed.object.playing,
            bones: Some(placed.object.bones),
        });
        // a part without a texture of its own takes the one before's
        let mut name = "no_texture.png";
        for part in &parts {
            let given = properties.textures.get(part.texture);
            if let Some(given) = given.filter(|n| !n.is_empty()) {
                name = given;
            }
            for &[a, b, c] in &part.triangles {
                // a face has four corners: a triangle's last is there twice
                let corners = [a, b, c, c].map(|i| part.vertices[i]);
                self.object_face(
                    placed,
                    name,
                    properties.backface_culling,
                    corners.map(|c| placed.point(&own, c.position)),
                    corners.map(|c| c.uv),
                    corners.map(|c| own.direction(c.normal)),
                );
            }
        }
    }

    fn object_node(
        &mut self,
        placed: &Placed<'_, '_>,
        definition: &mut impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
        media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) {
        let properties = placed.object.properties;
        let (content, param1, param2) = properties.node;
        let node = Node {
            content,
            param1,
            param2,
        };
        let faces = self.lone_node(node, None, definition, media);
        let own = placed.placing.scaled(three(properties.visual_size));
        self.carried(placed, &own, UNITS, faces);
    }

    fn object_item(
        &mut self,
        placed: &Placed<'_, '_>,
        definition: &mut impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
        items: &mut dyn FnMut(&str) -> Option<Item>,
        media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) {
        let properties = placed.object.properties;
        // older games name the item by the first texture
        let stack = if properties.wield_item.is_empty() {
            let name = properties.textures.first().cloned().unwrap_or_default();
            ItemStack::new(name, 1)
        } else {
            ItemStack::parse(properties.wield_item.as_bytes()).unwrap_or_default()
        };
        let held = properties.visual == "wielditem";
        let faces = self.item(&stack, held, definition, items, media);
        let own = placed.placing.scaled(scale(properties));
        self.carried(placed, &own, 1.0, faces);
    }

    /// Adds faces made around the origin, which are a part of an object:
    /// `own` puts them in the world after they are made `size` times as large,
    /// and the object's light falls on them.
    fn carried(&mut self, placed: &Placed<'_, '_>, own: &Placing, size: f32, faces: Vec<Face>) {
        let properties = placed.object.properties;
        let Some(left) = self.model_faces.checked_sub(faces.len()) else {
            return;
        };
        self.model_faces = left;
        for mut face in faces {
            let [a, b, c, _] = face.corners.map(|c| three(c.position));
            let (one, two): ([f32; 3], [f32; 3]) = (
                std::array::from_fn(|i| b[i] - a[i]),
                std::array::from_fn(|i| c[i] - a[i]),
            );
            let normal = own.direction([
                one[1] * two[2] - one[2] * two[1],
                one[2] * two[0] - one[0] * two[2],
                one[0] * two[1] - one[1] * two[0],
            ]);
            let light = self.lighter.object_color(
                placed.light,
                properties.glow,
                properties.shaded,
                unit(normal),
            );
            for corner in &mut face.corners {
                let [x, y, z] = placed.point(own, three(corner.position).map(|v| v * size));
                corner.position = V3f { x, y, z };
                corner.color = std::array::from_fn(|i| corner.color[i] * light[i]);
            }
            self.mesh.faces.push(face);
        }
    }

    fn object_cube(&mut self, placed: &Placed<'_, '_>) {
        let properties = placed.object.properties;
        let own = placed.placing.scaled(three(properties.visual_size));
        for (side, (toward, corners)) in SIDES.iter().enumerate() {
            let name = properties.textures.get(side);
            let name = name.map_or("no_texture.png", String::as_str);
            let corners =
                corners.map(|c| placed.point(&own, c.map(|v| f32::from(v) * UNITS / 2.0)));
            let normal = own.direction(toward.map(f32::from));
            self.object_face(
                placed,
                name,
                properties.backface_culling,
                corners,
                CORNER_UV,
                [normal; 4],
            );
        }
    }

    /// The part of a sprite sheet shown: the columns and rows it covers.
    fn sheet(placed: &Placed<'_, '_>, column: i16) -> [[f32; 2]; 4] {
        let properties = placed.object.properties;
        let (across, down) = properties.sprite_div;
        let base = placed
            .object
            .sprite
            .map_or(properties.initial_sprite_base_pos, |s| s.base);
        let size = [across, down].map(|n| 1.0 / f32::from(n.max(1)));
        let first = [f32::from(base.0) + f32::from(column), f32::from(base.1)];
        CORNER_UV.map(|uv| std::array::from_fn(|a| (first[a] + uv[a]) * size[a]))
    }

    /// A flat picture standing in the world, with a front and a back.
    fn upright_sprite(&mut self, placed: &Placed<'_, '_>) {
        let properties = placed.object.properties;
        let [width, height, _] = three(properties.visual_size).map(|v| v * UNITS / 2.0);
        // a player's stands on its feet
        let up = if placed.object.is_player { height } else { 0.0 };
        let uv = Self::sheet(placed, 0);
        for (side, facing) in [1.0, -1.0].into_iter().enumerate() {
            let name = properties
                .textures
                .get(side)
                .or(properties.textures.first());
            let name = name.map_or("no_texture.png", String::as_str);
            let corners = [[1.0, 1.0], [-1.0, 1.0], [-1.0, -1.0], [1.0, -1.0]].map(|[x, y]| {
                placed.point(&placed.placing, [x * facing * width, y * height + up, 0.0])
            });
            let normal = placed.placing.direction([0.0, 0.0, facing]);
            self.object_face(placed, name, true, corners, uv, [normal; 4]);
        }
    }

    /// A picture that always faces the camera.
    fn sprite(&mut self, placed: &Placed<'_, '_>, camera: &Camera) {
        let properties = placed.object.properties;
        let at = placed.placing.moved.map(|v| v / UNITS);
        let [right, up] = camera.axes().map(three);
        let [width, height, _] = three(properties.visual_size).map(|v| v / 2.0);
        let corners = [[-1.0, 1.0], [1.0, 1.0], [1.0, -1.0], [-1.0, -1.0]].map(|[x, y]| {
            std::array::from_fn(|a| at[a] + right[a] * x * width + up[a] * y * height)
        });
        let by_view = placed.object.sprite.is_some_and(|s| s.select_by_yaw_pitch);
        let column = if by_view {
            side_seen(camera.position, at, placed.object.rotation.y)
        } else {
            0
        };
        let name = match (properties.visual.as_str(), properties.textures.first()) {
            ("sprite", Some(name)) => name,
            ("sprite", None) => "no_texture.png",
            _ => "unknown_object.png",
        };
        // it faces back along the way the camera looks
        let normal = [
            right[1] * up[2] - right[2] * up[1],
            right[2] * up[0] - right[0] * up[2],
            right[0] * up[1] - right[1] * up[0],
        ];
        let uv = Self::sheet(placed, column);
        self.object_face(placed, name, false, corners, uv, [normal; 4]);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use ferris_luanti_proto::map::{MapBlock, Node};
    use ferris_luanti_proto::message::Lighting;
    use ferris_luanti_proto::object::{BoneProperty, TrackId};

    use super::super::testing::{corners, faces};
    use super::super::tests::{STONE, at, definition};
    use super::super::{Cache, Face, Light, Mesh, of_objects, of_world};
    use super::*;
    use crate::camera::Camera;
    use ferris_luanti_proto::content::CONTENT_AIR;

    fn v(x: f32, y: f32, z: f32) -> V3f {
        V3f { x, y, z }
    }

    /// A triangle from the origin, one unit along +x and one up, as a model
    /// file.
    const TRIANGLE: &str = "v 0 0 0\nv -1 0 0\nv 0 1 0\nf 3 2 1\n";

    /// The same as a glTF node named "arm".
    const ARM: &str = concat!(
        r#"{"nodes":[{"mesh":0,"name":"arm"}],"#,
        r#""meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],"#,
        r#""accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}],"#,
        r#""bufferViews":[{"buffer":0,"byteLength":36}],"#,
        r#""buffers":[{"byteLength":36,"uri":"data:application/octet-stream;base64,"#,
        r#"AAAAAAAAAAAAAAAAAACAPwAAAAAAAAAAAAAAAAAAgD8AAAAA"}]}"#,
    );

    fn media(name: &str) -> Option<Vec<u8>> {
        match name {
            "tri.obj" => Some(TRIANGLE.into()),
            "arm.gltf" => Some(ARM.into()),
            _ => None,
        }
    }

    fn draw(objects: &[Object<'_>], light: Light, param1: u8) -> Mesh {
        let block = MapBlock::filled(Node {
            param1,
            ..Node::new(CONTENT_AIR)
        });
        let camera = Camera::at(v(0.0, 0.0, -5.0));
        of_world(
            &[(at(0, 0, 0), &block)],
            objects,
            &camera,
            definition,
            &mut |_| None,
            &mut media,
            light,
        )
    }

    #[test]
    fn objects_alone_are_lit_as_in_the_world() {
        let block = |param1| {
            MapBlock::filled(Node {
                param1,
                ..Node::new(CONTENT_AIR)
            })
        };
        // dim here, bright in the next block along, and one far away
        let (here, next, far) = (block(0x03), block(0x0c), block(0x0f));
        let blocks = [
            (at(0, 0, 0), &here),
            (at(1, 0, 0), &next),
            (at(40, 0, 0), &far),
        ];
        let properties = model("tri.obj");
        let objects = [
            object(&properties, v(2.0, 2.0, 2.0)),
            object(&properties, v(18.0, 2.0, 2.0)),
        ];
        let camera = Camera::at(v(0.0, 0.0, -5.0));
        let light = Light::Server {
            day_night_ratio: 1000,
            lighting: Lighting::default(),
        };
        let items = &mut |_: &str| None;
        let alone = of_objects(
            &blocks,
            &objects,
            &camera,
            definition,
            items,
            &mut media,
            light,
            &mut Cache::default(),
        );
        let whole = of_world(
            &blocks, &objects, &camera, definition, items, &mut media, light,
        );
        assert_eq!(alone, whole);
        let colors: Vec<_> = alone.faces.iter().map(|f| f.corners[0].color).collect();
        assert_ne!(colors.first(), colors.last());
    }

    fn mesh_of(objects: &[Object<'_>]) -> Mesh {
        draw(objects, Light::Full, 0)
    }

    /// Model units are tenths of a node, so ten times its size shows the
    /// triangle one node large.
    fn model(mesh: &str) -> ObjectProperties {
        ObjectProperties {
            visual: "mesh".into(),
            mesh: mesh.into(),
            textures: vec!["skin.png".into()],
            visual_size: v(10.0, 10.0, 10.0),
            ..ObjectProperties::default()
        }
    }

    fn none() -> &'static BTreeMap<String, BoneOverride> {
        static NONE: BTreeMap<String, BoneOverride> = BTreeMap::new();
        &NONE
    }

    fn object<'a>(properties: &'a ObjectProperties, position: V3f) -> Object<'a> {
        Object {
            position,
            velocity: V3f::default(),
            rotation: V3f::default(),
            is_player: false,
            properties,
            texture_modifier: "",
            playing: &[],
            bones: none(),
            sprite: None,
            attached: None,
            hidden: false,
        }
    }

    /// The corners of the faces, each rounded to hundredths.
    fn points(mesh: &Mesh) -> Vec<[f32; 3]> {
        let round = |v: f32| (v * 100.0).round() / 100.0 + 0.0;
        mesh.faces
            .iter()
            .flat_map(corners)
            .map(|c| c.map(round))
            .collect()
    }

    fn has(mesh: &Mesh, point: [f32; 3]) -> bool {
        points(mesh).contains(&point)
    }

    #[test]
    fn a_model_stands_where_its_object_is_at_its_size() {
        let properties = model("tri.obj");
        let mut one = object(&properties, v(2.0, 3.0, 4.0));
        one.texture_modifier = "^[brighten";
        let mesh = mesh_of(&[one]);
        assert_eq!(mesh.faces.len(), 1);
        for point in [[2.0, 3.0, 4.0], [3.0, 3.0, 4.0], [2.0, 4.0, 4.0]] {
            assert!(has(&mesh, point), "{:?}", points(&mesh));
        }
        assert_eq!(mesh.textures[0].name, "skin.png^[brighten");
        assert!(mesh.faces[0].backface_culling);
    }

    #[test]
    fn an_object_turns_by_its_rotation_or_to_face_its_movement() {
        let mut properties = model("tri.obj");
        let mut one = object(&properties, v(0.0, 0.0, 0.0));
        // yaw 90 faces -x, so what was along +x now points along +z
        one.rotation = v(0.0, 90.0, 0.0);
        let mesh = mesh_of(&[one]);
        assert!(has(&mesh, [0.0, 0.0, 1.0]), "{:?}", points(&mesh));
        properties.automatic_face_movement_dir = true;
        let mut moving = object(&properties, v(0.0, 0.0, 0.0));
        // moving along -x is a yaw of 180 as Luanti works it out
        moving.velocity = v(-1.0, 0.0, 0.0);
        let mesh = mesh_of(&[moving]);
        assert!(has(&mesh, [-1.0, 0.0, 0.0]), "{:?}", points(&mesh));
    }

    #[test]
    fn a_model_is_posed_by_its_bones() {
        let properties = model("arm.gltf");
        let still = BoneProperty {
            vector: V3f::default(),
            absolute: false,
            interpolation: 0.0,
        };
        let bones = BTreeMap::from([(
            "arm".to_string(),
            BoneOverride {
                position: BoneProperty {
                    vector: v(0.0, 1.0, 0.0),
                    ..still
                },
                rotation: still,
                scale: BoneProperty {
                    vector: v(1.0, 1.0, 1.0),
                    ..still
                },
            },
        )]);
        let playing = [Playing {
            track: TrackId::Number(0),
            frames: [0.0, 1.0],
            looping: true,
            start: 0.0,
            gone: 0.0,
        }];
        let mut one = object(&properties, V3f::default());
        one.bones = &bones;
        one.playing = &playing;
        let mesh = mesh_of(&[one]);
        assert!(has(&mesh, [0.0, 1.0, 0.0]), "{:?}", points(&mesh));
        assert!(has(&mesh, [1.0, 1.0, 0.0]), "{:?}", points(&mesh));
    }

    #[test]
    fn a_cube_shows_a_texture_on_each_side() {
        let sides = ["t", "b", "e", "w", "n", "s"];
        let properties = ObjectProperties {
            visual: "cube".into(),
            textures: sides.map(String::from).to_vec(),
            visual_size: v(2.0, 1.0, 1.0),
            ..ObjectProperties::default()
        };
        let mesh = mesh_of(&[object(&properties, v(0.0, 5.0, 0.0))]);
        assert_eq!(mesh.faces.len(), 6);
        let top: Vec<&Face> = faces(&mesh, "t").collect();
        assert_eq!(
            corners(top[0]),
            [
                [-1.0, 5.5, 0.5],
                [1.0, 5.5, 0.5],
                [1.0, 5.5, -0.5],
                [-1.0, 5.5, -0.5]
            ]
        );
    }

    #[test]
    fn an_upright_sprite_has_a_front_and_a_back() {
        let properties = ObjectProperties {
            visual: "upright_sprite".into(),
            textures: vec!["front".into(), "back".into()],
            visual_size: v(1.0, 2.0, 1.0),
            ..ObjectProperties::default()
        };
        let mut player = object(&properties, v(0.0, 0.0, 0.0));
        player.is_player = true;
        let mesh = mesh_of(&[player]);
        // a player's stands on its feet; seen from +z, left is +x
        let front = faces(&mesh, "front").next().unwrap();
        assert_eq!(
            corners(front),
            [
                [0.5, 2.0, 0.0],
                [-0.5, 2.0, 0.0],
                [-0.5, 0.0, 0.0],
                [0.5, 0.0, 0.0]
            ]
        );
        let back = faces(&mesh, "back").next().unwrap();
        assert_eq!(corners(back)[0], [-0.5, 2.0, 0.0]);
        // others are about their position
        let mesh = mesh_of(&[object(&properties, v(0.0, 0.0, 0.0))]);
        assert!(has(&mesh, [0.5, 1.0, 0.0]) && has(&mesh, [0.5, -1.0, 0.0]));
    }

    #[test]
    fn a_sprite_faces_the_camera_and_shows_its_part_of_the_sheet() {
        let properties = ObjectProperties {
            textures: vec!["sheet".into()],
            sprite_div: (4, 2),
            initial_sprite_base_pos: (1, 1),
            visual_size: v(2.0, 1.0, 1.0),
            ..ObjectProperties::default()
        };
        // however it is turned: the camera looks along +z
        let mut one = object(&properties, v(0.0, 0.0, 0.0));
        one.rotation = v(0.0, 90.0, 0.0);
        let mesh = mesh_of(&[one]);
        assert_eq!(
            corners(&mesh.faces[0]),
            [
                [-1.0, 0.5, 0.0],
                [1.0, 0.5, 0.0],
                [1.0, -0.5, 0.0],
                [-1.0, -0.5, 0.0]
            ]
        );
        let uv = mesh.faces[0].corners.map(|c| c.uv);
        assert_eq!(uv, [[0.25, 0.5], [0.5, 0.5], [0.5, 1.0], [0.25, 1.0]]);
        // the server may choose another place on the sheet
        one.sprite = Some(Sprite {
            base: (2, 0),
            frames: 1,
            frame_length: 1.0,
            select_by_yaw_pitch: false,
        });
        let mesh = mesh_of(&[one]);
        assert_eq!(mesh.faces[0].corners[0].uv, [0.5, 0.0]);
    }

    fn attachment(position: V3f, force_visible: bool) -> Attachment {
        Attachment {
            parent: 1,
            bone: String::new(),
            position,
            rotation: V3f::default(),
            force_visible,
        }
    }

    #[test]
    fn what_is_attached_goes_with_its_parent_and_grows_with_it() {
        let mut parent = model("tri.obj");
        parent.visual_size = v(20.0, 20.0, 20.0);
        let child = model("tri.obj");
        // one node (ten units) up, in the parent's own measure
        let how = attachment(v(0.0, 10.0, 0.0), false);
        let mut carried = object(&child, v(99.0, 99.0, 99.0));
        carried.attached = Some((1, &how));
        let carrier = object(&parent, v(5.0, 0.0, 0.0));
        let mesh = mesh_of(&[carried, carrier]);
        // the parent is twice as large, so up one is up twenty tenths, and
        // the child's own size counts on top of the parent's
        assert!(has(&mesh, [5.0, 20.0, 0.0]), "{:?}", points(&mesh));
        assert!(has(&mesh, [25.0, 20.0, 0.0]), "{:?}", points(&mesh));
    }

    #[test]
    fn the_one_looking_is_not_seen_nor_what_it_carries() {
        let properties = model("tri.obj");
        let mut myself = object(&properties, V3f::default());
        myself.hidden = true;
        let (shown, kept) = (
            attachment(V3f::default(), true),
            attachment(V3f::default(), false),
        );
        let mut hat = object(&properties, V3f::default());
        hat.attached = Some((0, &kept));
        assert_eq!(mesh_of(&[myself, hat]).faces.len(), 0);
        hat.attached = Some((0, &shown));
        assert_eq!(mesh_of(&[myself, hat]).faces.len(), 1);
    }

    #[test]
    fn invisible_objects_are_left_out_and_a_ring_of_parents_does_not_hang() {
        let mut properties = model("tri.obj");
        let how = attachment(V3f::default(), false);
        let mut one = object(&properties, V3f::default());
        let mut other = one;
        one.attached = Some((1, &how));
        other.attached = Some((0, &how));
        assert_eq!(mesh_of(&[one, other]).faces.len(), 2);
        properties.is_visible = false;
        let unseen = object(&properties, V3f::default());
        assert_eq!(mesh_of(&[unseen]).faces.len(), 0);
    }

    #[test]
    fn an_object_is_lit_by_the_node_it_is_in() {
        let mut properties = model("tri.obj");
        let night = Light::Server {
            day_night_ratio: 175,
            lighting: Lighting::default(),
        };
        let bright = |properties: &ObjectProperties, param1| {
            let mesh = draw(&[object(properties, v(1.0, 1.0, 1.0))], night, param1);
            mesh.faces[0].corners[0].color[0]
        };
        let dark = bright(&properties, 0x00);
        let lamp = bright(&properties, 0xe0);
        assert!(dark < 0.05 && lamp > 0.5, "{dark} {lamp}");
        properties.glow = 14;
        assert!(bright(&properties, 0x00) > 0.5);
        // a glow below none takes no notice of the map
        properties.glow = -1;
        assert_eq!(bright(&properties, 0x00), 1.0);
    }

    fn falling(content: u16) -> ObjectProperties {
        ObjectProperties {
            visual: "node".into(),
            node: (content, 0, 0),
            ..ObjectProperties::default()
        }
    }

    #[test]
    fn a_falling_node_is_drawn_as_its_node() {
        let mut properties = falling(STONE);
        properties.visual_size = v(2.0, 2.0, 2.0);
        let mesh = mesh_of(&[object(&properties, v(2.0, 3.0, 4.0))]);
        assert_eq!(mesh.faces.len(), 6);
        assert!(has(&mesh, [3.0, 4.0, 5.0]) && has(&mesh, [1.0, 2.0, 3.0]));
        assert_eq!(faces(&mesh, "stone_").count(), 6);
    }

    #[test]
    fn a_falling_node_turns_and_is_shaded_as_it_stands() {
        let properties = falling(STONE);
        let mut one = object(&properties, v(0.0, 0.0, 0.0));
        one.rotation = v(0.0, 90.0, 0.0);
        let mesh = mesh_of(&[one]);
        let east = faces(&mesh, "stone_east").next().unwrap();
        // what faced +x now faces +z, and is shaded for that
        assert!(corners(east).iter().all(|c| (c[2] - 0.5).abs() < 0.001));
        assert!((east.corners[0].color[0] - 0.836_66).abs() < 0.001);
        let top = faces(&mesh, "stone_top").next().unwrap();
        assert_eq!(top.corners[0].color, [1.0; 3]);
    }
}
