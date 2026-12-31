//! The whole network, and how it reads a page: propose, choose, paint.

use std::path::Path;

use anyhow::{Result, ensure};
use image::{DynamicImage, RgbImage};
use koharu_torch::{Device, IndexOp, Kind, Tensor};

use crate::nn;

use super::{
    Kind as Lettered, Layout, Lettering, Mask, Options,
    check::{Check, Close, Proposals},
    config::Config,
    convnext::ConvNext,
    detector::Detector,
    ink::{Detail, Ink},
    layers::{Mlp, bilinear},
    order::reading_order,
    vit::ViT,
};

/// The detector's classes that are lettering: text, sound effect, and the
/// lettering on an object, which is never kept.
const CLASSES: [i64; 3] = [0, 1, 3];
const TEXT: i64 = 0;
const EFFECT: i64 = 1;
/// How far past a box, in pixels of the page read, its mask may reach.
const REACH: i64 = 3;
/// The width of a box's query against the ink's last map, for each of the two
/// channels.
const LETTERS: i64 = 192;

#[derive(Debug)]
pub(super) struct Network {
    vs: nn::VarStore,
    config: Config,
    backbone: ConvNext,
    vit: ViT,
    detector: Detector,
    check: Check,
    close: Close,
    ink: Ink,
    letters: Mlp,
    detail: Detail,
}

/// What the detector makes of a page.
struct Seen {
    maps: Vec<Tensor>,
    vit: Vec<Tensor>,
    /// The likeliest proposals: boxes in the padded page's pixels, confidences,
    /// kinds, and queries.
    boxes: Tensor,
    scores: Tensor,
    kinds: Tensor,
    queries: Tensor,
}

/// A proposal taken as lettering.
struct Taken {
    proposal: usize,
    kind: Lettered,
    score: f32,
    bbox: [f32; 4],
}

impl Network {
    /// `kind` is the precision of the backbones and the mask stage; the
    /// detector, the check and the letters run in FP32, as they were taught.
    pub(super) fn new(config: Config, device: Device, kind: Kind) -> Result<Self> {
        ensure!(
            config.vit_taps.len() == 3,
            "the detector reads three ViT maps"
        );
        let vs = nn::VarStore::new(device, kind);
        let root = vs.root();
        let full = root.with_kind(Kind::Float);
        Ok(Self {
            backbone: ConvNext::new(&root / "backbone")?,
            vit: ViT::new(&root / "vit", config.vit_scale, &config.vit_taps)?,
            detector: Detector::new(&full / "detector")?,
            check: Check::new(&full / "check")?,
            close: Close::new(&root / "close")?,
            ink: Ink::new(&root / "ink")?,
            letters: Mlp::new(&full / "letters", &[256, 256, 256, 2 * LETTERS])?,
            detail: Detail::new(&root / "detail")?,
            config,
            vs,
        })
    }

    pub(super) fn load(&mut self, path: impl AsRef<Path>) -> Result<()> {
        self.vs.load(path)?;
        Ok(())
    }

    pub(super) fn read(&self, image: &DynamicImage, options: &Options) -> Result<Layout> {
        ensure!(
            image.width() > 0 && image.height() > 0,
            "cannot read an empty image"
        );
        let image = image.to_rgb8();
        let (width, height) = image.dimensions();
        let read = size_for(&self.config, width, height);
        let (page, x) = self.preprocess(&image, read)?;
        let seen = self.find(&x)?;
        let taken = self.choose(&page, &seen, options)?;
        let lettering = self.paint(&x, &seen, &taken, read, (width, height))?;
        Ok(Layout {
            width,
            height,
            lettering,
        })
    }

    /// The page at the size it is read, padded with white to multiples of 32,
    /// in `0..=1` and normalized.
    fn preprocess(
        &self,
        image: &RgbImage,
        (width, height): (u32, u32),
    ) -> Result<(Tensor, Tensor)> {
        let device = self.vs.root().device();
        let mut page = Tensor::from_slice(image.as_raw())?
            .view([i64::from(image.height()), i64::from(image.width()), 3])?
            .to(device)?
            .permute([2, 0, 1])?
            .unsqueeze(0)?
            .to_kind(Kind::Float)?
            .div_scalar(255.0)?;
        if (width, height) != image.dimensions() {
            page = page.internal_upsample_bilinear2d_aa(
                [i64::from(height), i64::from(width)],
                false,
                None::<f64>,
                None::<f64>,
            )?;
        }
        let pad = |length: u32| i64::from(length.next_multiple_of(32) - length);
        let page = page.pad(&[0, pad(width), 0, pad(height)][..], "constant", Some(1.0))?;
        let channels = |values: [f32; 3]| -> Result<Tensor> {
            Ok(Tensor::from_slice(&values)?
                .view([1, 3, 1, 1])?
                .to(device)?)
        };
        let x = page
            .sub_tensor(&channels([0.485, 0.456, 0.406])?, 1)?
            .div_tensor(&channels([0.229, 0.224, 0.225])?)?;
        Ok((page, x))
    }

