//! Takes back the cleaning done for text regions that are being deleted.
//!
//! A text region is what ties a text layer to its cleaning: detection and the
//! OCR brush make one, a hand-drawn text box has none.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    io::Cursor,
    sync::Arc,
};

use anyhow::{Context as _, Result, ensure};
use image::{
    ExtendedColorType, GrayImage, ImageEncoder as _, Luma, Rgba,
    codecs::png::{CompressionType, FilterType, PngEncoder},
};
use imageproc::{distance_transform::Norm, morphology::dilate};
use koharu_ml::lama::HALO_RADIUS;
use koharu_scene::{
    AssetInput, AssetMetadata, AssetRole, Edit, EntityId, Geometry, Origin, Point, RasterLayer,
    RasterLayerKind, Region, RegionSpec as _, RemovePolicy, Snapshot, TextRegion,
};

use crate::stages::MASK_ROLES;

/// The changes that bring back the artwork under the text regions being deleted:
/// their lettering leaves the page masks, so that no later cleaning paints it
/// again, and what was painted for it leaves the cleanup layer.
#[derive(Default)]
pub struct LetteringRemoval {
    rewrites: Vec<(EntityId, AssetRole, AssetInput)>,
    emptied: Vec<EntityId>,
}

impl LetteringRemoval {
    /// Works out the removal for `regions`. Layers in `deleted` go away whole,
    /// so they are left alone.
    pub async fn plan(
        snapshot: &Snapshot,
        regions: &[EntityId],
        deleted: &[EntityId],
    ) -> Result<Self> {
        let going = regions.iter().copied().collect::<BTreeSet<_>>();
        let mut pages = BTreeSet::new();
        for &region in regions {
            let mut page = region;
            while let Some(parent) = snapshot.parent(page)? {
                page = parent;
            }
            pages.insert(page);
        }
        let mut removal = Self::default();
        for page in pages {
            removal
                .plan_page(snapshot, page, &going, deleted)
                .await
                .with_context(|| format!("failed to take back the cleaning of page {page}"))?;
        }
        Ok(removal)
    }

    /// Adds the removal to a user edit.
    pub fn apply(self, edit: &mut Edit) -> koharu_scene::Result<()> {
        for (entity, role, asset) in self.rewrites {
            edit.rewrite_asset(entity, &role, asset)?;
        }
        for layer in self.emptied {
            edit.remove_entity(layer, RemovePolicy::Cascade)?;
        }
        Ok(())
    }

