//! Retained Vello frame compiled from portable display data.

use std::{collections::HashMap, sync::Arc};

use vello::{
    FontEmbolden, Glyph, Scene,
    kurbo::{
        Affine, BezPath, Cap, Circle, Diagonal2, Join, Point as KurboPoint, Rect, Shape, Stroke,
        expand_path,
    },
    peniko::{
        BlendMode, Blob, Color, Compose, Fill, FontData, ImageAlphaType, ImageBrush, ImageData,
        ImageFormat, Mix,
    },
};

use skrifa::{
    FontRef, GlyphId, MetadataProvider,
    instance::{LocationRef, NormalizedCoord, Size},
    outline::DrawSettings,
};

use crate::{
    Bounds, BrushRun, CompositionCommand, DrawMask, Error, FillRule, LayerId, LayerKind,
    PathElement, PreparedContent, PreparedElementFrame, PreparedErase, PreparedEraseStroke,
    PreparedFrame, PreparedFrameBundle, PreparedFrameManifest, PreparedGlyphRun, PreparedPath,
    PreparedResource, PreparedResourceStore, PreparedScene, PreparedSceneCommand, Presentation,
    RasterDraw, ResourceId, Result, Revision,
    warp::{OutlinePath, glyph_to_layer},
};

#[derive(Clone)]
pub struct Frame(Arc<FrameData>);

struct FrameData {
    revision: Revision,
    page: LayerId,
    width: u32,
    height: u32,
    origin: (i32, i32),
    normalization: Affine,
    layers: Arc<[Layer]>,
    layer_index: HashMap<LayerId, usize>,
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Frame")
            .field("revision", &self.revision())
            .field("page", &self.page())
            .field("size", &self.size())
            .field("origin", &self.origin())
            .field("layers", &self.layers())
            .finish_non_exhaustive()
    }
}

impl Frame {
    #[must_use]
    pub fn revision(&self) -> Revision {
        self.0.revision
    }

    #[must_use]
    pub fn page(&self) -> LayerId {
        self.0.page
    }

    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        (self.0.width, self.0.height)
    }

    #[must_use]
    pub fn origin(&self) -> (i32, i32) {
        self.0.origin
    }

    #[must_use]
    pub fn normalization(&self) -> Affine {
        self.0.normalization
    }

    #[must_use]
    pub fn layers(&self) -> &[Layer] {
        &self.0.layers
    }

    #[must_use]
    pub fn layer(&self, id: LayerId) -> Option<&Layer> {
        self.0
            .layer_index
            .get(&id)
            .map(|index| &self.0.layers[*index])
    }

    /// Builds the ordered composition used by native headless rasterization.
    #[must_use]
    pub fn composition_commands(&self, scale: u32) -> Vec<CompositionCommand> {
        let outer = Affine::scale(f64::from(scale.max(1))) * self.normalization();
        let mut commands = Vec::new();
        let mut vectors = Scene::new();
        let mut vectors_pending = false;
        for layer in self.layers() {
            let presentation = layer.presentation();
            if let Some(image) = layer.raster_image() {
                if vectors_pending {
                    commands.push(CompositionCommand::Vector(Box::new(std::mem::replace(
                        &mut vectors,
                        Scene::new(),
                    ))));
                    vectors_pending = false;
                }
                if presentation.visible
                    && presentation.opacity.is_finite()
                    && presentation.opacity > 0.0
                {
                    commands.push(CompositionCommand::Raster(RasterDraw {
                        image: image.clone(),
                        transform: outer * layer.placement(),
                        opacity: presentation.opacity.clamp(0.0, 1.0),
                        mask: DrawMask::None,
                    }));
                }
            } else {
                layer.append_vector_with_presentation(&mut vectors, Some(outer), presentation);
                vectors_pending |= presentation.visible
                    && presentation.opacity.is_finite()
                    && presentation.opacity > 0.0;
            }
        }
        if vectors_pending {
            commands.push(CompositionCommand::Vector(Box::new(vectors)));
        }
        commands
    }
}

#[derive(Clone)]
pub struct Layer(Arc<LayerData>);

struct LayerData {
    id: LayerId,
    geometry: Arc<[crate::Point]>,
    bounds: Bounds,
    local_bounds: Bounds,
    presentation: Presentation,
    kind: LayerKind,
    placement: Affine,
    scene: Arc<Scene>,
    image: Option<RasterImage>,
    element_frame: Option<PreparedElementFrame>,
    warp_source: Option<Arc<WarpSource>>,
}

/// What a text layer needs to be drawn again under a different warp mesh.
struct WarpSource {
    scene: PreparedScene,
    fonts: HashMap<ResourceId, PreparedResource>,
}