    fn find(&self, x: &Tensor) -> Result<Seen> {
        let size = x.size();
        let input = x.to_kind(self.vs.kind())?;
        let maps = self.backbone.forward(&input)?;
        let vit = self.vit.forward(&input)?;
        let full = |tensors: &[Tensor]| {
            tensors
                .iter()
                .map(|tensor| tensor.to_kind(Kind::Float))
                .collect::<koharu_torch::Result<Vec<_>>>()
        };
        let vit = full(&vit)?;
        let proposals = self.detector.forward(&full(&maps[1..])?, &vit)?;

        let device = x.device();
        let classes = Tensor::from_slice(&CLASSES)?.to(device)?;
        let (scores, kinds) = proposals
            .logits
            .i(0)?
            .sigmoid()?
            .index_select(1, &classes)?
            .max_dim(1, false)?;
        let (scores, top) = scores.topk(self.config.proposals, 0, true, true)?;
        let (height, width) = (size[2] as f32, size[3] as f32);
        let scale = Tensor::from_slice(&[width, height, width, height])?.to(device)?;
        let boxes = proposals
            .boxes
            .i(0)?
            .index_select(0, &top)?
            .mul_tensor(&scale)?;
        let centre = boxes.narrow(1, 0, 2)?;
        let half = boxes.narrow(1, 2, 2)?.div_scalar(2.0)?;
        let boxes = Tensor::cat(
            &[&centre.sub_tensor(&half, 1)?, &centre.add_tensor(&half, 1)?],
            1,
        )?;
        Ok(Seen {
            maps,
            vit,
            boxes,
            scores,
            kinds: kinds.index_select(0, &top)?,
            queries: proposals.queries.i(0)?.index_select(0, &top)?,
        })
    }

    /// Text needs the detector's confidence. A sound effect needs the
    /// detector's logit and the check's together, and one the detector doubts is
    /// taken only where what is taken already covers less than half of it.
    fn choose(&self, page: &Tensor, seen: &Seen, options: &Options) -> Result<Vec<Taken>> {
        let rule = self.config.rule;
        let text_bar = options.text.unwrap_or(self.config.bar);
        // A person's floor is a confidence; the checkpoint's is a logit.
        let effect_bar = options
            .onomatopoeia
            .map_or(rule.bar, |floor| (floor / (1.0 - floor)).ln());
        let second_chance = options
            .onomatopoeia
            .map_or(rule.second_chance, |floor| floor.min(rule.second_chance));

        let size = page.size();
        let size = [size[2], size[3]];
        let kinds = seen.kinds.clamp_max(EFFECT)?;
        let proposals = Proposals {
            boxes: &seen.boxes,
            scores: &seen.scores,
            kinds: &kinds,
        };
        let check = self
            .check
            .forward(&proposals, &seen.queries, &seen.vit, size)?;

        let scores = Vec::<f32>::try_from(&seen.scores)?;
        let kinds = Vec::<i64>::try_from(&seen.kinds)?;
        let boxes = Vec::<f32>::try_from(seen.boxes.reshape([-1])?)?;
        let bbox =
            |index: usize| -> [f32; 4] { std::array::from_fn(|side| boxes[index * 4 + side]) };
        let mut said = Vec::<f32>::try_from(&check)?;

        let doubtful = (0..scores.len())
            .filter(|&index| kinds[index] == EFFECT && scores[index] >= second_chance)
            .collect::<Vec<_>>();
        if !doubtful.is_empty() {
            let at = indices(doubtful.iter().copied(), page.device())?;
            let closer = self.close.forward(
                page,
                &seen.boxes.index_select(0, &at)?,
                &seen.scores.index_select(0, &at)?,
                &check.index_select(0, &at)?,
            )?;
            for (&index, value) in doubtful.iter().zip(Vec::<f32>::try_from(&closer)?) {
                said[index] = value;
            }
        }

        let logit = |index: usize| {
            let score = scores[index].clamp(1e-5, 1.0 - 1e-5);
            (score / (1.0 - score)).ln() * (1.0 - rule.share) + rule.share * said[index]
        };
        let mut texts = (0..scores.len())
            .filter(|&index| kinds[index] == TEXT && scores[index] >= text_bar)
            .collect::<Vec<_>>();
        let (sure, mut unsure): (Vec<_>, Vec<_>) = (0..scores.len())
            .filter(|&index| {
                kinds[index] == EFFECT
                    && logit(index) >= effect_bar
                    && scores[index] >= second_chance
            })
            .partition(|&index| scores[index] >= self.config.bar);
        texts.extend(sure);
        unsure.sort_by(|&left, &right| logit(right).total_cmp(&logit(left)));
        let mut taken = texts;
        for index in unsure {
            let others = taken.iter().map(|&other| bbox(other)).collect::<Vec<_>>();
            if covered(bbox(index), &others) < 0.5 {
                taken.push(index);
            }
        }
        Ok(taken
            .into_iter()
            .map(|index| {
                let (kind, score) = if kinds[index] == TEXT {
                    (Lettered::Text, scores[index])
                } else {
                    (Lettered::Onomatopoeia, 1.0 / (1.0 + (-logit(index)).exp()))
                };
                Taken {
                    proposal: index,
                    kind,
                    score,
                    bbox: bbox(index),
                }
            })
            .collect())
    }