    async fn plan_page(
        &mut self,
        snapshot: &Snapshot,
        page: EntityId,
        going: &BTreeSet<EntityId>,
        deleted: &[EntityId],
    ) -> Result<()> {
        let value = snapshot.page(page)?.page()?;
        let size = (value.width.round() as u32, value.height.round() as u32);
        let mut footprints = Vec::new();
        for entity in snapshot.descendants(page)? {
            let Some(region) = entity.component::<Region>()? else {
                continue;
            };
            if region.kind != TextRegion::kind() {
                continue;
            }
            let Some(geometry) = entity.component::<Geometry>()? else {
                continue;
            };
            footprints.push(Footprint {
                frame: geometry.points,
                // Detection traces the glyphs; a box drawn with the OCR brush is
                // all there is to go by, and everything cleaned lies inside it.
                drawn: region.origin == Origin::User,
                going: going.contains(&entity.id()),
            });
        }

        let mut masks = Vec::new();
        for role in MASK_ROLES {
            let role = AssetRole::new(role)?;
            if let Some(asset) = snapshot.asset(page, &role)? {
                masks.push((role, snapshot.read_blob(asset.blob).await?));
            }
        }
        let source = AssetRole::new("source")?;
        let mut cleanups = Vec::new();
        for layer in snapshot.children(page)? {
            if !deleted.contains(&layer)
                && snapshot
                    .component::<RasterLayer>(layer)?
                    .is_some_and(|raster| raster.kind == RasterLayerKind::Cleanup)
                && let Some(asset) = snapshot.asset(layer, &source)?
            {
                cleanups.push((layer, snapshot.read_blob(asset.blob).await?));
            }
        }
        if cleanups.is_empty() && masks.is_empty() {
            return Ok(());
        }

        // Whole-page work, so off the async runtime.
        let (rewrites, emptied) = tokio_rayon::spawn(move || -> Result<_> {
            let mut masks = masks
                .into_iter()
                .map(|(role, bytes)| {
                    let mask = image::load_from_memory(&bytes)?.to_luma8();
                    ensure!(mask.dimensions() == size, "a page mask has the wrong size");
                    Ok((role, mask))
                })
                .collect::<Result<Vec<_>>>()?;
            let mut lettering = GrayImage::new(size.0, size.1);
            for (_, mask) in &masks {
                for (target, value) in lettering.iter_mut().zip(mask.as_raw()) {
                    // The threshold inpainting reads a mask with.
                    if *value >= 127 {
                        *target = u8::MAX;
                    }
                }
            }
            let (removed, kept) = split_lettering(&lettering, footprints);
            let mut rewrites = Vec::new();
            let mut emptied = Vec::new();
            if removed.iter().all(|value| *value == 0) {
                return Ok((rewrites, emptied));
            }

            for (role, mask) in &mut masks {
                let mut changed = false;
                for (value, removed) in mask.iter_mut().zip(removed.as_raw()) {
                    if *removed != 0 && *value != 0 {
                        *value = 0;
                        changed = true;
                    }
                }
                if changed {
                    let bytes = encode(
                        mask.as_raw(),
                        size,
                        ExtendedColorType::L8,
                        CompressionType::Fast,
                        FilterType::NoFilter,
                    )?;
                    rewrites.push((page, role.clone(), bytes));
                }
            }

            // Cleaning also repaints a halo around the masked pixels. One pixel
            // more than the model reaches covers the rounding of the distance.
            let reach = HALO_RADIUS + 1;
            let removed_reach = dilate(&removed, Norm::L2, reach);
            let kept_reach = dilate(&kept, Norm::L2, reach);
            for (layer, bytes) in cleanups {
                let mut overlay = image::load_from_memory(&bytes)?.to_rgba8();
                ensure!(
                    overlay.dimensions() == size,
                    "the cleanup layer has the wrong size"
                );
                let mut changed = false;
                for (x, y, pixel) in overlay.enumerate_pixels_mut() {
                    let cleared = removed.get_pixel(x, y)[0] != 0
                        || (removed_reach.get_pixel(x, y)[0] != 0
                            && kept_reach.get_pixel(x, y)[0] == 0);
                    if cleared && pixel[3] != 0 {
                        *pixel = Rgba([0; 4]);
                        changed = true;
                    }
                }
                if !changed {
                    continue;
                }
                // An empty cleanup layer would still keep the page from being
                // cleaned again.
                if overlay.pixels().all(|pixel| pixel[3] == 0) {
                    emptied.push(layer);
                    continue;
                }
                let bytes = encode(
                    overlay.as_raw(),
                    size,
                    ExtendedColorType::Rgba8,
                    CompressionType::Default,
                    FilterType::Adaptive,
                )?;
                rewrites.push((layer, source.clone(), bytes));
            }
            Ok((rewrites, emptied))
        })
        .await?;
        self.rewrites.extend(rewrites);
        self.emptied.extend(emptied);
        Ok(())
    }
}

fn encode(
    pixels: &[u8],
    (width, height): (u32, u32),
    color: ExtendedColorType,
    compression: CompressionType,
    filter: FilterType,
) -> Result<AssetInput> {
    let mut bytes = Cursor::new(Vec::new());
    PngEncoder::new_with_quality(&mut bytes, compression, filter)
        .write_image(pixels, width, height, color)?;
    Ok(AssetInput::new(
        Arc::<[u8]>::from(bytes.into_inner()),
        "image/png",
        AssetMetadata {
            width: Some(width),
            height: Some(height),
            attributes: BTreeMap::new(),
        },
    ))
}