impl std::fmt::Debug for Layer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Layer")
            .field("id", &self.id())
            .field("bounds", &self.bounds())
            .field("presentation", &self.presentation())
            .field("kind", &self.kind())
            .finish_non_exhaustive()
    }
}

impl Layer {
    #[must_use]
    pub fn id(&self) -> LayerId {
        self.0.id
    }

    #[must_use]
    pub fn geometry(&self) -> &[crate::Point] {
        &self.0.geometry
    }

    #[must_use]
    pub fn bounds(&self) -> Bounds {
        self.0.bounds
    }

    #[must_use]
    pub fn presentation(&self) -> Presentation {
        self.0.presentation
    }

    #[must_use]
    pub fn kind(&self) -> LayerKind {
        self.0.kind
    }

    #[must_use]
    pub fn placement(&self) -> Affine {
        self.0.placement
    }

    #[must_use]
    pub fn raster_image(&self) -> Option<&RasterImage> {
        self.0.image.as_ref()
    }

    #[must_use]
    pub fn element_frame(&self) -> Option<PreparedElementFrame> {
        self.0.element_frame
    }

    /// Whether [`Layer::with_warp`] can bend this layer's text.
    #[must_use]
    pub fn is_warpable(&self) -> bool {
        self.0.warp_source.is_some()
    }

    /// This erased text layer with part of its cut taken back along `runs`, in
    /// layout coordinates. Previews the restoring brush without a new frame.
    /// `None` when nothing is erased from the layer.
    pub fn with_restored(&self, runs: &[BrushRun]) -> Result<Option<Layer>> {
        let Some(source) = self.0.warp_source.as_ref() else {
            return Ok(None);
        };
        let mut prepared = source.scene.clone();
        let Some(erase) = prepared
            .commands
            .iter_mut()
            .find_map(|command| match command {
                PreparedSceneCommand::Erase(erase) => Some(erase),
                _ => None,
            })
        else {
            return Ok(None);
        };
        let to_stroke = (self.0.placement * Affine::new(erase.transform)).inverse();
        erase.strokes.extend(runs.iter().map(|(diameter, points)| {
            PreparedEraseStroke {
                restore: true,
                diameter: *diameter,
                points: points
                    .iter()
                    .map(|&(x, y)| {
                        let point = to_stroke * KurboPoint::new(x, y);
                        [point.x as f32, point.y as f32]
                    })
                    .collect(),
            }
        }));
        let resources = source
            .fonts
            .iter()
            .map(|(id, font)| (*id, font))
            .collect::<HashMap<_, _>>();
        let scene = compile_scene(&prepared, &resources, &mut HashMap::new())?;
        Ok(Some(Layer(Arc::new(LayerData {
            id: self.0.id,
            geometry: Arc::clone(&self.0.geometry),
            bounds: self.0.bounds,
            local_bounds: self.0.local_bounds,
            presentation: self.0.presentation,
            kind: self.0.kind,
            placement: self.0.placement,
            scene: Arc::new(scene),
            image: None,
            element_frame: self.0.element_frame,
            warp_source: self.0.warp_source.clone(),
        }))))
    }

    /// This text layer drawn with every glyph run bent by `warp` instead of the
    /// mesh it was prepared with. Used to preview an edit without a new frame:
    /// the layer's bounds follow the bent text.
    pub fn with_warp(&self, warp: &crate::PreparedWarp) -> Result<Layer> {
        warp.validate()?;
        let source = self
            .0
            .warp_source
            .as_ref()
            .ok_or_else(|| Error::invalid("layer has no text to warp"))?;
        let mut prepared = source.scene.clone();
        let warp = Arc::new(warp.clone());
        for command in &mut prepared.commands {
            if let PreparedSceneCommand::GlyphRun(run) = command {
                run.warp = Some(Arc::clone(&warp));
            }
        }
        let resources = source
            .fonts
            .iter()
            .map(|(id, font)| (*id, font))
            .collect::<HashMap<_, _>>();
        let (scene, bounds) =
            compile_scene_with_warped_bounds(&prepared, &resources, &mut HashMap::new())?;
        let mut data = LayerData {
            id: self.0.id,
            geometry: Arc::clone(&self.0.geometry),
            bounds: self.0.bounds,
            local_bounds: self.0.local_bounds,
            presentation: self.0.presentation,
            kind: self.0.kind,
            placement: self.0.placement,
            scene: Arc::new(scene),
            image: None,
            element_frame: self.0.element_frame,
            warp_source: self.0.warp_source.clone(),
        };
        if let Some(bounds) = bounds {
            // One pixel of room for antialiasing at the edge.
            let local = bounds.inflate(1.0, 1.0);
            data.local_bounds = Bounds {
                x: local.x0 as f32,
                y: local.y0 as f32,
                width: local.width() as f32,
                height: local.height() as f32,
            };
            let page = self.0.placement.transform_rect_bbox(local);
            data.bounds = Bounds {
                x: page.x0 as f32,
                y: page.y0 as f32,
                width: page.width() as f32,
                height: page.height() as f32,
            };
        }
        Ok(Layer(Arc::new(data)))
    }

