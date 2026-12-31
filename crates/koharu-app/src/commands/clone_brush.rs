//! The Clone Brush: paints the page's own pixels from somewhere else on it, onto its
//! cleanup layer. Upstream's Clone Stamp (koharu-rs/koharu 4dc98057,
//! `koharu-canvas/src/tools/brush.rs`), but picked by a plain click and painted onto the
//! layer every brush here paints.

use std::sync::Arc;

use anyhow::Context as _;
use image::{GrayImage, ImageBuffer, Pixel as _, Rgba, RgbaImage, imageops};
use koharu_desktop::Desktop;
use koharu_renderer::Renderer;
use koharu_scene::{AssetRole, EntityId, RasterLayer, RasterLayerKind, Snapshot, Visibility};
use tauri::State;

use super::{
    ChannelExt as _, Error,
    canvas::{BrushPoint, CanvasChannel, LayerCommit, check_stroke, page_size, stroke_mask},
    project::CurrentProject,
};

/// A shown raster of the page. The page without its lettering is these, bottom first.
enum Plane {
    /// The layer the stroke paints, whose pixels `Project::edit_raster` holds.
    Target,
    Other {
        width: u32,
        height: u32,
        pixels: Arc<[u8]>,
    },
}

/// Paints the stroke with what lies `offset` away from it on the page.
#[tauri::command]
#[specta::specta]
pub(crate) async fn paint_clone(
    page: EntityId,
    points: Vec<BrushPoint>,
    offset: [i32; 2],
    desktop: State<'_, Desktop>,
    project: State<'_, CurrentProject>,
    canvas_channel: State<'_, CanvasChannel>,
) -> Result<LayerCommit, Error> {
    check_stroke(&points, "a clone stroke")?;
    let (commit, shown, layer) = {
        let mut project = project.project.lock().await;
        let project = project.as_mut().context("no project is open")?;
        let renderer = desktop.renderer();
        let snapshot = project.snapshot();
        let (width, height) = page_size(&snapshot, page)?;
        let (mask, bounds) =
            tokio_rayon::spawn(move || stroke_mask(width, height, &points)).await?;
        let planes = planes(&snapshot, page, &renderer).await?;
        let (commit, layer) = project
            .edit_raster(page, None, &renderer, move |image| {
                let area = [
                    bounds.x as u32,
                    bounds.y as u32,
                    bounds.width as u32,
                    bounds.height as u32,
                ];
                clone_stroke(image, &planes, &mask, area, offset);
            })
            .await?;
        project.record_commit(&commit);
        (commit, project.active_page(), layer)
    };
    desktop
        .synchronize(&commit.snapshot, shown, &commit)
        .await?;
    canvas_channel.channel.publish(desktop.canvas_state());
    Ok(LayerCommit {
        revision: commit.revision,
        layer,
    })
}

async fn planes(
    snapshot: &Snapshot,
    page: EntityId,
    images: &Renderer,
) -> anyhow::Result<Vec<Plane>> {
    let mut planes = Vec::new();
    // The same layer `Project::edit_raster` picks to paint on.
    let mut target = None;
    let mut entities = vec![page];
    for entity in snapshot.children(page)? {
        let Some(raster) = snapshot.component::<RasterLayer>(entity)? else {
            continue;
        };
        if raster.kind == RasterLayerKind::Cleanup {
            target.get_or_insert(entity);
        }
        entities.push(entity);
    }
    let source = AssetRole::new("source")?;
    for entity in entities {
        if snapshot
            .component::<Visibility>(entity)?
            .is_some_and(|visibility| !visibility.visible)
        {
            continue;
        }
        if Some(entity) == target {
            planes.push(Plane::Target);
            continue;
        }
        let Some(asset) = snapshot.asset(entity, &source)? else {
            continue;
        };
        let (width, height, pixels) = match images.decoded_pixels(asset.blob) {
            Some(decoded) => decoded,
            None => {
                let encoded: Arc<[u8]> = Arc::from(&snapshot.read_blob(asset.blob).await?[..]);
                let bytes = Arc::clone(&encoded);
                let image = tokio_rayon::spawn(move || {
                    image::load_from_memory(&bytes).map(|image| image.to_rgba8())
                })
                .await?;
                let (width, height) = image.dimensions();
                // The next stroke copies from the same page.
                images.keep_decoded(asset.blob, width, height, encoded, image.as_raw().clone());
                (width, height, image.into_raw().into())
            }
        };
        planes.push(Plane::Other {
            width,
            height,
            pixels,
        });
    }
    Ok(planes)
}

