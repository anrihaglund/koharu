//! Is a proposal lettering? [`Check`] asks the ViT's maps round it, in FP32;
//! [`Close`] looks at the page's own pixels, enlarged, for the doubtful sound
//! effects, and adds its answer to the check's logits.

use crate::nn::{self, Module};
use anyhow::Result;
use koharu_torch::{IndexOp, Kind, Tensor};

use super::layers::{attend, conv, layer_norm, linear, linear_without_bias, same};

/// Channels the check looks at the ViT's maps in.
const CHECK: i64 = 192;
/// Side of the crop the close look reads, and of its patches.
const SIDE: i64 = 160;
const PATCH: i64 = 16;
const CELLS: i64 = SIDE / PATCH;
const EYES: i64 = 768;
const EYE_HEADS: i64 = 12;

#[derive(Debug)]
pub(super) struct Check {
    query_norm: nn::LayerNorm,
    query: nn::Linear,
    said: nn::Linear,
    tall: Vec<nn::Conv2D>,
    /// Convolution, its group normalization's weight and bias.
    look: Vec<(nn::Conv2D, Tensor, Tensor)>,
    out1: nn::Linear,
    out2: nn::Linear,
}

/// The proposals the check reads, `[n, …]` in FP32.
pub(super) struct Proposals<'a> {
    /// `x0, y0, x1, y1` in the pixels of the padded page.
    pub(super) boxes: &'a Tensor,
    pub(super) scores: &'a Tensor,
    /// 0 text, 1 sound effect.
    pub(super) kinds: &'a Tensor,
}

impl Check {
    pub(super) fn new(path: nn::Path<'_>) -> Result<Self> {
        let query = &path / "query";
        let look = &path / "look";
        let out = &path / "out";
        Ok(Self {
            query_norm: layer_norm(&query / 0, 256, 1e-5)?,
            query: linear(&query / 1, 256, 256)?,
            said: linear(&path / "said", 9, 64)?,
            tall: (0..3)
                .map(|index| conv(&path / "tall" / index, 1024, CHECK, 1, same(1)))
                .collect::<Result<_>>()?,
            look: [0, 3, 6]
                .into_iter()
                .map(|index| {
                    let norm = &look / (index + 1);
                    Ok((
                        conv(&look / index, CHECK, CHECK, 3, same(3))?,
                        norm.var("weight", &[CHECK])?,
                        norm.var("bias", &[CHECK])?,
                    ))
                })
                .collect::<Result<_>>()?,
            out1: linear(&out / 0, 320 + 2 * CHECK, 256)?,
            out2: linear(&out / 3, 256, 1)?,
        })
    }

    /// Returns each proposal's logit, `[n]`. `page` is the padded page's size.
    pub(super) fn forward(
        &self,
        proposals: &Proposals<'_>,
        queries: &Tensor,
        vit: &[Tensor],
        [height, width]: [i64; 2],
    ) -> koharu_torch::Result<Tensor> {
        let boxes = proposals.boxes;
        let score = logit(proposals.scores, 1e-4)?;
        let (centre, size) = centres(boxes)?;
        let page = Tensor::from_slice(&[width as f32, height as f32])?.to(boxes.device())?;
        let named = proposals.kinds.one_hot(3)?.to_kind(Kind::Float)?;
        let log_size = size.log()?;
        let relative = size.div_tensor(&page)?;
        let (longest, _) = relative.max_dim(1, true)?;
        let said = Tensor::cat(
            &[
                &score.unsqueeze(1)?,
                &named.narrow(1, 0, 2)?,
                &log_size.sub_scalar(4.0, 1)?,
                &size
                    .narrow(1, 0, 1)?
                    .div_tensor(&size.narrow(1, 1, 1)?)?
                    .log()?,
                &centre.div_tensor(&page)?,
                &longest,
            ],
            1,
        )?;
        let query = self
            .query
            .forward(&self.query_norm.forward(queries)?)?
            .gelu("none")?;
        let said = self.said.forward(&said)?;

        let margin = size.mul_scalar(0.75)?.add_scalar(4.0, 1)?;
        let wide = Tensor::cat(
            &[
                &centre.sub_tensor(&margin, 1)?,
                &centre.add_tensor(&margin, 1)?,
            ],
            1,
        )?;
        let mut seen = None::<Tensor>;
        for (conv, map) in self.tall.iter().zip(vit) {
            let size = map.size();
            let (rows, columns) = (size[2] as f64, size[3] as f64);
            let scale = [
                (columns / width as f64) as f32,
                (rows / height as f64) as f32,
            ];
            let scale =
                Tensor::from_slice(&[scale[0], scale[1], scale[0], scale[1]])?.to(boxes.device())?;
            let pooled = roi_align(&conv.forward(map)?, &wide.mul_tensor(&scale)?, 8)?;
            seen = Some(match seen {
                Some(seen) => seen.add_tensor(&pooled, 1)?,
                None => pooled,
            });
        }
        let mut seen = seen.expect("the ViT has three maps");
        for (conv, weight, bias) in &self.look {
            seen = Tensor::group_norm(
                &conv.forward(&seen)?,
                12,
                Some(weight),
                Some(bias),
                1e-5,
                true,
            )?
            .gelu("none")?;
        }
        let mean = seen.mean_dim(&[2i64, 3][..], false, Kind::Float)?;
        let most = seen.amax(&[2i64, 3][..], false)?;
        let joined = Tensor::cat(&[&query, &said, &mean, &most], 1)?;
        let hidden = self.out1.forward(&joined)?.gelu("none")?;
        score.add_tensor(&self.out2.forward(&hidden)?.squeeze_dim(1)?, 1)
    }
}

