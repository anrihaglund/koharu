//! The texture brush: sample an area of the page, then paint it elsewhere or fill
//! text with it.

use std::{io::Cursor, sync::Arc};

use anyhow::Context as _;
use image::{DynamicImage, GrayImage, ImageFormat, RgbImage, imageops};
use koharu_desktop::Desktop;
use koharu_renderer::Texture;
use koharu_scene::{AssetRole, EntityId, RasterLayer, RasterLayerKind, Revision, Snapshot};
use parking_lot::Mutex;
use tauri::{AppHandle, Manager as _, State};
use tauri_runtime_cef::CefRuntime;

use super::{
    ChannelExt as _, Error,
    canvas::{CanvasChannel, LayerCommit, Point, check_stroke, ensure_revision, stroke_mask},
    project::CurrentProject,
};

/// Side of the image a text fill gets: the largest a fill travels at, drawn at
/// page scale so screentone dots keep their size.
const FILL_SIDE: u32 = 1_024;

/// The texture last sampled, kept until another is taken.
#[derive(Default)]
pub(crate) struct TextureSample(Mutex<Option<Arc<Texture>>>);

impl TextureSample {
    fn current(&self) -> anyhow::Result<Arc<Texture>> {
        self.0.lock().clone().context("sample a texture first")
    }
}

/// Samples the painted area of the active page, as it looks without its text.
#[tauri::command]
#[specta::specta]
pub(crate) async fn sample_texture(
    points: Vec<Point>,
    diameter: f32,
    handle: AppHandle<CefRuntime>,
) -> Result<(), Error> {
    check_stroke(&points, diameter, "a texture sample stroke")?;
    let snapshot = {
        let projects = handle.state::<CurrentProject>();
        let project = projects.project.lock().await;
        let project = project.as_ref().context("no project is open")?;
        let page = project
            .active_page()
            .context("the project has no active page")?;
        (project.snapshot(), page)
    };
    let (snapshot, page) = snapshot;
    let visible = visible_page(&snapshot, page).await?;
    let mut texture = tokio_rayon::spawn(move || {
        let (mask, bounds) = stroke_mask(visible.width(), visible.height(), &points, diameter)?;
        let (left, top) = (bounds.x as u32, bounds.y as u32);
        let (width, height) = (bounds.width as u32, bounds.height as u32);
        let sample: RgbImage = imageops::crop_imm(&visible, left, top, width, height).to_image();
        let mut known: GrayImage = imageops::crop_imm(&mask, left, top, width, height).to_image();
        // Half-covered edge pixels are not part of the sample.
        for pixel in known.pixels_mut() {
            pixel.0[0] = if pixel.0[0] == 255 { 255 } else { 0 };
        }
        Texture::new(sample, known, (i64::from(left), i64::from(top)))
            .context("paint over a larger area to sample it")
    })
    .await?;
    // A texture that does not repeat is grown by the inpainting model (LaMa).
    if let Some((canvas, mask)) = texture.growth_request() {
        let pipeline = handle
            .try_state::<koharu_pipeline::Pipeline>()
            .context("the models are still loading")?
            .inner()
            .clone();
        texture.grow(pipeline.complete_image(canvas, mask).await?);
    }
    *handle.state::<TextureSample>().0.lock() = Some(Arc::new(texture));
    Ok(())
}