/// A text region of a page.
struct Footprint {
    frame: Vec<Point>,
    /// Drawn by hand, so the whole frame was cleaned rather than traced glyphs.
    drawn: bool,
    going: bool,
}

impl Footprint {
    /// The indices of the page pixels whose centers lie inside the frame.
    fn pixels(&self, (width, height): (u32, u32)) -> impl Iterator<Item = usize> + '_ {
        let [left, top, right, bottom] = self.bounds();
        let clip = |value: f64, limit: u32| value.clamp(0.0, f64::from(limit)) as u32;
        let columns = clip(left.floor(), width)..clip(right.ceil(), width);
        (clip(top.floor(), height)..clip(bottom.ceil(), height)).flat_map(move |y| {
            columns
                .clone()
                .filter(move |&x| self.contains(f64::from(x) + 0.5, f64::from(y) + 0.5))
                .map(move |x| y as usize * width as usize + x as usize)
        })
    }

    fn bounds(&self) -> [f64; 4] {
        self.frame.iter().fold(
            [f64::MAX, f64::MAX, f64::MIN, f64::MIN],
            |[left, top, right, bottom], point| {
                [
                    left.min(point.x),
                    top.min(point.y),
                    right.max(point.x),
                    bottom.max(point.y),
                ]
            },
        )
    }

    fn area(&self) -> f64 {
        let [left, top, right, bottom] = self.bounds();
        (right - left) * (bottom - top)
    }

    /// Even-odd rule.
    fn contains(&self, x: f64, y: f64) -> bool {
        let mut inside = false;
        let mut previous = self.frame.last();
        for point in &self.frame {
            if let Some(last) = previous
                && (point.y > y) != (last.y > y)
                && x < point.x + (y - point.y) / (last.y - point.y) * (last.x - point.x)
            {
                inside = !inside;
            }
            previous = Some(point);
        }
        inside
    }
}

