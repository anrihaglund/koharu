use std::sync::Arc;

use anyhow::{Context as _, bail};
use image::{GrayImage, ImageEncoder as _, codecs::png::PngEncoder};
use koharu_desktop::{CanvasState, Desktop, Frame, TransformFrame};
use koharu_rasterizer::{ResourceId, brush_runs};
use koharu_scene::{EntityId, EraseStroke, Revision};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{
    AppHandle, Manager as _, State,
    ipc::{Channel, IpcResponse},
};
use tauri_runtime_cef::CefRuntime;

use super::{
    ChannelExt as _, Error, processing,
    processing::{JobChannel, JobId, Processing},
    project::{CurrentProject, Page, Project, RasterStrokeMode},
};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize, Type)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

/// A stroke point and the brush diameter it was painted with: the size can change
/// within a stroke, and a segment has the diameter of the point it ends at.
#[derive(Clone, Copy, Debug, Deserialize, Type)]
pub struct BrushPoint {
    pub x: f64,
    pub y: f64,
    pub diameter: f32,
}

#[derive(Clone, Copy, Debug, Serialize, Type)]
pub struct LayerCommit {
    pub revision: Revision,
    pub layer: EntityId,
}

#[derive(Type)]
#[specta(transparent)]
pub(crate) struct CanvasBytes(#[specta(type = Vec<u8>)] Vec<u8>);

#[derive(Clone, Copy, Deserialize, Type)]
#[specta(transparent)]
pub(crate) struct CanvasGeneration(#[specta(type = f64)] u64);

#[derive(Clone, Debug, Serialize, Type)]
pub struct CanvasPagePreparation {
    pub revision: Revision,
    pub page: Page,
}

impl IpcResponse for CanvasBytes {
    fn body(self) -> tauri::Result<tauri::ipc::InvokeResponseBody> {
        Ok(self.0.into())
    }
}

#[derive(Default)]
pub(crate) struct CanvasChannel {
    pub(crate) channel: Mutex<Option<Channel<CanvasState>>>,
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn get_canvas_manifest(
    generation: CanvasGeneration,
    desktop: State<'_, Desktop>,
) -> Result<CanvasBytes, Error> {
    Ok(CanvasBytes(desktop.frame_manifest_bytes(generation.0)?))
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn get_canvas_resource(
    generation: CanvasGeneration,
    resource: String,
    desktop: State<'_, Desktop>,
) -> Result<CanvasBytes, Error> {
    let resource = resource
        .parse::<ResourceId>()
        .context("canvas resource id is invalid")?;
    Ok(CanvasBytes(
        desktop.frame_resource_bytes(generation.0, resource)?,
    ))
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn prepare_canvas_page(
    page: EntityId,
    desktop: State<'_, Desktop>,
    project: State<'_, CurrentProject>,
) -> Result<Option<CanvasPagePreparation>, Error> {
    let (snapshot, prepared_page) = {
        let project = project.project.lock().await;
        let project = project.as_ref().context("no project is open")?;
        let snapshot = project.snapshot();
        let prepared_page = Project::page(&snapshot, page)?;
        (snapshot, prepared_page)
    };
    let revision = snapshot.revision();
    Ok(desktop
        .prepare_page(&snapshot, page)
        .await?
        .then_some(CanvasPagePreparation {
            revision,
            page: prepared_page,
        }))
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn get_canvas_page_manifest(
    page: EntityId,
    revision: Revision,
    desktop: State<'_, Desktop>,
) -> Result<CanvasBytes, Error> {
    Ok(CanvasBytes(desktop.page_manifest_bytes(page, revision)?))
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn get_canvas_page_resource(
    page: EntityId,
    revision: Revision,
    resource: String,
    desktop: State<'_, Desktop>,
) -> Result<CanvasBytes, Error> {
    let resource = resource
        .parse::<ResourceId>()
        .context("canvas resource id is invalid")?;
    Ok(CanvasBytes(
        desktop.page_resource_bytes(page, revision, resource)?,
    ))
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn add_point_text(
    point: Point,
    desktop: State<'_, Desktop>,
    project: State<'_, CurrentProject>,
    canvas_channel: State<'_, CanvasChannel>,
) -> Result<LayerCommit, Error> {
    let (commit, page, layer) = {
        let mut project = project.project.lock().await;
        let project = project.as_mut().context("no project is open")?;
        let page = project
            .active_page()
            .context("the project has no active page")?;
        let (commit, layer) = project.add_point_text(page, point).await?;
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

#[tauri::command]
#[specta::specta]
pub(crate) async fn add_text_box(
    frame: Frame,
    desktop: State<'_, Desktop>,
    project: State<'_, CurrentProject>,
    canvas_channel: State<'_, CanvasChannel>,
) -> Result<LayerCommit, Error> {
    let (commit, page, layer) = {
        let mut project = project.project.lock().await;
        let project = project.as_mut().context("no project is open")?;
        let page = project
            .active_page()
            .context("the project has no active page")?;
        let (commit, layer) = project.add_text_box(page, frame).await?;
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

/// OCR Brush: the stroke is a mask. A rotated text box is fitted around it, only the painted
/// area is read (OCR) and translated, and only the painted area is cleaned (inpainting).
#[tauri::command]
#[specta::specta]
pub(crate) async fn add_ocr_brush(
    expected_revision: Revision,
    points: Vec<BrushPoint>,
    handle: AppHandle<CefRuntime>,
) -> Result<LayerCommit, Error> {
    check_stroke(&points, "an OCR brush stroke")?;
    let desktop = handle.state::<Desktop>();
    let canvas_channel = handle.state::<CanvasChannel>();
    let (page, width, height) = {
        let projects = handle.state::<CurrentProject>();
        let project = projects.project.lock().await;
        let project = project.as_ref().context("no project is open")?;
        let snapshot = project.snapshot();
        ensure_revision(snapshot.revision(), expected_revision)?;
        let page = project
            .active_page()
            .context("the project has no active page")?;
        let page_value = snapshot.page(page)?.page()?;
        (
            page,
            page_value.width.round() as u32,
            page_value.height.round() as u32,
        )
    };
    let (bounds, frame, mask_png) = tokio_rayon::spawn(move || {
        let (mask, bounds) = stroke_mask(width, height, &points)?;
        let frame = oriented_frame(&mask, &bounds).context("the OCR brush stroke is empty")?;
        anyhow::Ok((bounds, frame, encode_png(&mask)?))
    })
    .await?;
    let mask_png: Arc<[u8]> = Arc::from(mask_png);

    let (commit, layer) = {
        let projects = handle.state::<CurrentProject>();
        let mut project = projects.project.lock().await;
        let project = project.as_mut().context("no project is open")?;
        let (commit, layer) = project.add_ocr_box(page, frame).await?;
        project.record_commit(&commit);
        (commit, layer)
    };
    desktop
        .synchronize(&commit.snapshot, Some(page), &commit)
        .await?;
    canvas_channel.channel.publish(desktop.canvas_state());
    let result = LayerCommit {
        revision: commit.revision,
        layer,
    };
    // Read and translate just this box, looking only through the painted area; detection is
    // never involved.
    *handle.state::<Processing>().ocr_mask.lock() = Some(koharu_pipeline::OcrMask {
        page,
        png: mask_png.clone(),
    });
    let job = processing::process(
        handle.clone(),
        koharu_pipeline::Scope::Entities(vec![layer]),
        koharu_pipeline::Operation::Stages {
            stages: vec![
                koharu_pipeline::Stage::Ocr,
                koharu_pipeline::Stage::Translation,
            ],
        },
        handle.state::<CurrentProject>(),
        handle.state::<Processing>(),
        handle.state::<JobChannel>(),
    )
    .await?;
    while handle.state::<Processing>().stops.lock().contains_key(&job) {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    // Clean as a user edit over the painted area only: it adds to the page's cleanup layer
    // instead of replacing it, and never collides with user-owned components.
    *handle.state::<Processing>().inpainting_mask.lock() = Some(koharu_pipeline::InpaintingMask {
        page,
        png: mask_png,
    });
    processing::process(
        handle.clone(),
        koharu_pipeline::Scope::Region { page, bounds },
        koharu_pipeline::Operation::Only {
            stage: koharu_pipeline::Stage::Inpainting,
        },
        handle.state::<CurrentProject>(),
        handle.state::<Processing>(),
        handle.state::<JobChannel>(),
    )
    .await?;
    Ok(result)
}

/// The smallest rotated rectangle around the painted pixels, as a text-box frame. The angle is
/// kept within 45 degrees (a quarter turn swaps the sides), the box is padded a couple of
/// pixels, and a tiny angle snaps to zero like detection's.
fn oriented_frame(mask: &GrayImage, bounds: &koharu_pipeline::Bounds) -> Option<Frame> {
    const PAD: f64 = 2.0;
    const SNAP_DEGREES: f64 = 1.0;
    let left = bounds.x as u32;
    let top = bounds.y as u32;
    let right = ((bounds.x + bounds.width) as u32).min(mask.width());
    let bottom = ((bounds.y + bounds.height) as u32).min(mask.height());
    let mut outline = Vec::new();
    for y in top..bottom {
        let mut row = (left..right).filter(|&x| mask.get_pixel(x, y)[0] != 0);
        let Some(first) = row.next() else {
            continue;
        };
        let last = row.next_back().unwrap_or(first);
        let (y, first, last) = (f64::from(y), f64::from(first), f64::from(last) + 1.0);
        outline.extend([(first, y), (first, y + 1.0), (last, y), (last, y + 1.0)]);
    }
    let hull = convex_hull(outline);
    if hull.len() < 3 {
        return None;
    }
    let mut best: Option<(f64, [f64; 5])> = None;
    for index in 0..hull.len() {
        let (a, b) = (hull[index], hull[(index + 1) % hull.len()]);
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if length <= f64::EPSILON {
            continue;
        }
        let (ux, uy) = ((b.0 - a.0) / length, (b.1 - a.1) / length);
        let (mut min_u, mut max_u, mut min_v, mut max_v) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for &(x, y) in &hull {
            let u = x * ux + y * uy;
            let v = -x * uy + y * ux;
            min_u = min_u.min(u);
            max_u = max_u.max(u);
            min_v = min_v.min(v);
            max_v = max_v.max(v);
        }
        let (width, height) = (max_u - min_u, max_v - min_v);
        let area = width * height;
        if best.is_none_or(|(smallest, _)| area < smallest) {
            let (mid_u, mid_v) = ((min_u + max_u) * 0.5, (min_v + max_v) * 0.5);
            let center_x = mid_u * ux - mid_v * uy;
            let center_y = mid_u * uy + mid_v * ux;
            best = Some((
                area,
                [center_x, center_y, width, height, uy.atan2(ux).to_degrees()],
            ));
        }
    }
    let (_, [center_x, center_y, mut width, mut height, mut angle]) = best?;
    while angle > 45.0 {
        angle -= 90.0;
        std::mem::swap(&mut width, &mut height);
    }
    while angle <= -45.0 {
        angle += 90.0;
        std::mem::swap(&mut width, &mut height);
    }
    if angle.abs() < SNAP_DEGREES {
        angle = 0.0;
    }
    let (width, height) = (width + PAD * 2.0, height + PAD * 2.0);
    Some(Frame {
        x: (center_x - width * 0.5) as f32,
        y: (center_y - height * 0.5) as f32,
        width: width as f32,
        height: height as f32,
        angle_degrees: angle as f32,
    })
}

/// Andrew's monotone chain; the points come back in order around the hull, without repeats.
fn convex_hull(mut points: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    points.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    let cross = |o: (f64, f64), a: (f64, f64), b: (f64, f64)| {
        (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)
    };
    let mut hull: Vec<(f64, f64)> = Vec::with_capacity(points.len() * 2);
    for &point in &points {
        while hull.len() >= 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], point) <= 0.0 {
            hull.pop();
        }
        hull.push(point);
    }
    let lower = hull.len() + 1;
    for &point in points.iter().rev().skip(1) {
        while hull.len() >= lower && cross(hull[hull.len() - 2], hull[hull.len() - 1], point) <= 0.0
        {
            hull.pop();
        }
        hull.push(point);
    }
    hull.pop();
    hull
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn commit_paint(
    expected_revision: Revision,
    layer: Option<EntityId>,
    points: Vec<BrushPoint>,
    color: [u8; 4],
    desktop: State<'_, Desktop>,
    project: State<'_, CurrentProject>,
    canvas_channel: State<'_, CanvasChannel>,
) -> Result<LayerCommit, Error> {
    commit_raster_stroke(
        expected_revision,
        layer,
        points,
        color,
        RasterStrokeMode::Paint,
        &desktop,
        &project,
        &canvas_channel,
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn commit_erase(
    expected_revision: Revision,
    layer: EntityId,
    points: Vec<BrushPoint>,
    desktop: State<'_, Desktop>,
    project: State<'_, CurrentProject>,
    canvas_channel: State<'_, CanvasChannel>,
) -> Result<LayerCommit, Error> {
    commit_raster_stroke(
        expected_revision,
        Some(layer),
        points,
        [0; 4],
        RasterStrokeMode::Erase,
        &desktop,
        &project,
        &canvas_channel,
    )
    .await
}

/// Erases from one text layer only, or with `restore` brings its erased text back.
/// The raster layers under it stay as they are.
#[tauri::command]
#[specta::specta]
pub(crate) async fn erase_text(
    expected_revision: Revision,
    layer: EntityId,
    points: Vec<BrushPoint>,
    restore: bool,
    desktop: State<'_, Desktop>,
    project: State<'_, CurrentProject>,
    canvas_channel: State<'_, CanvasChannel>,
) -> Result<(), Error> {
    check_stroke(&points, "an eraser stroke")?;
    let runs = brush_runs(
        points
            .iter()
            .map(|point| ((point.x, point.y), point.diameter)),
    );
    let (commit, page) = {
        let mut project = project.project.lock().await;
        let project = project.as_mut().context("no project is open")?;
        ensure_revision(project.snapshot().revision(), expected_revision)?;
        let strokes = runs
            .into_iter()
            .map(|(diameter, points)| {
                Ok(EraseStroke {
                    restore,
                    diameter,
                    points: desktop.text_stroke(expected_revision, layer, &points)?,
                })
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let Some(commit) = project.erase_text(layer, strokes).await? else {
            return Ok(());
        };
        project.record_commit(&commit);
        (commit, project.active_page())
    };
    desktop.synchronize(&commit.snapshot, page, &commit).await?;
    canvas_channel.channel.publish(desktop.canvas_state());
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn commit_raster_stroke(
    expected_revision: Revision,
    layer: Option<EntityId>,
    points: Vec<BrushPoint>,
    color: [u8; 4],
    mode: RasterStrokeMode,
    desktop: &Desktop,
    project: &CurrentProject,
    canvas_channel: &CanvasChannel,
) -> Result<LayerCommit, Error> {
    let (commit, page, element) = {
        let mut project = project.project.lock().await;
        let project = project.as_mut().context("no project is open")?;
        ensure_revision(project.snapshot().revision(), expected_revision)?;
        let page = project
            .active_page()
            .context("the project has no active page")?;
        let (commit, element) = project
            .apply_raster_stroke(page, layer, mode, color, points)
            .await?;
        project.record_commit(&commit);
        (commit, project.active_page(), element)
    };
    desktop.synchronize(&commit.snapshot, page, &commit).await?;
    canvas_channel.channel.publish(desktop.canvas_state());
    Ok(LayerCommit {
        revision: commit.revision,
        layer: element,
    })
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn commit_transform(
    expected_revision: Revision,
    elements: Vec<TransformFrame>,
    desktop: State<'_, Desktop>,
    project: State<'_, CurrentProject>,
    canvas_channel: State<'_, CanvasChannel>,
) -> Result<Option<Revision>, Error> {
    let geometries = desktop.transform_geometries(expected_revision, &elements)?;
    if geometries.is_empty() {
        return Ok(None);
    }
    let (commit, page) = {
        let mut project = project.project.lock().await;
        let project = project.as_mut().context("no project is open")?;
        ensure_revision(project.snapshot().revision(), expected_revision)?;
        let commit = project.set_geometries(geometries).await?;
        project.record_commit(&commit);
        (commit, project.active_page())
    };
    desktop.synchronize(&commit.snapshot, page, &commit).await?;
    canvas_channel.channel.publish(desktop.canvas_state());
    Ok(Some(commit.revision))
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn commit_inpaint(
    expected_revision: Revision,
    points: Vec<BrushPoint>,
    handle: AppHandle<CefRuntime>,
    project: State<'_, CurrentProject>,
) -> Result<Option<JobId>, Error> {
    check_stroke(&points, "an inpaint stroke")?;
    let (page, width, height) = {
        let project = project.project.lock().await;
        let project = project.as_ref().context("no project is open")?;
        let snapshot = project.snapshot();
        ensure_revision(snapshot.revision(), expected_revision)?;
        let page = project
            .active_page()
            .context("the project has no active page")?;
        let page_value = snapshot.page(page)?.page()?;
        (
            page,
            page_value.width.round() as u32,
            page_value.height.round() as u32,
        )
    };
    let (png, bounds) = tokio_rayon::spawn(move || {
        let (mask, bounds) = stroke_mask(width, height, &points)?;
        anyhow::Ok((encode_png(&mask)?, bounds))
    })
    .await?;
    *handle.state::<Processing>().inpainting_mask.lock() = Some(koharu_pipeline::InpaintingMask {
        page,
        png: Arc::from(png),
    });
    Ok(Some(
        processing::process(
            handle.clone(),
            koharu_pipeline::Scope::Region { page, bounds },
            koharu_pipeline::Operation::Only {
                stage: koharu_pipeline::Stage::Inpainting,
            },
            handle.state::<CurrentProject>(),
            handle.state::<Processing>(),
            handle.state::<JobChannel>(),
        )
        .await?,
    ))
}

pub(super) fn ensure_revision(actual: Revision, expected: Revision) -> anyhow::Result<()> {
    if actual != expected {
        bail!("canvas edit expected revision {expected}, but the project is at {actual}");
    }
    Ok(())
}

pub(super) fn check_stroke(points: &[BrushPoint], what: &str) -> anyhow::Result<()> {
    if points.is_empty() {
        bail!("{what} requires at least one point");
    }
    if points.iter().any(|point| {
        !point.x.is_finite()
            || !point.y.is_finite()
            || !point.diameter.is_finite()
            || point.diameter <= 0.0
    }) {
        bail!("{what} must have finite points and positive diameters");
    }
    Ok(())
}

fn encode_png(mask: &GrayImage) -> anyhow::Result<Vec<u8>> {
    let mut png = Vec::new();
    PngEncoder::new(&mut png).write_image(
        mask.as_raw(),
        mask.width(),
        mask.height(),
        image::ExtendedColorType::L8,
    )?;
    Ok(png)
}

pub(super) fn stroke_mask(
    width: u32,
    height: u32,
    points: &[BrushPoint],
) -> anyhow::Result<(GrayImage, koharu_pipeline::Bounds)> {
    if width == 0 || height == 0 {
        bail!("page dimensions must be positive");
    }
    let mut image = GrayImage::new(width, height);
    let mut dirty = None::<[u32; 4]>;
    // The first point is a dot; every segment has its end point's diameter.
    for (start, end) in points
        .first()
        .map(|point| (point, point))
        .into_iter()
        .chain(points.iter().zip(points.iter().skip(1)))
    {
        let radius = f64::from(end.diameter) * 0.5;
        let left = (start.x.min(end.x) - radius - 0.5).floor().max(0.0) as u32;
        let top = (start.y.min(end.y) - radius - 0.5).floor().max(0.0) as u32;
        let right = (start.x.max(end.x) + radius + 0.5)
            .ceil()
            .min(f64::from(width)) as u32;
        let bottom = (start.y.max(end.y) + radius + 0.5)
            .ceil()
            .min(f64::from(height)) as u32;
        let dx = end.x - start.x;
        let dy = end.y - start.y;
        let length_squared = dx.mul_add(dx, dy * dy);
        for y in top..bottom {
            for x in left..right {
                let px = f64::from(x) + 0.5;
                let py = f64::from(y) + 0.5;
                let progress = if length_squared <= f64::EPSILON {
                    0.0
                } else {
                    (((px - start.x) * dx + (py - start.y) * dy) / length_squared).clamp(0.0, 1.0)
                };
                let nearest_x = start.x + progress * dx;
                let nearest_y = start.y + progress * dy;
                let distance = (px - nearest_x).hypot(py - nearest_y);
                let coverage = ((radius + 0.5 - distance).clamp(0.0, 1.0) * 255.0).round() as u8;
                if coverage == 0 {
                    continue;
                }
                let pixel = image.get_pixel_mut(x, y);
                pixel.0[0] = pixel.0[0].max(coverage);
                dirty = Some(match dirty {
                    Some([min_x, min_y, max_x, max_y]) => {
                        [min_x.min(x), min_y.min(y), max_x.max(x), max_y.max(y)]
                    }
                    None => [x, y, x, y],
                });
            }
        }
    }
    let [left, top, right, bottom] = dirty.context("the stroke does not intersect the page")?;
    Ok((
        image,
        koharu_pipeline::Bounds {
            x: f64::from(left),
            y: f64::from(top),
            width: f64::from(right - left + 1),
            height: f64::from(bottom - top + 1),
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stroke(points: &[(f64, f64)], diameter: f32) -> (GrayImage, koharu_pipeline::Bounds) {
        let points = points
            .iter()
            .map(|&(x, y)| BrushPoint { x, y, diameter })
            .collect::<Vec<_>>();
        stroke_mask(400, 400, &points).unwrap()
    }

    #[test]
    fn each_segment_of_a_stroke_has_its_own_diameter() {
        let point = |x, diameter| BrushPoint {
            x,
            y: 200.0,
            diameter,
        };
        let points = [point(50.0, 10.0), point(150.0, 10.0), point(300.0, 40.0)];
        let (mask, _) = stroke_mask(400, 400, &points).unwrap();
        assert_eq!(mask.get_pixel(80, 215).0[0], 0);
        assert_eq!(mask.get_pixel(250, 215).0[0], 255);
    }

    #[test]
    fn a_horizontal_stroke_gives_an_upright_box_around_it() {
        let (mask, bounds) = stroke(&[(100.0, 200.0), (300.0, 200.0)], 20.0);
        let frame = oriented_frame(&mask, &bounds).unwrap();
        assert_eq!(frame.angle_degrees, 0.0);
        assert!((frame.width - 224.0).abs() < 3.0, "{frame:?}");
        assert!((frame.height - 24.0).abs() < 3.0, "{frame:?}");
        assert!((frame.x + frame.width * 0.5 - 200.0).abs() < 1.0);
        assert!((frame.y + frame.height * 0.5 - 200.0).abs() < 1.0);
    }

    #[test]
    fn a_slanted_stroke_gives_a_rotated_box() {
        let (mask, bounds) = stroke(&[(100.0, 100.0), (300.0, 200.0)], 12.0);
        let frame = oriented_frame(&mask, &bounds).unwrap();
        let expected = (100.0_f32).atan2(200.0).to_degrees();
        assert!((frame.angle_degrees - expected).abs() < 3.0, "{frame:?}");
        assert!(frame.width > frame.height * 5.0, "{frame:?}");
    }

    #[test]
    fn a_vertical_stroke_keeps_the_angle_within_45_degrees() {
        let (mask, bounds) = stroke(&[(200.0, 80.0), (200.0, 300.0)], 16.0);
        let frame = oriented_frame(&mask, &bounds).unwrap();
        assert!(frame.angle_degrees.abs() <= 45.0, "{frame:?}");
        assert!(frame.height > frame.width, "{frame:?}");
    }

    #[test]
    fn the_stroke_mask_is_what_gets_cleaned() {
        let (mask, bounds) = stroke(&[(100.0, 100.0), (150.0, 100.0)], 10.0);
        assert_eq!(mask.get_pixel(125, 100)[0], 255);
        assert_eq!(mask.get_pixel(125, 130)[0], 0);
        assert!(bounds.width >= 50.0 && bounds.height >= 10.0);
    }
}