    pub fn append_vector_with_presentation(
        &self,
        scene: &mut Scene,
        transform: Option<Affine>,
        presentation: Presentation,
    ) {
        if self.raster_image().is_some()
            || !presentation.visible
            || !presentation.opacity.is_finite()
            || presentation.opacity <= 0.0
        {
            return;
        }
        let opacity = presentation.opacity.clamp(0.0, 1.0);
        let placement = transform.map_or(self.0.placement, |outer| outer * self.0.placement);
        if opacity < 1.0 {
            let bounds = self.0.local_bounds;
            scene.push_layer(
                Fill::NonZero,
                Mix::Normal,
                opacity,
                placement,
                &Rect::new(
                    f64::from(bounds.x),
                    f64::from(bounds.y),
                    f64::from(bounds.x + bounds.width),
                    f64::from(bounds.y + bounds.height),
                ),
            );
        }
        scene.append(&self.0.scene, Some(placement));
        if opacity < 1.0 {
            scene.pop_layer();
        }
    }
}

#[derive(Clone)]
pub struct RasterImage {
    source: ResourceId,
    width: u32,
    height: u32,
    tiles: Arc<[RasterTile]>,
    pixels: Option<Arc<[u8]>>,
}

#[derive(Clone)]
pub struct RasterTile {
    id: ResourceId,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    gutter: [u32; 4],
}

impl RasterImage {
    #[must_use]
    pub fn source(&self) -> ResourceId {
        self.source
    }

    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    #[must_use]
    pub fn tiles(&self) -> &[RasterTile] {
        &self.tiles
    }

    pub(crate) fn pixels(&self) -> Option<&Arc<[u8]>> {
        self.pixels.as_ref()
    }
}

impl RasterTile {
    #[must_use]
    pub fn id(&self) -> ResourceId {
        self.id
    }

    #[must_use]
    pub fn origin(&self) -> (u32, u32) {
        (self.x, self.y)
    }

    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    #[must_use]
    pub fn gutter(&self) -> [u32; 4] {
        self.gutter
    }

    #[must_use]
    pub const fn source_origin(&self) -> (u32, u32) {
        (self.x - self.gutter[0], self.y - self.gutter[1])
    }

    #[must_use]
    pub fn resource_size(&self) -> (u32, u32) {
        (
            self.width + self.gutter[0] + self.gutter[2],
            self.height + self.gutter[1] + self.gutter[3],
        )
    }
}

impl PreparedFrameBundle {
    pub fn into_frame_with_raster_sources(
        self,
        raster_sources: &HashMap<ResourceId, Arc<[u8]>>,
    ) -> Result<Frame> {
        self.validate()?;
        let Self { frame, resources } = self;
        let resources = resources
            .iter()
            .map(|resource| (resource.id(), resource))
            .collect::<HashMap<_, _>>();
        compile_frame(frame, &resources, Some(raster_sources))
    }
}

pub(crate) fn compile_manifest(
    manifest: &PreparedFrameManifest,
    store: &PreparedResourceStore,
) -> Result<Frame> {
    let mut resources = HashMap::with_capacity(manifest.resources.len());
    for expected in manifest.required_resources() {
        let packet = store.get(expected.id).ok_or_else(|| {
            Error::invalid(format!(
                "prepared resource {} is not installed",
                expected.id
            ))
        })?;
        if packet.resource().reference() != *expected {
            return Err(Error::invalid(format!(
                "installed prepared resource {} does not match its manifest reference",
                expected.id
            )));
        }
        resources.insert(expected.id, packet.resource());
    }
    compile_frame(manifest.frame.clone(), &resources, None)
}

