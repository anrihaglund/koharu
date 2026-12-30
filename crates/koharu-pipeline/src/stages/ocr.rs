use std::sync::{Arc, Mutex};

use super::{StageInput, StageProcessor, finish, generation};
use crate::{ModelCell, OcrModel, scope::geometry_extents};
use anyhow::{Context as _, Result, anyhow, bail, ensure};
use async_trait::async_trait;
use image::{DynamicImage, GrayImage, RgbImage};
use koharu_ml::hayai_ocr::HayaiOcr;
use koharu_scene::{
    Authored, EntityId, Geometry, LanguageTag, OcrAnalysis, Origin, RecognizedFrom, Region,
    RegionSpec, SourceText, TextDirection, TextRegion,
};

const PRODUCER: &str = "dev.koharu.pipeline.ocr";

pub(super) struct Processor {
    config: OcrModel,
    device: koharu_ml::Device,
    model: ModelCell<Model>,
}

impl Processor {
    pub(super) fn new(config: OcrModel, device: koharu_ml::Device) -> Self {
        Self {
            config,
            device,
            model: ModelCell::new(),
        }
    }
}

#[async_trait]
impl StageProcessor for Processor {
    fn model(&self) -> &'static str {
        "hayai-ocr"
    }

    fn unload(&self) -> bool {
        self.model.unload()
    }

    async fn load(&self) -> Result<()> {
        self.model
            .ensure(|| async {
                let cpu = self.device.backend == koharu_ml::Backend::Cpu;
                Model::load(koharu_ml::ready(cpu).await?, &self.config).await
            })
            .await
    }

    async fn process(&self, input: StageInput) -> Result<koharu_scene::Patch> {
        self.model
            .lock()
            .await
            .as_ref()
            .ok_or_else(|| anyhow!("OCR model is not loaded"))?
            .run(input)
            .await
    }
}

struct Model(Arc<Mutex<HayaiOcr>>, koharu_ml::Device);

impl Model {
    async fn load(device: koharu_ml::Device, config: &OcrModel) -> Result<Self> {
        let OcrModel::HayaiOcr = config;
        Ok(Self(
            Arc::new(Mutex::new(HayaiOcr::load(device.clone()).await?)),
            device,
        ))
    }

    async fn run(&self, input: StageInput) -> Result<koharu_scene::Patch> {
        let model_name = "hayai-ocr";
        let page = input.page;
        let mut targets = Vec::new();
        let source = input
            .images
            .get(&input.scene, page, "source")
            .await?
            .ok_or_else(|| anyhow!("page {page} has no source image"))?;
        let visible = input
            .ocr_mask
            .as_ref()
            .filter(|mask| mask.page == page)
            .map(|mask| {
                image::load_from_memory(&mask.png)
                    .map(|mask| mask.to_luma8())
                    .context("the OCR mask is not a readable image")
            })
            .transpose()?;
        for entity in input.scene.descendants(page)? {
            let region = entity.id();
            if !input.contains_entity(region)? {
                continue;
            }
            let is_text_region = input
                .scene
                .component::<Region>(region)?
                .is_some_and(|value| value.kind == TextRegion::kind());
            if !is_text_region {
                continue;
            }
            let geometry = input
                .scene
                .component::<Geometry>(region)?
                .ok_or_else(|| anyhow!("text region {region} has no geometry"))?;
            let (crop, left, top) = crop(&source, &geometry)
                .with_context(|| format!("text region {region} is outside its source image"))?;
            let crop = match &visible {
                Some(mask) => keep_visible(&crop, mask, left, top),
                None => crop,
            };
            for relation in input.scene.relations_to_as::<RecognizedFrom>(region) {
                let content = relation.value().source;
                let previous = input.scene.component::<SourceText>(content)?;
                if previous
                    .as_ref()
                    .is_some_and(|value| matches!(value.text.origin, Origin::User))
                {
                    continue;
                }
                targets.push(OcrTarget {
                    content,
                    region,
                    geometry: geometry.clone(),
                    previous,
                    image: crop.clone(),
                });
            }
        }

        let results = infer_text(self.0.clone(), self.1.clone(), targets, |model, images| {
            model.inference(images)
        })
        .await?;

        let generation = generation(PRODUCER, model_name)?;
        let mut edit = input.scene.edit_as(generation.clone());
        edit.observe_assets(page)?;
        for result in &results {
            edit.observe::<Region>(result.region)?;
            edit.observe::<Geometry>(result.region)?;
            edit.observe::<SourceText>(result.content)?;
        }
        for result in results {
            let language = result
                .previous
                .and_then(|value| value.language)
                .or_else(|| LanguageTag::new("ja-JP").ok());
            edit.set(
                result.content,
                &SourceText {
                    text: Authored::generated(result.text, generation.clone()),
                    language,
                },
            )?;
            let (min_x, min_y, max_x, max_y) = geometry_extents(&result.geometry)
                .ok_or_else(|| anyhow!("text region {} has empty geometry", result.region))?;
            edit.set(
                result.region,
                &OcrAnalysis {
                    origin: Origin::Generated(generation.clone()),
                    direction: if max_y - min_y >= (max_x - min_x) * 1.15 {
                        TextDirection::Vertical
                    } else {
                        TextDirection::Horizontal
                    },
                    confidence: None,
                    line_boundaries: Vec::new(),
                },
            )?;
        }
        finish(edit)
    }
}

