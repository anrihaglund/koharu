//! The coverage mask of the brush strokes not yet shown by a frame.
//!
//! The mask keeps what it holds between frames and only rasterizes the points added since the
//! last one, so a frame costs the same however long the stroke is.

use vello::{kurbo::Affine, wgpu};

const SHADER: &str = r#"
struct Stroke {
    linear: vec4<f32>,
    translation_target: vec4<f32>,
    page_scale: vec4<f32>,
    color: vec4<f32>,
}

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) ends: vec4<f32>,
    @location(1) @interpolate(flat) radius: f32,
}

@group(0) @binding(0) var<uniform> stroke: Stroke;

fn device_point(page: vec2<f32>) -> vec2<f32> {
    return mat2x2<f32>(stroke.linear.xy, stroke.linear.zw) * page + stroke.translation_target.xy;
}

// One quad around each segment, turned along it.
@vertex
fn vertex(
    @builtin(vertex_index) index: u32,
    @location(0) ends: vec4<f32>,
    @location(1) radius: f32,
) -> VertexOutput {
    let corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(-1.0, 1.0),
        vec2<f32>(-1.0, 1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
    );
    let from_point = device_point(ends.xy);
    let to_point = device_point(ends.zw);
    let device_radius = radius * stroke.page_scale.z;
    let delta = to_point - from_point;
    var along = vec2<f32>(1.0, 0.0);
    if dot(delta, delta) > 0.000001 {
        along = normalize(delta);
    }
    let across = vec2<f32>(-along.y, along.x);
    let corner = corners[index];
    var end = from_point;
    if corner.x > 0.0 {
        end = to_point;
    }
    let screen = end + (along * corner.x + across * corner.y) * (device_radius + 1.0);
    let size = stroke.translation_target.zw;
    var output: VertexOutput;
    output.position = vec4<f32>(
        screen.x / size.x * 2.0 - 1.0,
        1.0 - screen.y / size.y * 2.0,
        0.0,
        1.0,
    );
    output.ends = vec4<f32>(from_point, to_point);
    output.radius = device_radius;
    return output;
}

@fragment
fn fragment(input: VertexOutput) -> @location(0) vec4<f32> {
    let point = input.position.xy;
    let delta = input.ends.zw - input.ends.xy;
    let length_squared = max(dot(delta, delta), 0.000001);
    let t = clamp(dot(point - input.ends.xy, delta) / length_squared, 0.0, 1.0);
    let distance_to_segment = distance(point, input.ends.xy + delta * t);
    var coverage = clamp(input.radius - distance_to_segment + 0.5, 0.0, min(1.0, 2.0 * input.radius));
    // The stroke never leaves the page.
    let low = stroke.translation_target.xy;
    let high = device_point(stroke.page_scale.xy);
    let inside = clamp(min(point - low, high - point) + 0.5, vec2<f32>(0.0), vec2<f32>(1.0));
    coverage = coverage * inside.x * inside.y;
    return vec4<f32>(stroke.color.rgb * coverage, coverage);
}
"#;

const UNIFORM_FLOATS: usize = 16;
const SEGMENT_FLOATS: usize = 5;
const SEGMENT_BYTES: u64 = (SEGMENT_FLOATS * size_of::<f32>()) as u64;

/// A point of the stroke in page coordinates, with the brush diameter there. The segment
/// leading to it has that diameter too.
#[derive(Clone, Copy, Debug)]
pub struct BrushSample {
    pub x: f64,
    pub y: f64,
    pub diameter: f32,
}

/// Everything that, when it changes, makes every stroke be drawn again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrushView {
    /// Tells one list of strokes from the next: under one value, strokes are only added
    /// after the last one, and only the last one grows.
    pub strokes: u64,
    /// Page to target: a uniform scale and a translation.
    pub camera: Affine,
    pub page: (u32, u32),
    pub color: [u8; 3],
}

pub(crate) struct BrushMask {
    pipeline: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    segments: wgpu::Buffer,
    segment_capacity: u64,
    target: Option<Target>,
}

struct Target {
    size: (u32, u32),
    view: wgpu::TextureView,
    drawn: BrushView,
    /// How many of the strokes' points the texture holds.
    points: usize,
}