/// Paints the sampled texture over the stroke, on the page's cleanup layer.
#[tauri::command]
#[specta::specta]
pub(crate) async fn paint_texture(
    expected_revision: Revision,
    points: Vec<Point>,
    diameter: f32,
    sample: State<'_, TextureSample>,
    desktop: State<'_, Desktop>,
    project: State<'_, CurrentProject>,
    canvas_channel: State<'_, CanvasChannel>,
) -> Result<LayerCommit, Error> {
    check_stroke(&points, diameter, "a texture stroke")?;
    let texture = sample.current()?;
    let (commit, page, layer) = {
        let mut project = project.project.lock().await;
        let project = project.as_mut().context("no project is open")?;
        ensure_revision(project.snapshot().revision(), expected_revision)?;
        let page = project
            .active_page()
            .context("the project has no active page")?;
        let page_value = project.snapshot().page(page)?.page()?;
        let (mask, bounds) = stroke_mask(
            page_value.width.round() as u32,
            page_value.height.round() as u32,
            &points,
            diameter,
        )?;
        let (commit, layer) = project
            .edit_raster(page, None, move |image| {
                for y in bounds.y as u32..(bounds.y + bounds.height) as u32 {
                    for x in bounds.x as u32..(bounds.x + bounds.width) as u32 {
                        let coverage = mask.get_pixel(x, y).0[0];
                        if coverage == 0 {
                            continue;
                        }
                        let [r, g, b] = texture.pixel(i64::from(x), i64::from(y));
                        image::Pixel::blend(
                            image.get_pixel_mut(x, y),
                            &image::Rgba([r, g, b, coverage]),
                        );
                    }
                }
            })
            .await?;
        project.record_commit(&commit);
        (commit, project.active_page(), layer)
    };
    desktop.synchronize(&commit.snapshot, page, &commit).await?;
    canvas_channel.channel.publish(desktop.canvas_state());
    Ok(LayerCommit {
        revision: commit.revision,
        layer,
    })
}

/// Fills the text (or its border) of the given layers with the sampled texture.
#[tauri::command]
#[specta::specta]
pub(crate) async fn fill_text_with_texture(
    layers: Vec<EntityId>,
    stroke: bool,
    sample: State<'_, TextureSample>,
    desktop: State<'_, Desktop>,
    project: State<'_, CurrentProject>,
    canvas_channel: State<'_, CanvasChannel>,
) -> Result<(), Error> {
    let texture = sample.current()?;
    let (commit, page) = {
        let mut project = project.project.lock().await;
        let project = project.as_mut().context("no project is open")?;
        // Line the texture up with the page behind the first layer.
        let center = layers
            .first()
            .and_then(|layer| {
                project
                    .snapshot()
                    .component::<koharu_scene::Geometry>(*layer)
                    .ok()
                    .flatten()
            })
            .map_or((0.0, 0.0), |geometry| geometry_center(&geometry));
        let origin = (
            center.0.round() as i64 - i64::from(FILL_SIDE / 2),
            center.1.round() as i64 - i64::from(FILL_SIDE / 2),
        );
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(texture.render(origin, FILL_SIDE, FILL_SIDE))
            .write_to(&mut bytes, ImageFormat::Png)?;
        let image = (bytes.into_inner(), FILL_SIDE, FILL_SIDE);
        let commit = project.set_text_fill(layers, stroke, Some(image)).await?;
        project.record_commit(&commit);
        (commit, project.active_page())
    };
    desktop.synchronize(&commit.snapshot, page, &commit).await?;
    canvas_channel.channel.publish(desktop.canvas_state());
    Ok(())
}

fn geometry_center(geometry: &koharu_scene::Geometry) -> (f64, f64) {
    let count = geometry.points.len().max(1) as f64;
    let (x, y) = geometry
        .points
        .iter()
        .fold((0.0, 0.0), |(x, y), point| (x + point.x, y + point.y));
    (x / count, y / count)
}

/// The page as it looks under its text: the source with cleanup painted over it.
async fn visible_page(snapshot: &Snapshot, page: EntityId) -> anyhow::Result<RgbImage> {
    let source = AssetRole::new("source")?;
    let asset = snapshot
        .asset(page, &source)?
        .context("the page has no source image")?;
    let bytes = snapshot.read_blob(asset.blob).await?;
    let mut composite = image::load_from_memory(&bytes)?.to_rgba8();
    let layers = snapshot.children(page)?.collect::<Vec<_>>();
    for entity in layers {
        let is_cleanup = snapshot
            .component::<RasterLayer>(entity)?
            .is_some_and(|layer| layer.kind == RasterLayerKind::Cleanup);
        if !is_cleanup {
            continue;
        }
        if let Some(asset) = snapshot.asset(entity, &source)? {
            let bytes = snapshot.read_blob(asset.blob).await?;
            let cleanup = image::load_from_memory(&bytes)?.to_rgba8();
            imageops::overlay(&mut composite, &cleanup, 0, 0);
        }
    }
    Ok(DynamicImage::ImageRgba8(composite).to_rgb8())
}