/// Hayai OCR v2.7's SigLIP2 image encoder, taught further, over the page's
/// pixels about each box. Its layers run in the store's precision, its norms
/// and the sums between them in FP32.
#[derive(Debug)]
pub(super) struct Close {
    patches: nn::Conv2D,
    place: Tensor,
    layers: Vec<EyeLayer>,
    norm: nn::LayerNorm,
    inside: nn::Linear,
    said: nn::Linear,
    out_norm: nn::LayerNorm,
    out1: nn::Linear,
    out2: nn::Linear,
}

#[derive(Debug)]
struct EyeLayer {
    norm1: nn::LayerNorm,
    norm2: nn::LayerNorm,
    qkv: nn::Linear,
    out: nn::Linear,
    fc1: nn::Linear,
    fc2: nn::Linear,
}

impl Close {
    pub(super) fn new(path: nn::Path<'_>) -> Result<Self> {
        let eyes = &path / "eyes";
        let out = &path / "out";
        let config = nn::ConvConfig {
            stride: PATCH,
            ..Default::default()
        };
        let layers = (0..12)
            .map(|index| {
                let layer = &eyes / "layers" / index;
                Ok(EyeLayer {
                    norm1: layer_norm((&layer / "layer_norm1").with_kind(Kind::Float), EYES, 1e-6)?,
                    norm2: layer_norm((&layer / "layer_norm2").with_kind(Kind::Float), EYES, 1e-6)?,
                    qkv: linear(&layer / "qkv", EYES, 3 * EYES)?,
                    out: linear(&layer / "out", EYES, EYES)?,
                    fc1: linear(&layer / "fc1", EYES, 4 * EYES)?,
                    fc2: linear(&layer / "fc2", 4 * EYES, EYES)?,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            patches: conv(&eyes / "patch", 3, EYES, PATCH, config)?,
            place: eyes
                .with_kind(Kind::Float)
                .var("place", &[1, CELLS * CELLS, EYES])?,
            layers,
            norm: layer_norm((&eyes / "norm").with_kind(Kind::Float), EYES, 1e-6)?,
            inside: linear_without_bias(&path / "inside", 1, EYES)?,
            said: linear(&path / "said" / 0, 6, 64)?,
            out_norm: layer_norm((&out / 0).with_kind(Kind::Float), 2 * EYES + 64, 1e-5)?,
            out1: linear(&out / 1, 2 * EYES + 64, 512)?,
            out2: linear(&out / 4, 512, 1)?,
        })
    }

    /// Adds its answer to `check`'s logits, `[n]`. `page` is the padded page in
    /// `0..=1`, FP32.
    pub(super) fn forward(
        &self,
        page: &Tensor,
        boxes: &Tensor,
        scores: &Tensor,
        check: &Tensor,
    ) -> koharu_torch::Result<Tensor> {
        let kind = self.said.ws.kind();
        let device = check.device();
        let (centre, size) = centres(boxes)?;
        let cut = size.mul_scalar(1.5)?.add_scalar(12.0, 1)?;
        // No crop is stretched more than twice.
        let (longest, _) = cut.max_dim(1, true)?;
        let cut = cut.maximum(&longest.div_scalar(2.0)?)?;
        let half = cut.div_scalar(2.0)?;
        let rois = Tensor::cat(
            &[&centre.sub_tensor(&half, 1)?, &centre.add_tensor(&half, 1)?],
            1,
        )?;
        let crops = roi_align(page, &rois, SIDE)?;

        // The share of each patch the box covers.
        let edge = Tensor::arange(CELLS + 1, (Kind::Float, device))?.div_scalar(CELLS as f64)?;
        let shrunk = size.div_tensor(&cut)?.div_scalar(2.0)?;
        let low = shrunk.neg()?.add_scalar(0.5, 1)?.unsqueeze(1)?;
        let high = shrunk.add_scalar(0.5, 1)?.unsqueeze(1)?;
        let part = edge
            .narrow(0, 1, CELLS)?
            .unsqueeze(1)?
            .minimum(&high)?
            .sub_tensor(&edge.narrow(0, 0, CELLS)?.unsqueeze(1)?.maximum(&low)?, 1)?
            .clamp_min(0.0)?
            .mul_scalar(CELLS as f64)?;
        let across = part.narrow(2, 0, 1)?.swapaxes(1, 2)?;
        let down = part.narrow(2, 1, 1)?;
        let inside = across
            .mul_tensor(&down)?
            .flatten_using_ints(1, 2)?
            .unsqueeze(2)?;

        let mark = self
            .inside
            .forward(&inside.to_kind(kind)?)?
            .to_kind(Kind::Float)?;
        let seen = self.see(&crops, &mark)?;
        let covered = inside
            .sum_dim_intlist(&[1i64][..], false, Kind::Float)?
            .clamp_min(1e-4)?;
        let own = seen
            .mul_tensor(&inside)?
            .sum_dim_intlist(&[1i64][..], false, Kind::Float)?
            .div_tensor(&covered)?;
        let mean = seen.mean_dim(&[1i64][..], false, Kind::Float)?;

        let (longest, _) = cut.max_dim(1, true)?;
        let said = Tensor::cat(
            &[
                &logit(scores, 1e-4)?.unsqueeze(1)?.div_scalar(3.0)?,
                &check.unsqueeze(1)?.div_scalar(3.0)?,
                &size.log()?.sub_scalar(4.0, 1)?,
                &size
                    .narrow(1, 0, 1)?
                    .div_tensor(&size.narrow(1, 1, 1)?)?
                    .log()?,
                &longest.div_scalar(SIDE as f64)?.log()?,
            ],
            1,
        )?;
        let said = self
            .said
            .forward(&said.to_kind(kind)?)?
            .gelu("none")?
            .to_kind(Kind::Float)?;
        let joined = self
            .out_norm
            .forward(&Tensor::cat(&[&own, &mean, &said], 1)?)?
            .to_kind(kind)?;
        let answer = self
            .out2
            .forward(&self.out1.forward(&joined)?.gelu("none")?)?
            .to_kind(Kind::Float)?
            .squeeze_dim(1)?;
        check.add_tensor(&answer, 1)
    }

    /// `[n, 100, 768]` in FP32.
    fn see(&self, crops: &Tensor, mark: &Tensor) -> koharu_torch::Result<Tensor> {
        let kind = self.patches.ws.kind();
        let pixels = crops.mul_scalar(2.0)?.sub_scalar(1.0, 1)?.to_kind(kind)?;
        let mut tokens = self
            .patches
            .forward(&pixels)?
            .flatten_using_ints(2, -1)?
            .swapaxes(1, 2)?
            .to_kind(Kind::Float)?
            .add_tensor(&self.place, 1)?
            .add_tensor(mark, 1)?;
        let size = tokens.size();
        let (batch, count) = (size[0], size[1]);
        for layer in &self.layers {
            let normed = layer.norm1.forward(&tokens)?.to_kind(kind)?;
            let parts = layer
                .qkv
                .forward(&normed)?
                .view([batch, count, 3, EYE_HEADS, EYES / EYE_HEADS])?
                .permute([2, 0, 3, 1, 4])?;
            let attended = attend(&parts.i(0)?, &parts.i(1)?, &parts.i(2)?)?
                .swapaxes(1, 2)?
                .reshape([batch, count, EYES])?;
            tokens = tokens.add_tensor(&layer.out.forward(&attended)?.to_kind(Kind::Float)?, 1)?;
            let normed = layer.norm2.forward(&tokens)?.to_kind(kind)?;
            let fed = layer
                .fc2
                .forward(&layer.fc1.forward(&normed)?.gelu("tanh")?)?;
            tokens = tokens.add_tensor(&fed.to_kind(Kind::Float)?, 1)?;
        }
        self.norm.forward(&tokens)
    }
}

fn logit(probability: &Tensor, epsilon: f64) -> koharu_torch::Result<Tensor> {
    probability
        .clamp(Some(epsilon.into()), Some((1.0 - epsilon).into()))?
        .logit(None)
}

/// Each box's centre and size, the size at least a pixel.
fn centres(boxes: &Tensor) -> koharu_torch::Result<(Tensor, Tensor)> {
    let low = boxes.narrow(1, 0, 2)?;
    let high = boxes.narrow(1, 2, 2)?;
    Ok((
        low.add_tensor(&high, 1)?.div_scalar(2.0)?,
        high.sub_tensor(&low, 1)?.clamp_min(1.0)?,
    ))
}

/// torchvision's `roi_align` over one image, `aligned`, two samples a cell and
/// axis: `[n, c, out, out]` for `rois` of `x0, y0, x1, y1` in the pixels of
/// `[1, c, h, w]` features.
///
/// https://github.com/pytorch/vision/blob/v0.22.0/torchvision/csrc/ops/cpu/roi_align_common.h
fn roi_align(features: &Tensor, rois: &Tensor, out: i64) -> koharu_torch::Result<Tensor> {
    let size = features.size();
    let (channels, height, width) = (size[1], size[2], size[3]);
    let count = rois.size()[0];
    let samples = 2 * out;
    // Evenly spaced over the box, half a pixel back.
    let steps = Tensor::arange(samples, (Kind::Float, rois.device()))?
        .add_scalar(0.5, 1)?
        .div_scalar(samples as f64)?;
    let along = |low: i64| -> koharu_torch::Result<Tensor> {
        let start = rois.narrow(1, low, 1)?;
        rois.narrow(1, low + 2, 1)?
            .sub_tensor(&start, 1)?
            .mul_tensor(&steps.unsqueeze(0)?)?
            .add_tensor(&start.sub_scalar(0.5, 1)?, 1)
    };
    let x = along(0)?
        .unsqueeze(1)?
        .expand([count, samples, samples], false)?;
    let y = along(1)?
        .unsqueeze(2)?
        .expand([count, samples, samples], false)?;
    // A sample more than a pixel before the features or past them reads zero.
    let within = |at: &Tensor, length: i64| {
        at.ge_scalar(-1.0)?
            .logical_and(&at.le_scalar(length as f64)?)
    };
    let valid = within(&x, width)?.logical_and(&within(&y, height)?)?;
    let normalized = |at: &Tensor, length: i64| {
        at.mul_scalar(2.0)?
            .add_scalar(1.0, 1)?
            .div_scalar(length as f64)?
            .sub_scalar(1.0, 1)
    };
    let grid = Tensor::stack(&[normalized(&x, width)?, normalized(&y, height)?], -1)?
        .reshape([1, count * samples, samples, 2])?
        .to_kind(features.kind())?;
    // The border mode clamps to the features' first and last pixels.
    let sampled = Tensor::grid_sampler(features, &grid, 0, 1, false)?;
    let sampled = sampled.mul_tensor(
        &valid
            .reshape([1, 1, count * samples, samples])?
            .to_kind(features.kind())?,
    )?;
    sampled
        .view([channels, count, samples, samples])?
        .permute([1, 0, 2, 3])?
        .avg_pool2d([2, 2], [2, 2], [0, 0], false, true, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires the LibTorch runtime"]
    async fn roi_align_averages_two_samples_a_cell() -> anyhow::Result<()> {
        crate::init().await?;
        // 1 to 16 in a 4 × 4 map, so a pixel holds 4 y + x + 1.
        let values = (1..=16).map(|value| value as f32).collect::<Vec<_>>();
        let features = Tensor::from_slice(&values)?.view([1, 1, 4, 4])?;
        // torchvision.ops.roi_align(features, [[0, 0, 0, 4, 4]], 2, 1.0, 2, True)
        let rois = Tensor::from_slice(&[0.0f32, 0.0, 4.0, 4.0])?.view([1, 4])?;
        let pooled = roi_align(&features, &rois, 2)?.view([4])?;
        assert_eq!(Vec::<f32>::try_from(&pooled)?, [3.5, 5.5, 11.5, 13.5]);

        // Past the edge by more than a pixel reads zero.
        let outside = Tensor::from_slice(&[10.0f32, 10.0, 14.0, 14.0])?.view([1, 4])?;
        let pooled = roi_align(&features, &outside, 2)?.view([4])?;
        assert_eq!(Vec::<f32>::try_from(&pooled)?, [0.0; 4]);
        Ok(())
    }
}