/// Splits the lettering of a page between the regions that go and those that
/// stay, as `(removed, kept)` masks.
///
/// A detected region owns the mask pixels inside its frame and those connected
/// to them, which reach past the frame by the mask's closing and dilation. Where
/// two regions' lettering is joined, each takes what is nearer to it.
fn split_lettering(mask: &GrayImage, mut footprints: Vec<Footprint>) -> (GrayImage, GrayImage) {
    const REMOVED: u8 = 1;
    const KEPT: u8 = 2;
    let size @ (width, height) = mask.dimensions();
    let lettering = mask.as_raw();
    let tag = |footprint: &Footprint| if footprint.going { REMOVED } else { KEPT };
    let mut owner = vec![0_u8; lettering.len()];

    // Larger first, so that a small frame inside a large one keeps its pixels.
    footprints.sort_by(|left, right| right.area().total_cmp(&left.area()));
    for footprint in footprints.iter().filter(|footprint| !footprint.drawn) {
        for index in footprint.pixels(size) {
            if lettering[index] != 0 {
                owner[index] = tag(footprint);
            }
        }
    }
    // Kept seeds go first, so that a tie goes to the text that stays.
    let mut queue = [KEPT, REMOVED]
        .into_iter()
        .flat_map(|wanted| {
            owner
                .iter()
                .enumerate()
                .filter(move |(_, value)| **value == wanted)
                .map(|(index, _)| index)
        })
        .collect::<VecDeque<_>>();
    while let Some(index) = queue.pop_front() {
        let (x, y) = (index as u32 % width, index as u32 / width);
        for next_y in y.saturating_sub(1)..=(y + 1).min(height - 1) {
            for next_x in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                let next = next_y as usize * width as usize + next_x as usize;
                if lettering[next] != 0 && owner[next] == 0 {
                    owner[next] = owner[index];
                    queue.push_back(next);
                }
            }
        }
    }

    // A drawn box covers its whole frame; one that stays protects it.
    for footprint in footprints.iter().filter(|f| f.drawn && f.going) {
        for index in footprint.pixels(size) {
            if owner[index] != KEPT {
                owner[index] = REMOVED;
            }
        }
    }
    for footprint in footprints.iter().filter(|f| f.drawn && !f.going) {
        for index in footprint.pixels(size) {
            owner[index] = KEPT;
        }
    }

    let removed = GrayImage::from_fn(width, height, |x, y| {
        let index = y as usize * width as usize + x as usize;
        Luma([if owner[index] == REMOVED { u8::MAX } else { 0 }])
    });
    let kept = GrayImage::from_fn(width, height, |x, y| {
        let index = y as usize * width as usize + x as usize;
        let kept = owner[index] == KEPT || (owner[index] == 0 && lettering[index] != 0);
        Luma([if kept { u8::MAX } else { 0 }])
    });
    (removed, kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(left: f64, top: f64, width: f64, height: f64, going: bool) -> Footprint {
        Footprint {
            frame: Geometry::rectangle(left, top, width, height).points,
            drawn: false,
            going,
        }
    }

    fn mask_of(rectangles: &[[u32; 4]]) -> GrayImage {
        GrayImage::from_fn(100, 40, |x, y| {
            let inside = rectangles.iter().any(|&[left, top, right, bottom]| {
                (left..right).contains(&x) && (top..bottom).contains(&y)
            });
            Luma([if inside { u8::MAX } else { 0 }])
        })
    }

    #[test]
    fn lettering_past_its_frame_goes_with_it_and_other_lettering_stays() {
        let mask = mask_of(&[[5, 5, 35, 25], [60, 5, 80, 25]]);

        let (removed, kept) = split_lettering(
            &mask,
            vec![
                frame(10.0, 10.0, 20.0, 10.0, true),
                frame(60.0, 5.0, 20.0, 20.0, false),
            ],
        );

        assert_eq!(removed, mask_of(&[[5, 5, 35, 25]]));
        assert_eq!(kept, mask_of(&[[60, 5, 80, 25]]));
    }

    #[test]
    fn joined_lettering_is_split_between_its_regions() {
        let mask = mask_of(&[[10, 10, 90, 20]]);

        let (removed, kept) = split_lettering(
            &mask,
            vec![
                frame(10.0, 10.0, 20.0, 10.0, true),
                frame(70.0, 10.0, 20.0, 10.0, false),
            ],
        );

        assert_eq!(removed, mask_of(&[[10, 10, 50, 20]]));
        assert_eq!(kept, mask_of(&[[50, 10, 90, 20]]));
    }

    #[test]
    fn a_small_frame_inside_a_large_one_keeps_its_own_pixels() {
        let mask = mask_of(&[[20, 10, 30, 20], [60, 10, 70, 20]]);

        let (removed, _) = split_lettering(
            &mask,
            vec![
                frame(20.0, 10.0, 10.0, 10.0, true),
                frame(0.0, 0.0, 100.0, 40.0, false),
            ],
        );

        assert_eq!(removed, mask_of(&[[20, 10, 30, 20]]));
    }

    #[test]
    fn a_drawn_box_covers_its_frame_but_not_the_lettering_of_others() {
        let mask = mask_of(&[[40, 10, 60, 20]]);
        let mut drawn = frame(30.0, 5.0, 40.0, 20.0, true);
        drawn.drawn = true;

        let (removed, kept) =
            split_lettering(&mask, vec![drawn, frame(40.0, 10.0, 20.0, 10.0, false)]);

        assert_eq!(removed.get_pixel(35, 7), &Luma([u8::MAX]));
        assert_eq!(removed.get_pixel(45, 15), &Luma([0]));
        assert_eq!(kept, mask);
    }
}