    /// Masks each taken box's ink, and returns the lettering in reading order.
    fn paint(
        &self,
        x: &Tensor,
        seen: &Seen,
        taken: &[Taken],
        (read_width, read_height): (u32, u32),
        (width, height): (u32, u32),
    ) -> Result<Vec<Lettering>> {
        if taken.is_empty() {
            return Ok(Vec::new());
        }
        let device = x.device();
        let kind = self.vs.kind();
        let size = x.size();
        let (rows, columns) = (size[2], size[3]);
        let low = self.config.low;
        let y = x.to_kind(kind)?;
        let found = self.ink.forward(&y, &seen.maps, &seen.vit)?;
        let last = found.last.i(0)?.to_kind(Kind::Float)?;
        let bias = self.ink.bias().to_kind(Kind::Float)?;

        let at = indices(taken.iter().map(|item| item.proposal), device)?;
        let queries = seen.queries.index_select(0, &at)?;
        let letters = self
            .letters
            .forward(&queries)?
            .mul_scalar(((2 * LETTERS) as f64).powf(-0.5))?
            .view([2 * taken.len() as i64, LETTERS])?;

        // Each box's logits over the rows and columns it reaches, and the
        // larger of them where the boxes of a kind overlap.
        let (read_rows, read_columns) = (i64::from(read_height), i64::from(read_width));
        let prior = Tensor::full([2, rows, columns], low, (Kind::Float, device))?;
        let mut logits = Vec::with_capacity(taken.len());
        for (index, item) in taken.iter().enumerate() {
            let [left, top, right, bottom] = item.bbox.map(|side| side.floor() as i64);
            let area = Area {
                left: (left - REACH).max(0),
                top: (top - REACH).max(0),
                right: (right + REACH + 1).min(read_columns),
                bottom: (bottom + REACH + 1).min(read_rows),
            };
            if area.width() <= 0 || area.height() <= 0 {
                logits.push(None);
                continue;
            }
            let crop = area
                .of(&last)?
                .reshape([LETTERS, area.width() * area.height()])?;
            let (strongest, _) = letters
                .narrow(0, 2 * index as i64, 2)?
                .matmul(&crop)?
                .add_tensor(&bias.unsqueeze(1)?, 1)?
                .view([2, area.height(), area.width()])?
                .max_dim(0, false)?;
            let own = strongest.clamp_min(low)?;
            let half = i64::from(item.kind == Lettered::Onomatopoeia);
            let held = area.of(&prior.i(half)?)?;
            let larger = held.maximum(&own)?;
            held.copy_(&larger, false)?;
            logits.push(Some((area, own)));
        }

        let (strongest, _) = prior.max_dim(0, false)?;
        let level = |map: &Tensor| -> koharu_torch::Result<Tensor> {
            let channels = map.size()[1];
            Tensor::layer_norm(
                &map.permute([0, 2, 3, 1])?,
                &[channels][..],
                None,
                None,
                1e-5,
                true,
            )?
            .permute([0, 3, 1, 2])
        };
        let shallow = seen.maps[2].to_kind(Kind::Float)?;
        let coarse = bilinear(&seen.vit[2], &shallow.size()[2..], false)?;
        let context = Tensor::cat(
            &[
                &level(&shallow)?,
                &found.middle.to_kind(Kind::Float)?,
                &level(&coarse)?,
            ],
            1,
        )?;
        let ink = Tensor::cat(
            &[
                &found.logits.to_kind(Kind::Float)?,
                &strongest.unsqueeze(0)?.unsqueeze(0)?,
            ],
            1,
        )?;
        let more = self
            .detail
            .forward(&context.to_kind(kind)?, &y, &ink.to_kind(kind)?)?
            .i(0)?
            .to_kind(Kind::Float)?;

        let mut lettering = Vec::with_capacity(taken.len());
        let scale = width.max(height) as f32 / read_width.max(read_height) as f32;
        for (item, own) in taken.iter().zip(logits) {
            let mask = match own {
                Some((area, own)) => {
                    let half = i64::from(item.kind == Lettered::Onomatopoeia);
                    let added = own.add_tensor(&area.of(&more.i(half)?)?, 1)?;
                    mask_of(
                        &added,
                        area,
                        (read_columns, read_rows),
                        (width, height),
                        low,
                    )?
                }
                None => Mask::default(),
            };
            let [left, top, right, bottom] = item.bbox.map(|side| side * scale);
            lettering.push(Lettering {
                kind: item.kind,
                score: item.score,
                bbox: [
                    left.clamp(0.0, width as f32),
                    top.clamp(0.0, height as f32),
                    right.clamp(0.0, width as f32),
                    bottom.clamp(0.0, height as f32),
                ],
                mask,
            });
        }
        // Deliberate divergence: upstream returns its pieces as it took them,
        // dialogue before sound effects. The app's layer schema, older than
        // this model, takes a page's lettering in reading order.
        let boxes = lettering.iter().map(|item| item.bbox).collect::<Vec<_>>();
        let mut slots = lettering.into_iter().map(Some).collect::<Vec<_>>();
        Ok(reading_order(&boxes)
            .into_iter()
            .map(|index| slots[index].take().expect("read once"))
            .collect())
    }
}