struct OcrTarget {
    content: EntityId,
    region: EntityId,
    geometry: Geometry,
    previous: Option<SourceText>,
    image: DynamicImage,
}

struct OcrResult {
    content: EntityId,
    region: EntityId,
    geometry: Geometry,
    previous: Option<SourceText>,
    text: String,
}

async fn infer_text<M: Send + 'static>(
    model: Arc<Mutex<M>>,
    device: koharu_ml::Device,
    targets: Vec<OcrTarget>,
    inference: impl Fn(&M, &[DynamicImage]) -> Result<Vec<String>> + Send + Sync + 'static,
) -> Result<Vec<OcrResult>> {
    tokio_rayon::spawn(move || {
        koharu_ml::make_current(&device);
        let model = model
            .lock()
            .map_err(|_| anyhow!("OCR model lock is poisoned"))?;
        read_in_batches(targets, |images| inference(&model, images))
    })
    .await
}

/// How many crops the model reads together.
const OCR_BATCH: usize = 8;

/// Reads the crops in batches. A batch is padded to its largest crop, so crops of
/// similar size go together.
fn read_in_batches(
    mut targets: Vec<OcrTarget>,
    inference: impl Fn(&[DynamicImage]) -> Result<Vec<String>>,
) -> Result<Vec<OcrResult>> {
    targets
        .sort_by_key(|target| u64::from(target.image.width()) * u64::from(target.image.height()));
    let mut results = Vec::with_capacity(targets.len());
    let mut targets = targets.into_iter().peekable();
    while targets.peek().is_some() {
        let (images, batch): (Vec<_>, Vec<_>) = targets
            .by_ref()
            .take(OCR_BATCH)
            .map(|target| {
                (
                    target.image,
                    (
                        target.content,
                        target.region,
                        target.geometry,
                        target.previous,
                    ),
                )
            })
            .unzip();
        let texts = inference(&images)?;
        ensure!(
            texts.len() == images.len(),
            "OCR returned {} texts for {} crops",
            texts.len(),
            images.len()
        );
        results.extend(batch.into_iter().zip(texts).map(
            |((content, region, geometry, previous), text)| OcrResult {
                content,
                region,
                geometry,
                previous,
                text: normalize_ocr_text(text),
            },
        ));
    }
    Ok(results)
}

// Manga OCR can emit replacement-box glyphs for an isolated Japanese ellipsis.
// Normalize only an all-placeholder sequence so ordinary OCR output is preserved.
fn normalize_ocr_text(text: String) -> String {
    let visible = text
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<Vec<_>>();
    if visible.len() >= 2
        && visible
            .iter()
            .all(|character| matches!(character, '☐' | '□' | '▢' | '▣' | '�'))
    {
        "…".to_owned()
    } else {
        text
    }
}

/// The crop with everything the mask hides painted over in the surrounding background colour
/// (the per-channel median of the hidden pixels within a few pixels of the visible area), so
/// the model reads only what the user marked. `left`/`top` place the crop on the page mask.
fn keep_visible(crop: &DynamicImage, mask: &GrayImage, left: u32, top: u32) -> DynamicImage {
    const RING: i64 = 3;
    let mut image: RgbImage = crop.to_rgb8();
    let (width, height) = image.dimensions();
    let shown = |x: i64, y: i64| {
        x >= 0
            && y >= 0
            && x < i64::from(width)
            && y < i64::from(height)
            && mask
                .get_pixel_checked(left + x as u32, top + y as u32)
                .is_some_and(|pixel| pixel[0] != 0)
    };
    let mut around: [Vec<u8>; 3] = Default::default();
    for y in 0..height {
        for x in 0..width {
            let (x, y) = (i64::from(x), i64::from(y));
            if shown(x, y) {
                continue;
            }
            let near = (-RING..=RING).any(|dy| (-RING..=RING).any(|dx| shown(x + dx, y + dy)));
            if near {
                let pixel = image.get_pixel(x as u32, y as u32);
                for (samples, value) in around.iter_mut().zip(pixel.0) {
                    samples.push(value);
                }
            }
        }
    }
    let background = around.map(|mut samples| {
        samples.sort_unstable();
        samples.get(samples.len() / 2).copied().unwrap_or(255)
    });
    for y in 0..height {
        for x in 0..width {
            if !shown(i64::from(x), i64::from(y)) {
                image.put_pixel(x, y, image::Rgb(background));
            }
        }
    }
    DynamicImage::ImageRgb8(image)
}