/// Paints `mask` within `area` (`[x, y, width, height]`) onto `target` with what lies
/// `offset` away. It copies the page as it was before the stroke, so that a stroke
/// running over what it copies doesn't smear it, and nothing from off the page.
fn clone_stroke(
    target: &mut RgbaImage,
    planes: &[Plane],
    mask: &GrayImage,
    area: [u32; 4],
    offset: [i32; 2],
) {
    let (width, height) = target.dimensions();
    let [left, top, columns, rows] = area;
    let [dx, dy] = offset.map(i64::from);
    let moved =
        |start: u32, by: i64, limit: u32| (i64::from(start) + by).clamp(0, i64::from(limit)) as u32;
    let (x0, x1) = (moved(left, dx, width), moved(left + columns, dx, width));
    let (y0, y1) = (moved(top, dy, height), moved(top + rows, dy, height));
    let mut copy = RgbaImage::new(x1 - x0, y1 - y0);
    for plane in planes {
        let (plane_width, plane_height, pixels) = match plane {
            Plane::Target => (width, height, target.as_raw().as_slice()),
            Plane::Other {
                width,
                height,
                pixels,
            } => (*width, *height, &pixels[..]),
        };
        let Some(view) =
            ImageBuffer::<Rgba<u8>, &[u8]>::from_raw(plane_width, plane_height, pixels)
        else {
            continue;
        };
        imageops::overlay(
            &mut copy,
            &*imageops::crop_imm(&view, x0, y0, x1 - x0, y1 - y0),
            0,
            0,
        );
    }
    for y in top..(top + rows).min(height) {
        for x in left..(left + columns).min(width) {
            let coverage = mask.get_pixel(x, y).0[0];
            let (from_x, from_y) = (
                i64::from(x) + dx - i64::from(x0),
                i64::from(y) + dy - i64::from(y0),
            );
            if coverage == 0
                || !(0..i64::from(copy.width())).contains(&from_x)
                || !(0..i64::from(copy.height())).contains(&from_y)
            {
                continue;
            }
            let Rgba([r, g, b, a]) = *copy.get_pixel(from_x as u32, from_y as u32);
            let alpha = ((u16::from(a) * u16::from(coverage) + 127) / 255) as u8;
            target.get_pixel_mut(x, y).blend(&Rgba([r, g, b, alpha]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Rgba<u8> = Rgba([255, 0, 0, 255]);
    const WHITE: Rgba<u8> = Rgba([255; 4]);
    const CLEAR: Rgba<u8> = Rgba([0; 4]);

    fn page(red: impl Fn(u32, u32) -> bool) -> Plane {
        let image = RgbaImage::from_fn(32, 16, |x, y| if red(x, y) { RED } else { WHITE });
        Plane::Other {
            width: 32,
            height: 16,
            pixels: image.into_raw().into(),
        }
    }

    fn covered(left: u32, columns: u32) -> GrayImage {
        GrayImage::from_fn(32, 16, |x, y| {
            image::Luma([if (left..left + columns).contains(&x) && y < 4 {
                255
            } else {
                0
            }])
        })
    }

    #[test]
    fn a_stroke_copies_what_lies_its_offset_away() {
        let planes = [page(|x, _| x < 4), Plane::Target];
        let mut cleanup = RgbaImage::new(32, 16);
        clone_stroke(
            &mut cleanup,
            &planes,
            &covered(20, 4),
            [20, 0, 4, 4],
            [-20, 0],
        );
        assert_eq!(*cleanup.get_pixel(20, 0), RED);
        assert_eq!(*cleanup.get_pixel(19, 0), CLEAR);
        // Nothing comes from off the page.
        clone_stroke(
            &mut cleanup,
            &planes,
            &covered(8, 4),
            [8, 0, 4, 4],
            [-20, 0],
        );
        assert_eq!(*cleanup.get_pixel(8, 0), CLEAR);
    }

    #[test]
    fn a_stroke_over_its_own_source_does_not_smear() {
        // One red column, copied four to the right by a stroke that covers both.
        let planes = [page(|x, _| x == 4), Plane::Target];
        let mut cleanup = RgbaImage::new(32, 16);
        clone_stroke(
            &mut cleanup,
            &planes,
            &covered(4, 12),
            [4, 0, 12, 4],
            [-4, 0],
        );
        assert_eq!(*cleanup.get_pixel(8, 0), RED);
        assert_eq!(*cleanup.get_pixel(12, 0), WHITE);
    }
}