fn indices(proposals: impl Iterator<Item = usize>, device: Device) -> koharu_torch::Result<Tensor> {
    let values = proposals.map(|index| index as i64).collect::<Vec<_>>();
    Tensor::from_slice(&values)?.to(device)
}

/// The size a `width` × `height` page is read at: its longest side at most
/// `long_side`, and less where it would have more than `area` pixels.
fn size_for(config: &Config, width: u32, height: u32) -> (u32, u32) {
    let (short, long) = (width.min(height), width.max(height));
    let fitting = (config.area as f64 * f64::from(long) / f64::from(short)).sqrt() as u32 / 32 * 32;
    let side = config.long_side.min(fitting);
    let scaled = |length: u32| {
        (f64::from(length) * f64::from(side) / f64::from(long))
            .round_ties_even()
            .max(1.0) as u32
    };
    (scaled(width), scaled(height))
}

/// The share of a 24 × 24 grid of points inside `bbox` that lie in `others`.
fn covered([left, top, right, bottom]: [f32; 4], others: &[[f32; 4]]) -> f32 {
    let point = |low: f32, high: f32, index: u8| low + (high - low) * f32::from(index) / 25.0;
    let mut inside = 0u16;
    for row in 1..25 {
        let y = point(top, bottom, row);
        for column in 1..25 {
            let x = point(left, right, column);
            inside += u16::from(
                others
                    .iter()
                    .any(|other| x >= other[0] && x <= other[2] && y >= other[1] && y <= other[3]),
            );
        }
    }
    f32::from(inside) / 576.0
}

/// Rows and columns of the padded page.
#[derive(Debug, Clone, Copy)]
struct Area {
    left: i64,
    top: i64,
    right: i64,
    bottom: i64,
}

impl Area {
    fn width(self) -> i64 {
        self.right - self.left
    }

    fn height(self) -> i64 {
        self.bottom - self.top
    }

    /// The area of a tensor whose last two sides are the page's.
    fn of(self, tensor: &Tensor) -> koharu_torch::Result<Tensor> {
        let sides = tensor.size().len() as i64;
        tensor.narrow(sides - 2, self.top, self.height())?.narrow(
            sides - 1,
            self.left,
            self.width(),
        )
    }
}

