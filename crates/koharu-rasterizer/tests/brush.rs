#![cfg(feature = "native")]

use std::{collections::HashMap, sync::Arc};

use koharu_rasterizer::{
    Bounds, BrushSample, BrushView, CompositionCommand, DrawMask, GpuCompositor, LayerId,
    LayerKind, Point, PreparedContent, PreparedFrame, PreparedFrameBundle, PreparedLayer,
    PreparedRaster, PreparedRasterTile, PreparedResource, Presentation, Revision,
};
use vello::{
    AaSupport, RendererOptions, Scene,
    kurbo::{Affine, Rect},
    peniko::{Color, Fill},
    wgpu,
};

const WIDTH: u32 = 128;
const HEIGHT: u32 = 64;
const PURPLE: [u8; 3] = [168, 85, 247];

struct Canvas {
    device: wgpu::Device,
    queue: wgpu::Queue,
    vello: vello::Renderer,
    compositor: GpuCompositor,
    target: wgpu::Texture,
}

impl Canvas {
    fn new() -> Self {
        let (device, queue) = pollster::block_on(async {
            let adapter = wgpu::util::initialize_adapter_from_env_or_default(
                &wgpu::Instance::default(),
                None,
            )
            .await
            .unwrap();
            adapter
                .request_device(&wgpu::DeviceDescriptor {
                    required_limits: adapter.limits(),
                    ..Default::default()
                })
                .await
                .unwrap()
        });
        let vello = vello::Renderer::new(
            &device,
            RendererOptions {
                antialiasing_support: AaSupport::area_only(),
                ..Default::default()
            },
        )
        .unwrap();
        let compositor = GpuCompositor::new(&device);
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: WIDTH,
                height: HEIGHT,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        Self {
            device,
            queue,
            vello,
            compositor,
            target,
        }
    }

    fn paint(&mut self, view: BrushView, points: &[BrushSample]) {
        self.paint_strokes(view, &[points]);
    }

    fn paint_strokes(&mut self, view: BrushView, strokes: &[&[BrushSample]]) {
        self.compositor
            .paint_brush(&self.device, &self.queue, (WIDTH, HEIGHT), view, strokes);
    }

    fn render(&mut self, commands: &[CompositionCommand]) -> Vec<u8> {
        let view = self.target.create_view(&Default::default());
        self.compositor
            .render(
                &self.device,
                &self.queue,
                &mut self.vello,
                &view,
                (WIDTH, HEIGHT),
                commands,
                [0; 4],
                [0, 0, WIDTH, HEIGHT],
            )
            .unwrap();
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(WIDTH * HEIGHT * 4),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            self.target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(WIDTH * 4),
                    rows_per_image: None,
                },
            },
            self.target.size(),
        );
        self.queue.submit([encoder.finish()]);
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, Result::unwrap);
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        readback.slice(..).get_mapped_range().unwrap().to_vec()
    }
}

fn pixel(pixels: &[u8], x: u32, y: u32) -> [u8; 4] {
    let start = ((y * WIDTH + x) * 4) as usize;
    pixels[start..start + 4].try_into().unwrap()
}

fn view(strokes: u64) -> BrushView {
    BrushView {
        strokes,
        camera: Affine::IDENTITY,
        page: (WIDTH, HEIGHT),
        color: PURPLE,
    }
}

fn sample(x: f64, y: f64, diameter: f32) -> BrushSample {
    BrushSample { x, y, diameter }
}

const MASK: [CompositionCommand; 1] = [CompositionCommand::Brush { opacity: 1.0 }];