fn compile_frame(
    frame: PreparedFrame,
    resources: &HashMap<ResourceId, &PreparedResource>,
    raster_sources: Option<&HashMap<ResourceId, Arc<[u8]>>>,
) -> Result<Frame> {
    let mut font_blobs = HashMap::new();
    let mut layers = Vec::with_capacity(frame.layers.len());
    let mut layer_index = HashMap::with_capacity(frame.layers.len());
    for prepared in frame.layers {
        let (scene, image) = match &prepared.content {
            PreparedContent::Raster(raster) => {
                let Some(PreparedResource::EncodedRaster { width, height, .. }) =
                    resources.get(&raster.source).copied()
                else {
                    return Err(Error::invalid(
                        "raster references a missing encoded source resource",
                    ));
                };
                if (*width, *height) != (raster.width, raster.height) {
                    return Err(Error::invalid(
                        "encoded source dimensions do not match the raster",
                    ));
                }
                let pixels = raster_sources
                    .map(|sources| {
                        sources.get(&raster.source).cloned().ok_or_else(|| {
                            Error::invalid(format!(
                                "native raster source {} is not installed",
                                raster.source
                            ))
                        })
                    })
                    .transpose()?;
                if let Some(pixels) = pixels.as_ref() {
                    let expected =
                        usize::try_from(u64::from(raster.width) * u64::from(raster.height) * 4)
                            .map_err(|_| {
                                Error::invalid("native raster byte length exceeds usize")
                            })?;
                    if pixels.len() != expected {
                        return Err(Error::invalid(
                            "native raster byte length does not match its dimensions",
                        ));
                    }
                }
                let mut tiles = Vec::with_capacity(raster.tiles.len());
                for prepared_tile in &raster.tiles {
                    tiles.push(RasterTile {
                        id: prepared_tile.id(raster.source),
                        x: prepared_tile.x,
                        y: prepared_tile.y,
                        width: prepared_tile.width,
                        height: prepared_tile.height,
                        gutter: prepared_tile.gutter,
                    });
                }
                (
                    Scene::new(),
                    Some(RasterImage {
                        source: raster.source,
                        width: raster.width,
                        height: raster.height,
                        tiles: tiles.into(),
                        pixels,
                    }),
                )
            }
            PreparedContent::Vector(prepared_scene) => (
                compile_scene(prepared_scene, resources, &mut font_blobs)?,
                None,
            ),
        };
        let warp_source = match &prepared.content {
            PreparedContent::Vector(prepared_scene) if prepared.kind == LayerKind::Text => {
                warp_source(prepared_scene, resources)
            }
            _ => None,
        };
        let layer = Layer(Arc::new(LayerData {
            id: prepared.id,
            geometry: prepared.geometry.into(),
            bounds: prepared.bounds,
            local_bounds: prepared.local_bounds,
            presentation: prepared.presentation,
            kind: prepared.kind,
            placement: Affine::new(prepared.placement),
            scene: Arc::new(scene),
            image,
            element_frame: prepared.element_frame,
            warp_source,
        }));
        layer_index.insert(layer.id(), layers.len());
        layers.push(layer);
    }
    Ok(Frame(Arc::new(FrameData {
        revision: frame.revision,
        page: frame.page,
        width: frame.width,
        height: frame.height,
        origin: frame.origin,
        normalization: Affine::new(frame.normalization),
        layers: layers.into(),
        layer_index,
    })))
}

fn compile_scene(
    prepared: &PreparedScene,
    resources: &HashMap<ResourceId, &PreparedResource>,
    font_blobs: &mut HashMap<ResourceId, Blob<u8>>,
) -> Result<Scene> {
    compile_scene_with_warped_bounds(prepared, resources, font_blobs).map(|(scene, _)| scene)
}