fn crop(source: &DynamicImage, geometry: &Geometry) -> Result<(DynamicImage, u32, u32)> {
    let (min_x, min_y, max_x, max_y) =
        geometry_extents(geometry).ok_or_else(|| anyhow!("geometry is empty"))?;
    let x = min_x.floor().max(0.0) as u32;
    let y = min_y.floor().max(0.0) as u32;
    let right = max_x.ceil().max(0.0).min(f64::from(source.width())) as u32;
    let bottom = max_y.ceil().max(0.0).min(f64::from(source.height())) as u32;
    if right <= x || bottom <= y {
        bail!("geometry does not overlap the image");
    }
    Ok((source.crop_imm(x, y, right - x, bottom - y), x, y))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::{OCR_BATCH, OcrTarget, keep_visible, normalize_ocr_text, read_in_batches};
    use image::{DynamicImage, GrayImage, Luma, Rgb, RgbImage};
    use koharu_scene::{EntityId, Geometry, Origin};

    #[test]
    fn every_crop_is_read_once_beside_crops_of_its_size() {
        let targets = (1..=20u32)
            .map(|index| OcrTarget {
                content: EntityId::new(),
                region: EntityId::new(),
                geometry: Geometry {
                    origin: Origin::User,
                    points: Vec::new(),
                },
                previous: None,
                // Widths out of order, so the batches have to be sorted.
                image: DynamicImage::new_rgb8(1 + index * 7 % 20, 1),
            })
            .collect::<Vec<_>>();
        let widths = targets
            .iter()
            .map(|target| (target.content, target.image.width()))
            .collect::<std::collections::HashMap<_, _>>();
        let batches = RefCell::new(Vec::new());
        let results = read_in_batches(targets, |images| {
            batches.borrow_mut().push(images.len());
            Ok(images
                .iter()
                .map(|image| image.width().to_string())
                .collect())
        })
        .unwrap();
        assert_eq!(*batches.borrow(), [OCR_BATCH, OCR_BATCH, 4]);
        assert_eq!(results.len(), 20);
        let mut previous = 0;
        for result in results {
            assert_eq!(result.text, widths[&result.content].to_string());
            assert!(widths[&result.content] >= previous);
            previous = widths[&result.content];
        }
    }

    #[test]
    fn only_the_visible_area_survives_and_the_rest_takes_the_nearby_background() {
        // A white 20x10 crop at page offset (5, 7) with a dark glyph block inside the mask and
        // another dark block outside it.
        let mut crop = RgbImage::from_pixel(20, 10, Rgb([250, 250, 250]));
        for y in 3..6 {
            for x in 4..8 {
                crop.put_pixel(x, y, Rgb([0, 0, 0]));
            }
            for x in 14..18 {
                crop.put_pixel(x, y, Rgb([0, 0, 0]));
            }
        }
        let mut mask = GrayImage::new(60, 40);
        for y in (7 + 2)..(7 + 7) {
            for x in (5 + 2)..(5 + 10) {
                mask.put_pixel(x, y, Luma([255]));
            }
        }
        let result = keep_visible(&DynamicImage::ImageRgb8(crop), &mask, 5, 7).to_rgb8();
        assert_eq!(result.get_pixel(5, 4).0, [0, 0, 0]);
        assert_eq!(result.get_pixel(15, 4).0, [250, 250, 250]);
        assert_eq!(result.get_pixel(0, 0).0, [250, 250, 250]);
    }

    #[test]
    fn a_fully_visible_crop_is_unchanged() {
        let crop = RgbImage::from_fn(6, 6, |x, y| Rgb([x as u8 * 10, y as u8 * 10, 7]));
        let mask = GrayImage::from_pixel(6, 6, Luma([255]));
        let result = keep_visible(&DynamicImage::ImageRgb8(crop.clone()), &mask, 0, 0);
        assert_eq!(result.to_rgb8(), crop);
    }

    #[test]
    fn repeated_placeholder_glyphs_are_an_ellipsis() {
        assert_eq!(normalize_ocr_text("☐ ☐ ☐".to_owned()), "…");
        assert_eq!(normalize_ocr_text("□\n□".to_owned()), "…");
    }

    #[test]
    fn ordinary_text_and_single_boxes_are_unchanged() {
        assert_eq!(normalize_ocr_text("待って…".to_owned()), "待って…");
        assert_eq!(normalize_ocr_text("☐".to_owned()), "☐");
    }
}
