//! Drawing a scene on the graphics card.
//!
//! The scene is the mesh `ferris-luanti-render` builds, and the rules are
//! those of its own drawing on the processor, so that the two give the same
//! picture.

use std::collections::HashMap;
use std::ops::Range;

use eframe::wgpu;
use eframe::wgpu::util::DeviceExt;
use ferris_luanti::proto::content::AlphaMode;
use ferris_luanti_render::camera::Camera;
use ferris_luanti_render::image::Rgba;
use ferris_luanti_render::picture::textures;
use ferris_luanti_render::scene::{Face, Mesh, Texture};

/// The format of the pictures: bytes as they are, as the processor draws.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Position, place in the texture and color.
const CORNER: [wgpu::VertexAttribute; 3] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32x3];

const SHADER: &str = r"
@group(0) @binding(0) var<uniform> camera: mat4x4<f32>;
@group(1) @binding(0) var picture: texture_2d<f32>;
@group(1) @binding(1) var nearest: sampler;

struct Corner {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec3<f32>,
}

@vertex
fn corner(
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec3<f32>,
) -> Corner {
    return Corner(camera * vec4<f32>(position, 1.0), uv, color);
}

fn shaded(at: Corner) -> vec4<f32> {
    let texel = textureSample(picture, nearest, at.uv);
    return vec4<f32>(texel.rgb * at.color, texel.a);
}

@fragment
fn solid(at: Corner) -> @location(0) vec4<f32> {
    return vec4<f32>(shaded(at).rgb, 1.0);
}

@fragment
fn clipped(at: Corner) -> @location(0) vec4<f32> {
    let color = shaded(at);
    if (color.a < 0.5) {
        discard;
    }
    return vec4<f32>(color.rgb, 1.0);
}

@fragment
fn seen_through(at: Corner) -> @location(0) vec4<f32> {
    return shaded(at);
}
";

/// What a face's drawing depends on besides its texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Kind {
    alpha: AlphaMode,
    culled: bool,
}

/// Corners drawn in one go.
struct Run {
    kind: Kind,
    texture: usize,
    corners: Range<u32>,
}

/// Draws meshes into pictures on a graphics card.
#[derive(Debug)]
pub struct Painter {
    device: wgpu::Device,
    queue: wgpu::Queue,
    camera: wgpu::Buffer,
    camera_bound: wgpu::BindGroup,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    pipelines: Vec<(Kind, wgpu::RenderPipeline)>,
    textures: HashMap<Texture, wgpu::BindGroup>,
}