/// [`compile_scene`], also returning the bounds of everything drawn by warped
/// glyph runs (those are outlines, so their extent is known exactly).
fn compile_scene_with_warped_bounds(
    prepared: &PreparedScene,
    resources: &HashMap<ResourceId, &PreparedResource>,
    font_blobs: &mut HashMap<ResourceId, Blob<u8>>,
) -> Result<(Scene, Option<Rect>)> {
    let mut warped_bounds: Option<Rect> = None;
    let mut scene = Scene::new();
    // Erasing needs the layer's own drawing isolated, so it cuts nothing below.
    let erases = prepared
        .commands
        .iter()
        .any(|command| matches!(command, PreparedSceneCommand::Erase(_)));
    if erases {
        scene.push_layer(
            Fill::NonZero,
            Mix::Normal,
            1.0,
            Affine::IDENTITY,
            &EVERYWHERE,
        );
    }
    for command in &prepared.commands {
        match command {
            PreparedSceneCommand::GlyphRun(prepared) => {
                let Some(PreparedResource::Font { bytes, .. }) =
                    resources.get(&prepared.font).copied()
                else {
                    return Err(Error::invalid(
                        "glyph run references a missing font resource",
                    ));
                };
                let blob = font_blobs
                    .entry(prepared.font)
                    .or_insert_with(|| Blob::new(Arc::new(Arc::clone(bytes))))
                    .clone();
                if let Some(warp) = &prepared.warp {
                    let path = warped_glyph_run_path(prepared, bytes, warp);
                    if !path.elements().is_empty() {
                        let bounds = path.bounding_box();
                        warped_bounds =
                            Some(warped_bounds.map_or(bounds, |known| known.union(bounds)));
                    }
                    if let Some(fill) = &prepared.fill_image {
                        let image = ImageBrush::new(ImageData {
                            data: Blob::new(Arc::new(Arc::clone(&fill.rgba))),
                            format: ImageFormat::Rgba8,
                            alpha_type: ImageAlphaType::Alpha,
                            width: fill.width,
                            height: fill.height,
                        });
                        // The image is not bent: it keeps the place the unwarped run gave it.
                        let placement =
                            Affine::new(prepared.transform) * Affine::new(fill.transform);
                        scene.fill(
                            Fill::NonZero,
                            Affine::IDENTITY,
                            &image,
                            Some(placement),
                            &path,
                        );
                    } else {
                        scene.fill(
                            Fill::NonZero,
                            Affine::IDENTITY,
                            rgba(prepared.color),
                            None,
                            &path,
                        );
                    }
                    continue;
                }
                let font = FontData::new(blob, prepared.font_index);
                let mut run = scene
                    .draw_glyphs(&font)
                    .font_size(prepared.font_size)
                    .transform(Affine::new(prepared.transform))
                    .hint(prepared.hint);
                if !prepared.normalized_coords.is_empty() {
                    run = run.normalized_coords(&prepared.normalized_coords);
                }
                if let Some(transform) = prepared.glyph_transform {
                    run = run.glyph_transform(Some(Affine::new(transform)));
                }
                if prepared.embolden != [0.0, 0.0] {
                    // Round joins avoid the long miter spikes a dilated outline can otherwise
                    // produce at sharp glyph corners once the border width is large.
                    run = run.font_embolden(
                        FontEmbolden::new(Diagonal2::new(
                            f64::from(prepared.embolden[0]),
                            f64::from(prepared.embolden[1]),
                        ))
                        .with_join(Join::Round),
                    );
                }
                let glyphs = prepared.glyphs.iter().map(|glyph| Glyph {
                    id: glyph.id,
                    x: glyph.x,
                    y: glyph.y,
                });
                if let Some(fill) = &prepared.fill_image {
                    let image = ImageBrush::new(ImageData {
                        data: Blob::new(Arc::new(Arc::clone(&fill.rgba))),
                        format: ImageFormat::Rgba8,
                        alpha_type: ImageAlphaType::Alpha,
                        width: fill.width,
                        height: fill.height,
                    });
                    run.brush_transform(Some(Affine::new(fill.transform)))
                        .brush(&image)
                        .draw(Fill::NonZero, glyphs);
                } else {
                    run.brush(rgba(prepared.color)).draw(Fill::NonZero, glyphs);
                }
            }
            PreparedSceneCommand::FillPath(prepared) => {
                let path = compile_path(prepared);
                scene.fill(
                    match prepared.fill {
                        FillRule::NonZero => Fill::NonZero,
                        FillRule::EvenOdd => Fill::EvenOdd,
                    },
                    Affine::new(prepared.transform),
                    rgba(prepared.color),
                    None,
                    &path,
                );
            }
            PreparedSceneCommand::Erase(erase) => draw_erasure(&mut scene, erase),
        }
    }
    if erases {
        scene.pop_layer();
    }
    Ok((scene, warped_bounds))
}

/// A clip that holds any layer's drawing.
const EVERYWHERE: Rect = Rect::new(-1.0e5, -1.0e5, 1.0e5, 1.0e5);

/// Removes the strokes from what the current layer of `scene` holds.
fn draw_erasure(scene: &mut Scene, erase: &PreparedErase) {
    let transform = Affine::new(erase.transform);
    scene.push_layer(
        Fill::NonZero,
        BlendMode::new(Mix::Normal, Compose::DestOut),
        1.0,
        Affine::IDENTITY,
        &EVERYWHERE,
    );
    for stroke in &erase.strokes {
        // A restoring stroke removes its area from the cut made so far.
        if stroke.restore {
            scene.push_layer(
                Fill::NonZero,
                BlendMode::new(Mix::Normal, Compose::DestOut),
                1.0,
                Affine::IDENTITY,
                &EVERYWHERE,
            );
        }
        draw_erase_stroke(scene, transform, stroke);
        if stroke.restore {
            scene.pop_layer();
        }
    }
    scene.pop_layer();
}

fn draw_erase_stroke(scene: &mut Scene, transform: Affine, stroke: &PreparedEraseStroke) {
    let point = |&[x, y]: &[f32; 2]| KurboPoint::new(f64::from(x), f64::from(y));
    let Some(first) = stroke.points.first().map(point) else {
        return;
    };
    let black = rgba([0, 0, 0, 255]);
    let radius = f64::from(stroke.diameter) * 0.5;
    // The dot covers a click, and a drag that never left its first point.
    scene.fill(
        Fill::NonZero,
        transform,
        black,
        None,
        &Circle::new(first, radius),
    );
    if stroke.points.len() > 1 {
        let mut path = BezPath::new();
        path.move_to(first);
        for next in &stroke.points[1..] {
            path.line_to(point(next));
        }
        scene.stroke(
            &Stroke::new(f64::from(stroke.diameter))
                .with_caps(Cap::Round)
                .with_join(Join::Round),
            transform,
            black,
            None,
            &path,
        );
    }
}