/// The mask of the page's own pixels where `logits`, over `area` of the page as
/// read and `low` outside it, are 0 or more once scaled bilinearly.
fn mask_of(
    logits: &Tensor,
    area: Area,
    (read_width, read_height): (i64, i64),
    (width, height): (u32, u32),
    low: f64,
) -> Result<Mask> {
    let device = logits.device();
    let (width, height) = (i64::from(width), i64::from(height));
    let (region, x, y) = if (width, height) == (read_width, read_height) {
        (logits.ge_scalar(0.0)?, area.left, area.top)
    } else {
        // A pixel of `low` round the area, but at the page's edges, where
        // bilinear scaling repeats the last pixel.
        let around = Area {
            left: (area.left - 1).max(0),
            top: (area.top - 1).max(0),
            right: (area.right + 1).min(read_width),
            bottom: (area.bottom + 1).min(read_height),
        };
        let canvas = Tensor::full(
            [around.height(), around.width()],
            low,
            (Kind::Float, device),
        )?;
        canvas
            .narrow(0, area.top - around.top, area.height())?
            .narrow(1, area.left - around.left, area.width())?
            .copy_(logits, false)?;

        // The page's pixels the area can reach, and where each samples it.
        let span = |low: i64, high: i64, read: i64, full: i64| {
            let scale = full as f64 / read as f64;
            let first = ((low as f64 - 1.0) * scale).floor().max(0.0) as i64;
            let last = ((high as f64 + 1.0) * scale).ceil().min(full as f64) as i64;
            (first, last)
        };
        let (left, right) = span(area.left, area.right, read_width, width);
        let (top, bottom) = span(area.top, area.bottom, read_height, height);
        let sample = |first: i64, last: i64, read: i64, full: i64, start: i64, length: i64| {
            Tensor::arange_start(first, last, (Kind::Float, device))?
                .add_scalar(0.5, 1)?
                .mul_scalar(read as f64 / full as f64)?
                .sub_scalar(0.5, 1)?
                .sub_scalar(start as f64, 1)?
                .mul_scalar(2.0)?
                .add_scalar(1.0, 1)?
                .div_scalar(length as f64)?
                .sub_scalar(1.0, 1)
        };
        let columns = sample(left, right, read_width, width, around.left, around.width())?;
        let rows = sample(
            top,
            bottom,
            read_height,
            height,
            around.top,
            around.height(),
        )?;
        let size = [bottom - top, right - left];
        let grid = Tensor::stack(
            &[
                columns.unsqueeze(0)?.expand(size, false)?,
                rows.unsqueeze(1)?.expand(size, false)?,
            ],
            -1,
        )?;
        let sampled = Tensor::grid_sampler(
            &canvas.unsqueeze(0)?.unsqueeze(0)?,
            &grid.unsqueeze(0)?,
            0,
            1,
            false,
        )?;
        (sampled.i((0, 0))?.ge_scalar(0.0)?, left, top)
    };
    let size = region.size();
    let pixels = Vec::<u8>::try_from(region.to_kind(Kind::Uint8)?.reshape([-1])?)?;
    Ok(Mask::cropped(x as u32, y as u32, size[1] as u32, &pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_read_within_its_longest_side_and_area() {
        let config = Config {
            long_side: 1536,
            area: 1_671_168,
            vit_scale: 0.5625,
            vit_taps: vec![11, 17, 23],
            proposals: 100,
            bar: 0.4,
            rule: super::super::config::Rule {
                share: 0.7,
                bar: 0.2,
                second_chance: 0.2,
            },
            low: -4.0,
        };

        // 1536 × 1088 holds the area exactly; a square is held to 1280.
        assert_eq!(size_for(&config, 1088, 1536), (1088, 1536));
        assert_eq!(size_for(&config, 2000, 2000), (1280, 1280));
        assert_eq!(size_for(&config, 4000, 1000), (1536, 384));
    }

    #[test]
    fn coverage_counts_points_inside_the_other_boxes() {
        let bbox = [0.0, 0.0, 25.0, 25.0];
        assert_eq!(covered(bbox, &[]), 0.0);
        assert_eq!(covered(bbox, &[[0.0, 0.0, 12.0, 30.0]]), 0.5);
        assert_eq!(covered(bbox, &[[-1.0, -1.0, 30.0, 30.0]]), 1.0);
    }
}