impl Painter {
    /// A painter on this card.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty,
            count: None,
        };
        let camera_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("camera"),
            entries: &[entry(
                0,
                wgpu::ShaderStages::VERTEX,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            )],
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("texture"),
            entries: &[
                entry(
                    0,
                    wgpu::ShaderStages::FRAGMENT,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    1,
                    wgpu::ShaderStages::FRAGMENT,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });
        let camera = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("camera"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let camera_bound = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("camera"),
            layout: &camera_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: camera.as_entire_binding(),
            }],
        });
        // textures repeat, and show their pixels as squares
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            ..wgpu::SamplerDescriptor::default()
        });
        let pipelines_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene"),
            bind_group_layouts: &[Some(&camera_layout), Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |kind: Kind| {
            let blends = kind.alpha == AlphaMode::Blend;
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("scene"),
                layout: Some(&pipelines_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("corner"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: 32,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &CORNER,
                    }],
                },
                primitive: wgpu::PrimitiveState {
                    front_face: wgpu::FrontFace::Cw,
                    cull_mode: kind.culled.then_some(wgpu::Face::Back),
                    ..wgpu::PrimitiveState::default()
                },
                // the greater depth is the nearer; what is seen through hides
                // nothing
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(!blends),
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(match kind.alpha {
                        AlphaMode::Opaque => "solid",
                        AlphaMode::Clip => "clipped",
                        AlphaMode::Blend => "seen_through",
                    }),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: FORMAT,
                        blend: blends.then_some(wgpu::BlendState {
                            color: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::SrcAlpha,
                                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                                operation: wgpu::BlendOperation::Add,
                            },
                            // the picture itself stays solid
                            alpha: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::Zero,
                                dst_factor: wgpu::BlendFactor::One,
                                operation: wgpu::BlendOperation::Add,
                            },
                        }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let pipelines = [AlphaMode::Opaque, AlphaMode::Clip, AlphaMode::Blend]
            .into_iter()
            .flat_map(|alpha| [true, false].map(|culled| Kind { alpha, culled }))
            .map(|kind| (kind, pipeline(kind)))
            .collect();
        Self {
            device: device.clone(),
            queue: queue.clone(),
            camera,
            camera_bound,
            layout,
            sampler,
            pipelines,
            textures: HashMap::new(),
        }
    }

    /// Draws `mesh` as `camera` sees it over the color `sky`, into a new
    /// picture of `width` by `height` pixels. `media` gives the file of an
    /// image name; a texture made once is kept until [`Self::forget`].
    pub fn paint(
        &mut self,
        mesh: &Mesh,
        camera: &Camera,
        [width, height]: [u32; 2],
        sky: Rgba,
        media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) -> wgpu::Texture {
        self.learn(mesh, media);
        let matrix = camera.clip_matrix(width, height);
        self.queue
            .write_buffer(&self.camera, 0, &bytes(matrix.as_flattened()));
        let (corners, runs) = arrange(mesh, camera, [width, height]);
        let corners = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("corners"),
                contents: &bytes(&corners),
                usage: wgpu::BufferUsages::VERTEX,
            });
        let picture = target(&self.device, [width, height], FORMAT);
        let depth = target(&self.device, [width, height], DEPTH);
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let [r, g, b, a] = sky.map(|part| f64::from(part) / 255.0);
            let view = picture.create_view(&Default::default());
            let depth = depth.create_view(&Default::default());
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.camera_bound, &[]);
            pass.set_vertex_buffer(0, corners.slice(..));
            for run in runs {
                let pipeline = self.pipelines.iter().find(|(kind, _)| *kind == run.kind);
                let texture = mesh
                    .textures
                    .get(run.texture)
                    .and_then(|t| self.textures.get(t));
                if let (Some((_, pipeline)), Some(texture)) = (pipeline, texture) {
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(1, texture, &[]);
                    pass.draw(run.corners, 0..1);
                }
            }
        }
        self.queue.submit([encoder.finish()]);
        picture
    }

    /// Drops the textures kept, for another server's media.
    pub fn forget(&mut self) {
        self.textures.clear();
    }

    /// Puts the mesh's textures that are not on the card yet there.
    fn learn(&mut self, mesh: &Mesh, media: &mut dyn FnMut(&str) -> Option<Vec<u8>>) {
        let new = Mesh {
            textures: mesh
                .textures
                .iter()
                .filter(|t| !self.textures.contains_key(t))
                .cloned()
                .collect(),
            faces: Vec::new(),
        };
        for (name, image) in new.textures.iter().zip(textures(&new, media)) {
            let texture = self.device.create_texture_with_data(
                &self.queue,
                &wgpu::TextureDescriptor {
                    label: Some(&name.name),
                    size: wgpu::Extent3d {
                        width: image.width(),
                        height: image.height(),
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: FORMAT,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                image.bytes(),
            );
            let bound = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(&name.name),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(
                            &texture.create_view(&Default::default()),
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
            self.textures.insert(name.clone(), bound);
        }
    }
}

fn bytes(numbers: &[f32]) -> Vec<u8> {
    numbers.iter().flat_map(|n| n.to_le_bytes()).collect()
}

/// A picture to draw into.
fn target(
    device: &wgpu::Device,
    [width, height]: [u32; 2],
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("picture"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

/// The corners of every face's two triangles, in the order they are to be
/// drawn: what is seen through goes last, the farthest first.
fn arrange(mesh: &Mesh, camera: &Camera, [width, height]: [u32; 2]) -> (Vec<f32>, Vec<Run>) {
    let projection = camera.projection(width, height);
    let distance = |face: &Face| {
        let seen = face.corners.map(|c| projection.view(c.position));
        let middle: [f32; 3] =
            std::array::from_fn(|a| seen.iter().map(|c| c[a]).sum::<f32>() / 4.0);
        middle.iter().map(|v| v * v).sum::<f32>()
    };
    let (mut through, mut solid): (Vec<&Face>, Vec<&Face>) = mesh
        .faces
        .iter()
        .partition(|face| face.alpha == AlphaMode::Blend);
    through.sort_by(|a, b| distance(b).total_cmp(&distance(a)));
    // depth sorts out the solid ones, so those drawn alike go together
    solid.sort_by_key(|face| (face.texture, face.backface_culling));
    let mut corners = Vec::new();
    let mut runs: Vec<Run> = Vec::new();
    let mut count = 0;
    for face in solid.into_iter().chain(through) {
        let [mut a, mut b, mut c, mut d] = face.corners;
        if face.other_diagonal {
            [a, b, c, d] = [b, c, d, a];
        }
        for corner in [a, b, c, a, c, d] {
            let p = corner.position;
            corners.extend([p.x, p.y, p.z]);
            corners.extend(corner.uv);
            corners.extend(corner.color);
        }
        let kind = Kind {
            alpha: face.alpha,
            culled: face.backface_culling,
        };
        match runs.last_mut() {
            Some(run) if run.kind == kind && run.texture == face.texture => run.corners.end += 6,
            _ => runs.push(Run {
                kind,
                texture: face.texture,
                corners: count..count + 6,
            }),
        }
        count += 6;
    }
    (corners, runs)
}

#[cfg(test)]
mod tests {
    use ferris_luanti::proto::content::AlphaMode;
    use ferris_luanti::proto::wire::V3f;
    use ferris_luanti_render::canvas::Vertex;
    use ferris_luanti_render::image::Image;
    use ferris_luanti_render::picture;
    use ferris_luanti_render::scene::{Face, Frame, Texture};

    use super::*;

    const SIZE: [u32; 2] = [160, 100];
    const SKY: Rgba = [10, 20, 30, 255];

    /// A card to draw on, if this machine has one that can be used without a
    /// window. DirectX is left out: with no window it crashes on some cards.
    fn card() -> Option<(wgpu::Device, wgpu::Queue)> {
        let mut described = wgpu::InstanceDescriptor::new_without_display_handle();
        described.backends = wgpu::Backends::VULKAN | wgpu::Backends::GL | wgpu::Backends::METAL;
        let instance = wgpu::Instance::new(described);
        pollster::block_on(async {
            let adapter = instance
                .request_adapter(&wgpu::RequestAdapterOptions::default())
                .await
                .ok()?;
            adapter
                .request_device(&wgpu::DeviceDescriptor::default())
                .await
                .ok()
        })
    }

    fn media(name: &str) -> Option<Vec<u8>> {
        let mut image = Image::new(2, 2, [200, 100, 50, 255]);
        match name {
            // four colors
            "quarters.png" => {
                image.set_pixel(1, 0, [0, 255, 0, 255]);
                image.set_pixel(0, 1, [0, 0, 255, 255]);
                image.set_pixel(1, 1, [255, 255, 0, 255]);
            }
            "holes.png" => {
                image.set_pixel(1, 0, [0, 0, 0, 0]);
                image.set_pixel(0, 1, [0, 0, 0, 0]);
            }
            "glass.png" => image = Image::new(1, 1, [0, 0, 255, 100]),
            "red.png" => image = Image::new(1, 1, [255, 0, 0, 100]),
            _ => return None,
        }
        Some(image.to_png())
    }

    /// A square facing the camera at yaw 0, from its top left clockwise.
    fn square([x, y, z]: [f32; 3], half: f32, texture: usize, alpha: AlphaMode) -> Face {
        let corners = [(-1.0, 1.0), (1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)];
        let uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        Face {
            corners: std::array::from_fn(|i| Vertex {
                position: V3f {
                    x: x + corners[i].0 * half,
                    y: y + corners[i].1 * half,
                    z,
                },
                uv: uv[i],
                color: [1.0, 0.8, 0.6],
            }),
            texture,
            backface_culling: true,
            alpha,
            other_diagonal: false,
        }
    }

    /// Something of everything the rules cover.
    fn mesh() -> Mesh {
        let textures = [
            "quarters.png",
            "holes.png",
            "glass.png",
            "red.png",
            "no.png",
        ]
        .map(|name| Texture {
            name: name.into(),
            frame: Frame::Whole,
        })
        .to_vec();
        let mut behind = square([-3.0, 2.0, 8.0], 1.0, 0, AlphaMode::Opaque);
        behind.corners.reverse();
        let mut both_sides = behind.clone();
        both_sides.backface_culling = false;
        for corner in &mut both_sides.corners {
            corner.position.x += 6.0;
        }
        // a floor that runs from behind the eye to far ahead
        let mut floor = square([0.0, 0.0, 0.0], 1.0, 0, AlphaMode::Opaque);
        for (corner, [x, z]) in
            floor
                .corners
                .iter_mut()
                .zip([[-2.0, 12.0], [2.0, 12.0], [2.0, -3.0], [-2.0, -3.0]])
        {
            corner.position = V3f { x, y: -2.0, z };
        }
        Mesh {
            textures,
            faces: vec![
                floor,
                // nearer ones first, so that it is depth that hides
                square([0.0, 0.0, 5.0], 1.0, 0, AlphaMode::Opaque),
                square([0.5, 0.5, 6.0], 1.5, 1, AlphaMode::Clip),
                square([0.0, 0.0, 9.0], 3.0, 4, AlphaMode::Opaque),
                // seen through, the nearer one first
                square([0.0, 0.5, 3.0], 0.6, 2, AlphaMode::Blend),
                square([0.4, 0.3, 4.0], 0.8, 3, AlphaMode::Blend),
                behind,
                both_sides,
            ],
        }
    }

    /// The picture's bytes, brought back from the card.
    fn read(device: &wgpu::Device, queue: &wgpu::Queue, picture: &wgpu::Texture) -> Vec<u8> {
        let (width, height) = (picture.width(), picture.height());
        let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row * height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            picture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            picture.size(),
        );
        queue.submit([encoder.finish()]);
        buffer.map_async(wgpu::MapMode::Read, .., |mapped| mapped.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let bytes = buffer.get_mapped_range(..);
        bytes
            .chunks(row as usize)
            .flat_map(|line| &line[..width as usize * 4])
            .copied()
            .collect()
    }

    #[test]
    fn the_card_draws_what_the_processor_draws() {
        let Some((device, queue)) = card() else {
            eprintln!("no graphics card to test with: skipped");
            return;
        };
        let mesh = mesh();
        let mut painter = Painter::new(&device, &queue);
        let eye = V3f {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        // straight on, and turned
        for (yaw, pitch) in [(0.0, 0.0), (20.0, 15.0)] {
            let mut camera = Camera::at(eye);
            (camera.yaw, camera.pitch) = (yaw, pitch);
            let expected = picture::take(&mesh, &camera, SIZE[0], SIZE[1], SKY, media);
            // twice: the second time with the textures kept
            for _ in 0..2 {
                let painted = painter.paint(&mesh, &camera, SIZE, SKY, &mut media);
                let got = read(&device, &queue, &painted);
                let wrong = got
                    .chunks(4)
                    .zip(expected.bytes().chunks(4))
                    .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 2))
                    .count();
                // pixels right on an edge may go either way
                assert!(wrong < 160, "{wrong} pixels differ at yaw {yaw}");
            }
        }
    }
}