/// Keeps what is needed to bend `scene`'s text again, or `None` when it draws no
/// glyphs.
fn warp_source(
    scene: &PreparedScene,
    resources: &HashMap<ResourceId, &PreparedResource>,
) -> Option<Arc<WarpSource>> {
    let mut fonts = HashMap::new();
    for command in &scene.commands {
        if let PreparedSceneCommand::GlyphRun(run) = command {
            let font = (*resources.get(&run.font)?).clone();
            fonts.insert(run.font, font);
        }
    }
    (!fonts.is_empty()).then(|| {
        Arc::new(WarpSource {
            scene: scene.clone(),
            fonts,
        })
    })
}

/// The outlines of a warped glyph run, bent by its mesh, as one path in layer
/// space. Mirrors what Vello does to a glyph (including synthetic bold and skew)
/// before the mesh is applied.
fn warped_glyph_run_path(
    prepared: &PreparedGlyphRun,
    bytes: &[u8],
    warp: &crate::PreparedWarp,
) -> BezPath {
    let mut result = BezPath::new();
    let Ok(font) = FontRef::from_index(bytes, prepared.font_index) else {
        return result;
    };
    let coords: Vec<NormalizedCoord> = prepared
        .normalized_coords
        .iter()
        .map(|coord| NormalizedCoord::from_bits(*coord))
        .collect();
    let outlines = font.outline_glyphs();
    let run = Affine::new(prepared.transform);
    let skew = prepared.glyph_transform.map(Affine::new);
    let embolden = (prepared.embolden != [0.0, 0.0]).then(|| {
        FontEmbolden::new(Diagonal2::new(
            f64::from(prepared.embolden[0]),
            f64::from(prepared.embolden[1]),
        ))
        .with_join(Join::Round)
    });
    for glyph in &prepared.glyphs {
        let Some(outline) = outlines.get(GlyphId::new(glyph.id)) else {
            continue;
        };
        let mut pen = OutlinePath(BezPath::new());
        let settings =
            DrawSettings::unhinted(Size::new(prepared.font_size), LocationRef::new(&coords));
        if outline.draw(settings, &mut pen).is_err() {
            continue;
        }
        let mut path = pen.0;
        if let Some(embolden) = embolden {
            path = expand_path(
                &path,
                embolden.amount,
                embolden.join,
                embolden.miter_limit,
                embolden.tolerance,
            );
        }
        path.apply_affine(glyph_to_layer(run, glyph.x, glyph.y, skew));
        for element in warp.warp_path(&path) {
            result.push(element);
        }
    }
    result
}

fn compile_path(prepared: &PreparedPath) -> BezPath {
    let mut path = BezPath::new();
    for element in &prepared.elements {
        match *element {
            PathElement::MoveTo([x, y]) => path.move_to((x, y)),
            PathElement::LineTo([x, y]) => path.line_to((x, y)),
            PathElement::QuadTo([x1, y1, x2, y2]) => path.quad_to((x1, y1), (x2, y2)),
            PathElement::CurveTo([x1, y1, x2, y2, x3, y3]) => {
                path.curve_to((x1, y1), (x2, y2), (x3, y3));
            }
            PathElement::Close => path.close_path(),
        }
    }
    path
}