impl BrushMask {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("koharu brush bind group layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("koharu brush pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("koharu brush shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        // The union of the segments: overlapping edges must not add up.
        let union = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Max,
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("koharu brush pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: SEGMENT_BYTES,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32],
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: Some(wgpu::BlendState {
                        color: union,
                        alpha: union,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("koharu brush uniforms"),
            size: (UNIFORM_FLOATS * size_of::<f32>()) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("koharu brush bind group"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });
        let segment_capacity = 256;
        Self {
            pipeline,
            uniforms,
            bind_group,
            segments: segment_buffer(device, segment_capacity),
            segment_capacity,
            target: None,
        }
    }

    /// The mask, once a stroke has been painted into it.
    pub(crate) fn view(&self) -> Option<&wgpu::TextureView> {
        self.target.as_ref().map(|target| &target.view)
    }

    /// Brings the mask up to date with `strokes`, skipping what it already holds. Returns
    /// whether the texture was replaced, which invalidates what was bound to it.
    pub(crate) fn paint(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        brush: BrushView,
        strokes: &[&[BrushSample]],
    ) -> bool {
        if size.0 == 0 || size.1 == 0 {
            return false;
        }
        let replaced = self
            .target
            .as_ref()
            .is_none_or(|target| target.size != size);
        if replaced {
            self.target = Some(Target::new(device, size, brush));
        }
        let target = self.target.as_mut().expect("brush target created above");
        let restart = replaced || target.drawn != brush;
        let total = strokes.iter().map(|stroke| stroke.len()).sum();
        if restart {
            target.drawn = brush;
            target.points = 0;
        } else if total == target.points {
            return false;
        }

        let mut bytes = Vec::new();
        let mut count = 0u32;
        let mut drawn = target.points;
        for stroke in strokes {
            for index in drawn.min(stroke.len())..stroke.len() {
                // A stroke's first point is a segment of no length.
                let from = stroke[index.saturating_sub(1)];
                let point = stroke[index];
                for value in [
                    from.x as f32,
                    from.y as f32,
                    point.x as f32,
                    point.y as f32,
                    point.diameter * 0.5,
                ] {
                    bytes.extend_from_slice(&value.to_ne_bytes());
                }
                count += 1;
            }
            drawn = drawn.saturating_sub(stroke.len());
        }
        target.points = total;

        if u64::from(count) > self.segment_capacity {
            self.segment_capacity = u64::from(count).next_power_of_two();
            self.segments = segment_buffer(device, self.segment_capacity);
        }
        if count > 0 {
            queue.write_buffer(&self.segments, 0, &bytes);
        }
        if restart {
            let [a, b, c, d, e, f] = brush.camera.as_coeffs();
            let color = |channel: u8| f32::from(channel) / 255.0;
            let values: [f32; UNIFORM_FLOATS] = [
                a as f32,
                b as f32,
                c as f32,
                d as f32,
                e as f32,
                f as f32,
                size.0 as f32,
                size.1 as f32,
                brush.page.0 as f32,
                brush.page.1 as f32,
                brush.camera.determinant().abs().sqrt() as f32,
                0.0,
                color(brush.color[0]),
                color(brush.color[1]),
                color(brush.color[2]),
                1.0,
            ];
            let bytes: Vec<u8> = values
                .iter()
                .flat_map(|value| value.to_ne_bytes())
                .collect();
            queue.write_buffer(&self.uniforms, 0, &bytes);
        }

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("koharu brush encoder"),
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("koharu brush pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: if restart {
                            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                        } else {
                            wgpu::LoadOp::Load
                        },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if count > 0 {
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &self.bind_group, &[]);
                pass.set_vertex_buffer(0, self.segments.slice(..));
                pass.draw(0..6, 0..count);
            }
        }
        queue.submit([encoder.finish()]);
        replaced
    }
}

impl Target {
    fn new(device: &wgpu::Device, size: (u32, u32), brush: BrushView) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("koharu brush mask"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        Self {
            size,
            view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
            drawn: brush,
            points: 0,
        }
    }
}

fn segment_buffer(device: &wgpu::Device, segments: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("koharu brush segments"),
        size: segments * SEGMENT_BYTES,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}