#[test]
fn a_stroke_painted_in_parts_matches_one_painted_at_once() {
    // Long enough to outgrow the first segment buffer, with the size changing on the way.
    let points: Vec<_> = (0..600)
        .map(|index| {
            let t = f64::from(index) / 600.0;
            sample(
                8.0 + 110.0 * t,
                32.0 + 20.0 * (t * 20.0).sin(),
                if index < 300 { 6.0 } else { 14.0 },
            )
        })
        .collect();
    let mut parts = Canvas::new();
    for end in [1, 2, 2, 40, 41, 599, 600] {
        parts.paint(view(1), &points[..end]);
    }
    let mut whole = Canvas::new();
    whole.paint(view(1), &points);
    assert_eq!(parts.render(&MASK), whole.render(&MASK));

    // The next stroke starts from an empty mask.
    parts.paint(view(2), &[sample(64.0, 4.0, 4.0)]);
    let pixels = parts.render(&MASK);
    assert_eq!(pixel(&pixels, 64, 4)[3], 255);
    assert_eq!(pixel(&pixels, 8, 32)[3], 0);
}

#[test]
fn separate_strokes_are_not_joined_however_they_are_added() {
    let first = [sample(10.0, 10.0, 8.0), sample(30.0, 10.0, 8.0)];
    let second = [sample(100.0, 50.0, 8.0), sample(120.0, 50.0, 8.0)];
    let mut parts = Canvas::new();
    parts.paint(view(1), &first[..1]);
    parts.paint(view(1), &first);
    parts.paint_strokes(view(1), &[&first, &second[..1]]);
    parts.paint_strokes(view(1), &[&first, &second]);
    let pixels = parts.render(&MASK);
    assert_eq!(pixel(&pixels, 20, 10)[3], 255);
    assert_eq!(pixel(&pixels, 110, 50)[3], 255);
    assert_eq!(pixel(&pixels, 65, 30)[3], 0);
    let mut whole = Canvas::new();
    whole.paint_strokes(view(1), &[&first, &second]);
    assert_eq!(whole.render(&MASK), pixels);
}

#[test]
fn segments_are_round_capped_stay_on_the_page_and_do_not_add_up() {
    let mut canvas = Canvas::new();
    let brush = BrushView {
        page: (100, HEIGHT),
        ..view(1)
    };
    // Out and back along the same line, then past the page edge.
    let points = [
        sample(20.0, 20.0, 10.0),
        sample(60.0, 20.0, 10.0),
        sample(20.0, 20.0, 10.0),
        sample(20.0, 45.0, 10.0),
        sample(100.0, 45.0, 10.0),
    ];
    canvas.paint(brush, &points);
    let pixels = canvas.render(&[CompositionCommand::Brush { opacity: 0.5 }]);

    let body = pixel(&pixels, 40, 20);
    assert!((127..=128).contains(&body[3]), "{body:?}");
    assert!((83..=85).contains(&body[0]), "{body:?}");
    // The line drawn twice, and its antialiased edge, are no stronger than drawn once.
    assert_eq!(pixel(&pixels, 30, 20), body);
    assert_eq!(pixel(&pixels, 40, 25), pixel(&pixels, 80, 50));
    assert_eq!(pixel(&pixels, 40, 27)[3], 0);
    // The cap reaches half a diameter past the end, round rather than square.
    assert!(pixel(&pixels, 63, 20)[3] > 0);
    assert_eq!(pixel(&pixels, 64, 24)[3], 0);
    assert!(pixel(&pixels, 99, 45)[3] > 0);
    assert_eq!(pixel(&pixels, 101, 45)[3], 0);
}

#[test]
fn a_moved_camera_redraws_the_whole_stroke() {
    let mut canvas = Canvas::new();
    let points = [sample(10.0, 10.0, 8.0), sample(30.0, 10.0, 8.0)];
    canvas.paint(view(1), &points);
    let moved = BrushView {
        camera: Affine::translate((20.0, 8.0)) * Affine::scale(2.0),
        ..view(1)
    };
    canvas.paint(moved, &points);
    let pixels = canvas.render(&MASK);
    assert_eq!(pixel(&pixels, 12, 10)[3], 0);
    assert_eq!(pixel(&pixels, 60, 28)[3], 255);
    // Twice the zoom, twice the width.
    assert_eq!(pixel(&pixels, 60, 34)[3], 255);
    assert_eq!(pixel(&pixels, 60, 37)[3], 0);
}