fn rgba([r, g, b, a]: [u8; 4]) -> Color {
    Color::from_rgba8(r, g, b, a)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Point, PreparedFrame, PreparedLayer, PreparedRaster, PreparedRasterTile};

    fn test_font() -> Option<Vec<u8>> {
        std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../packages/koharu/app/fonts/NotoSansCJK-VF.otf"
        ))
        .ok()
    }

    fn glyph_run(font: &[u8], text: char, warp: Option<crate::PreparedWarp>) -> PreparedGlyphRun {
        let font_id = PreparedResource::font(font).id();
        let glyph = FontRef::from_index(font, 0)
            .unwrap()
            .charmap()
            .map(text)
            .expect("the test font has the glyph");
        PreparedGlyphRun {
            font: font_id,
            font_index: 0,
            font_size: 100.0,
            transform: [1.0, 0.0, 0.0, 1.0, 20.0, 150.0],
            glyph_transform: None,
            hint: false,
            normalized_coords: Vec::new(),
            embolden: [0.0, 0.0],
            color: [0, 0, 0, 255],
            fill_image: None,
            warp: warp.map(Arc::new),
            glyphs: vec![crate::PreparedGlyph {
                id: glyph.to_u32(),
                x: 0.0,
                y: 0.0,
            }],
        }
    }

    fn mesh(shift: impl Fn(u32, u32) -> (f64, f64)) -> crate::PreparedWarp {
        let frame = [0.0, 0.0, 200.0, 200.0];
        let mut points = Vec::new();
        for row in 0..3 {
            for column in 0..3 {
                let (dx, dy) = shift(column, row);
                points.push([f64::from(column) * 100.0 + dx, f64::from(row) * 100.0 + dy]);
            }
        }
        crate::PreparedWarp {
            frame,
            columns: 3,
            rows: 3,
            points,
        }
    }

    #[test]
    fn warped_glyph_runs_follow_the_mesh() {
        let Some(font) = test_font() else {
            return;
        };
        let run = glyph_run(&font, 'H', None);
        let flat = warped_glyph_run_path(&run, &font, &mesh(|_, _| (0.0, 0.0)));
        let flat_bounds = vello::kurbo::Shape::bounding_box(&flat);
        // An even mesh draws the glyph where the plain run would: an upright H,
        // sitting on the baseline at y = 150.
        assert!(
            flat_bounds.width() > 40.0 && flat_bounds.height() > 60.0,
            "{flat_bounds:?}"
        );
        assert!((flat_bounds.y1 - 150.0).abs() < 1.0, "{flat_bounds:?}");
        assert!(
            flat_bounds.x0 > 20.0 && flat_bounds.x0 < 40.0,
            "{flat_bounds:?}"
        );

        // Pushing every point 60px right moves the glyph by the same amount.
        let moved = warped_glyph_run_path(&run, &font, &mesh(|_, _| (60.0, 0.0)));
        let moved_bounds = vello::kurbo::Shape::bounding_box(&moved);
        assert!(
            (moved_bounds.x0 - flat_bounds.x0 - 60.0).abs() < 0.5,
            "{moved_bounds:?}"
        );
        assert!((moved_bounds.width() - flat_bounds.width()).abs() < 0.5);

        // Raising the middle column of the top row bends the glyph's top edge up.
        let arched = warped_glyph_run_path(
            &run,
            &font,
            &mesh(|column, row| {
                if (column, row) == (1, 0) {
                    (0.0, -80.0)
                } else {
                    (0.0, 0.0)
                }
            }),
        );
        let arched_bounds = vello::kurbo::Shape::bounding_box(&arched);
        assert!(
            arched_bounds.y0 < flat_bounds.y0,
            "{arched_bounds:?} vs {flat_bounds:?}"
        );
    }

    #[test]
    fn warped_runs_compile_into_a_scene() {
        let Some(font) = test_font() else {
            return;
        };
        let run = glyph_run(&font, 'H', Some(mesh(|_, _| (0.0, 0.0))));
        let resource = PreparedResource::font(&font);
        let scene = PreparedScene {
            commands: vec![PreparedSceneCommand::GlyphRun(Box::new(run))],
        };
        let mut resources = HashMap::new();
        resources.insert(resource.id(), &resource);
        compile_scene(&scene, &resources, &mut HashMap::new()).unwrap();
    }

    #[test]
    fn a_text_layer_can_be_drawn_again_under_another_mesh() {
        let Some(font) = test_font() else {
            return;
        };
        let resource = PreparedResource::font(&font);
        let run = glyph_run(&font, 'H', None);
        let layer_id = LayerId::from_bytes([5; 16]);
        let bounds = Bounds {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 200.0,
        };
        let bundle = PreparedFrameBundle {
            frame: PreparedFrame {
                revision: Revision::new(1),
                page: LayerId::from_bytes([9; 16]),
                width: 400,
                height: 400,
                origin: (0, 0),
                normalization: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                layers: vec![PreparedLayer {
                    id: layer_id,
                    geometry: vec![
                        Point { x: 0.0, y: 0.0 },
                        Point { x: 1.0, y: 0.0 },
                        Point { x: 0.0, y: 1.0 },
                    ],
                    bounds,
                    local_bounds: bounds,
                    presentation: Presentation {
                        visible: true,
                        opacity: 1.0,
                    },
                    kind: LayerKind::Text,
                    placement: [1.0, 0.0, 0.0, 1.0, 50.0, 60.0],
                    content: PreparedContent::Vector(PreparedScene {
                        commands: vec![PreparedSceneCommand::GlyphRun(Box::new(run))],
                    }),
                    element_frame: None,
                }],
            },
            resources: vec![resource],
        };
        let frame = bundle
            .into_frame_with_raster_sources(&HashMap::new())
            .unwrap();
        let layer = frame.layer(layer_id).unwrap();
        assert!(layer.is_warpable());
        // Nothing is erased, so the restoring brush has nothing to preview.
        assert!(
            layer
                .with_restored(&[(8.0, vec![(60.0, 70.0)])])
                .unwrap()
                .is_none()
        );
        // Lift the middle of the top edge 80px: the text now reaches above y = 0.
        let bent = layer
            .with_warp(&mesh(|column, row| {
                if (column, row) == (1, 0) {
                    (0.0, -80.0)
                } else {
                    (0.0, 0.0)
                }
            }))
            .unwrap();
        assert_eq!(bent.id(), layer_id);
        assert!(bent.is_warpable());
        let page = bent.bounds();
        // Page bounds include the layer's (50, 60) placement.
        assert!(page.x > 50.0 && page.y > 60.0 - 80.0, "{page:?}");
        assert!(page.y + page.height < 60.0 + 200.0, "{page:?}");
        // The original layer is untouched.
        assert_eq!(layer.bounds(), bounds);
        // A bent layer can be bent again, for the next step of a drag.
        assert!(bent.with_warp(&mesh(|_, _| (0.0, 0.0))).is_ok());
    }

    #[test]
    fn an_erased_text_layer_previews_a_restoring_stroke() {
        let Some(font) = test_font() else {
            return;
        };
        let resource = PreparedResource::font(&font);
        let scene = PreparedScene {
            commands: vec![
                PreparedSceneCommand::GlyphRun(Box::new(glyph_run(&font, 'H', None))),
                PreparedSceneCommand::Erase(PreparedErase {
                    transform: [1.0, 0.0, 0.0, 1.0, 100.0, 100.0],
                    strokes: vec![PreparedEraseStroke {
                        restore: false,
                        diameter: 40.0,
                        points: vec![[0.0, 0.0]],
                    }],
                }),
            ],
        };
        let resources = HashMap::from([(resource.id(), &resource)]);
        let data = LayerData {
            id: LayerId::from_bytes([5; 16]),
            geometry: Arc::from([]),
            bounds: Bounds {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 200.0,
            },
            local_bounds: Bounds {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 200.0,
            },
            presentation: Presentation {
                visible: true,
                opacity: 1.0,
            },
            kind: LayerKind::Text,
            placement: Affine::translate((50.0, 60.0)),
            scene: Arc::new(compile_scene(&scene, &resources, &mut HashMap::new()).unwrap()),
            image: None,
            element_frame: None,
            warp_source: warp_source(&scene, &resources),
        };
        let restored = Layer(Arc::new(data))
            .with_restored(&[(20.0, vec![(150.0, 160.0)])])
            .unwrap()
            .expect("the layer is erased");
        assert_eq!(restored.id(), LayerId::from_bytes([5; 16]));
    }

    #[test]
    fn compiled_frame_preserves_raster_identity_and_metadata() {
        let resource =
            PreparedResource::encoded_raster(1, 1, "image/png", Arc::from(&b"png"[..])).unwrap();
        let source_id = resource.id();
        let prepared_tile = PreparedRasterTile {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
            gutter: [0; 4],
        };
        let bundle = PreparedFrameBundle {
            frame: PreparedFrame {
                revision: Revision::new(3),
                page: LayerId::from_bytes([9; 16]),
                width: 10,
                height: 20,
                origin: (-2, 4),
                normalization: [1.0, 0.0, 0.0, 1.0, 2.0, -4.0],
                layers: vec![PreparedLayer {
                    id: LayerId::from_bytes([4; 16]),
                    geometry: vec![
                        Point { x: 0.0, y: 0.0 },
                        Point { x: 1.0, y: 0.0 },
                        Point { x: 0.0, y: 1.0 },
                    ],
                    bounds: Bounds {
                        x: 0.0,
                        y: 0.0,
                        width: 1.0,
                        height: 1.0,
                    },
                    local_bounds: Bounds {
                        x: 0.0,
                        y: 0.0,
                        width: 1.0,
                        height: 1.0,
                    },
                    presentation: Presentation {
                        visible: true,
                        opacity: 0.5,
                    },
                    kind: LayerKind::Raster,
                    placement: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                    content: PreparedContent::Raster(PreparedRaster {
                        source: source_id,
                        width: 1,
                        height: 1,
                        tiles: vec![prepared_tile],
                    }),
                    element_frame: None,
                }],
            },
            resources: vec![resource],
        };
        let frame = bundle
            .into_frame_with_raster_sources(&HashMap::from([(
                source_id,
                Arc::from(&[1, 2, 3, 4][..]),
            )]))
            .unwrap();
        assert_eq!(frame.revision(), Revision::new(3));
        assert_eq!(frame.origin(), (-2, 4));
        assert_eq!(
            frame.layers()[0].raster_image().unwrap().tiles()[0].id(),
            prepared_tile.id(source_id)
        );
        assert_eq!(
            frame.layers()[0]
                .raster_image()
                .unwrap()
                .pixels()
                .unwrap()
                .as_ref(),
            &[1, 2, 3, 4]
        );
    }
}