#[test]
fn the_mask_cuts_only_the_batches_that_erase() {
    let fill = |color: Color| {
        let mut scene = Box::new(Scene::new());
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            color,
            None,
            &Rect::new(0.0, 0.0, f64::from(WIDTH), f64::from(HEIGHT)),
        );
        scene
    };
    let mut canvas = Canvas::new();
    canvas.paint(view(1), &[sample(32.0, 32.0, 16.0)]);
    let pixels = canvas.render(&[
        CompositionCommand::Vector(fill(Color::from_rgba8(255, 0, 0, 255))),
        CompositionCommand::ErasedVector(fill(Color::from_rgba8(0, 0, 255, 255))),
    ]);
    assert_eq!(pixel(&pixels, 32, 32), [255, 0, 0, 255]);
    assert_eq!(pixel(&pixels, 96, 32), [0, 0, 255, 255]);
}

/// A frame of one opaque green raster layer covering the target.
fn raster_commands() -> Vec<CompositionCommand> {
    let resource =
        PreparedResource::encoded_raster(WIDTH, HEIGHT, "image/png", Arc::from(&b"green"[..]))
            .unwrap();
    let source = resource.id();
    let (width, height) = (WIDTH as f32, HEIGHT as f32);
    let bounds = Bounds {
        x: 0.0,
        y: 0.0,
        width,
        height,
    };
    let frame = PreparedFrameBundle {
        frame: PreparedFrame {
            revision: Revision::new(1),
            page: LayerId::from_bytes([1; 16]),
            width: WIDTH,
            height: HEIGHT,
            origin: (0, 0),
            normalization: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            layers: vec![PreparedLayer {
                id: LayerId::from_bytes([2; 16]),
                geometry: [(0, 0), (WIDTH, 0), (WIDTH, HEIGHT), (0, HEIGHT)]
                    .map(|(x, y)| Point {
                        x: f64::from(x),
                        y: f64::from(y),
                    })
                    .to_vec(),
                bounds,
                local_bounds: bounds,
                presentation: Presentation {
                    visible: true,
                    opacity: 1.0,
                },
                kind: LayerKind::Raster,
                placement: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                content: PreparedContent::Raster(PreparedRaster {
                    source,
                    width: WIDTH,
                    height: HEIGHT,
                    tiles: vec![PreparedRasterTile {
                        x: 0,
                        y: 0,
                        width: WIDTH,
                        height: HEIGHT,
                        gutter: [0; 4],
                    }],
                }),
                element_frame: None,
            }],
        },
        resources: vec![resource],
    }
    .into_frame_with_raster_sources(&HashMap::from([(
        source,
        Arc::from([0, 255, 0, 255].repeat((WIDTH * HEIGHT) as usize)),
    )]))
    .unwrap();
    frame.composition_commands(1)
}

#[test]
fn the_mask_cuts_an_erasing_raster_layer() {
    let mut commands = raster_commands();
    let CompositionCommand::Raster(draw) = &mut commands[0] else {
        panic!("the frame is one raster layer");
    };
    draw.mask = DrawMask::Cut;
    let mut canvas = Canvas::new();
    canvas.paint(view(1), &[sample(32.0, 32.0, 16.0)]);
    let pixels = canvas.render(&commands);
    assert_eq!(pixel(&pixels, 32, 32)[3], 0);
    assert_eq!(pixel(&pixels, 96, 32), [0, 255, 0, 255]);
}

/// The Clone Brush previews its copy: a moved layer, shown only where the stroke is.
#[test]
fn the_mask_shows_a_kept_raster_layer_only_inside_it() {
    let mut commands = raster_commands();
    let CompositionCommand::Raster(draw) = &mut commands[0] else {
        panic!("the frame is one raster layer");
    };
    draw.mask = DrawMask::Keep;
    draw.transform = Affine::translate((-64.0, 0.0));
    let mut canvas = Canvas::new();
    assert_eq!(pixel(&canvas.render(&commands), 32, 32)[3], 0);
    canvas.paint(view(1), &[sample(32.0, 32.0, 16.0)]);
    let pixels = canvas.render(&commands);
    assert_eq!(pixel(&pixels, 32, 32), [0, 255, 0, 255]);
    assert_eq!(pixel(&pixels, 4, 4)[3], 0);
}
