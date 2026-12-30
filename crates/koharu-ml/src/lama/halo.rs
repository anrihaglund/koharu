//! LaMa-Halo's `HaloDetectorUNet`, which finds lettering that leaks out of the
//! mask, within [`HALO_RADIUS`](super::HALO_RADIUS) pixels of it, and the
//! monochrome lock that runs with it.
//!
//! Original implementation: the ONNX graph published with the checkpoint,
//! https://huggingface.co/anrihaglund/lama-halo/blob/ef4ff7cc85b2f43804e56483a07bf491da3f6a1d/onnx/lama-halo-dynamic.onnx

use crate::nn::{self, Module};
use anyhow::Result;
use koharu_torch::{Kind, Tensor};

const GROUPS: i64 = 8;
const EPSILON: f64 = 1e-5;
/// A halo pixel's probability, for both the generator's mask and the composite.
const THRESHOLD: f64 = 0.5;
/// Above this spread between a pixel's channels, out of 255, it has colour.
const COLOR_SPREAD: f64 = 14.0;
/// At or below this share of coloured pixels outside the mask, the page is
/// monochrome and so is what gets generated.
const COLOR_SHARE: f64 = 0.01;

#[derive(Debug)]
pub(super) struct HaloDetector {
    encoder: [[Block; 2]; 3],
    bottleneck: [Block; 2],
    decoder: [Block; 3],
    out: nn::Conv2D,
}

impl HaloDetector {
    pub(super) fn new(path: &nn::Path<'_>) -> Result<Self> {
        let pair = |name: &str, input: i64, output: i64, stride: i64| -> Result<[Block; 2]> {
            Ok([
                Block::new(&(path / name / 0), input, output, stride)?,
                Block::new(&(path / name / 1), output, output, 1)?,
            ])
        };
        Ok(Self {
            encoder: [
                pair("e0", 5, 24, 1)?,
                pair("e1", 24, 48, 2)?,
                pair("e2", 48, 64, 2)?,
            ],
            bottleneck: pair("bot", 64, 96, 2)?,
            decoder: [
                Block::new(&(path / "d2"), 160, 64, 1)?,
                Block::new(&(path / "d1"), 112, 48, 1)?,
                Block::new(&(path / "d0"), 72, 24, 1)?,
            ],
            out: nn::conv2d(
                path / "out",
                24,
                1,
                3,
                nn::ConvConfig {
                    padding: 1,
                    ..Default::default()
                },
            )?,
        })
    }

    /// Returns the halo probability of every pixel of an FP32 image in `0..=1`
    /// whose sides are multiples of 8. `mask` is binary, `distance` its signed
    /// Euclidean distance over 64, clipped, and `ring` the pixels outside the
    /// mask that may be a halo.
    pub(super) fn forward(
        &self,
        image: &Tensor,
        mask: &Tensor,
        distance: &Tensor,
        ring: &Tensor,
    ) -> koharu_torch::Result<Tensor> {
        let visible = image
            .mul_scalar(2.0)?
            .sub_scalar(1.0, 1)?
            .mul_tensor(&mask.neg()?.add_scalar(1.0, 1)?)?;
        let mut x = Tensor::cat(&[&visible, mask, distance], 1)?;
        let mut skips = Vec::with_capacity(3);
        for [first, second] in &self.encoder {
            x = second.forward(&first.forward(&x)?)?;
            skips.push(x.alias()?);
        }
        for block in &self.bottleneck {
            x = block.forward(&x)?;
        }
        for (block, skip) in self.decoder.iter().zip(skips.iter().rev()) {
            let size = skip.size();
            let up = x.upsample_nearest2d(&size[2..], None::<f64>, None::<f64>)?;
            x = block.forward(&Tensor::cat(&[&up, skip], 1)?)?;
        }
        self.out.forward(&x)?.sigmoid()?.mul_tensor(ring)
    }

    /// The mask the generator sees: the painted one and the halo, grown by one
    /// pixel within the ring.
    pub(super) fn generator_mask(
        probability: &Tensor,
        mask: &Tensor,
        ring: &Tensor,
    ) -> koharu_torch::Result<Tensor> {
        let grown = probability
            .max_pool2d([3, 3], [1, 1], [1, 1], [1, 1], false)?
            .mul_tensor(ring)?;
        Self::composite_mask(&grown, mask)
    }

    /// The mask of the pixels that take the generator's output. `probability` is
    /// zero inside the painted mask, so the sum stays binary.
    pub(super) fn composite_mask(
        probability: &Tensor,
        mask: &Tensor,
    ) -> koharu_torch::Result<Tensor> {
        probability
            .ge_scalar(THRESHOLD)?
            .to_kind(Kind::Float)?
            .add_tensor(mask, 1)
    }
}

/// Removes the colour the generator may tint a monochrome page with.
pub(super) fn lock_monochrome(
    generated: Tensor,
    image: &Tensor,
    mask: &Tensor,
) -> koharu_torch::Result<Tensor> {
    let levels = image.mul_scalar(255.0)?;
    let spread = levels
        .amax(&[1i64][..], true)?
        .sub_tensor(&levels.amin(&[1i64][..], true)?, 1)?;
    let exterior = mask.neg()?.add_scalar(1.0, 1)?;
    let colored = spread
        .gt_scalar(COLOR_SPREAD)?
        .to_kind(Kind::Float)?
        .mul_tensor(&exterior)?
        .sum(Kind::Float)?;
    let share = f64::try_from(colored)? / f64::try_from(exterior.sum(Kind::Float)?)?.max(1.0);
    if share > COLOR_SHARE {
        return Ok(generated);
    }
    let luma = generated
        .narrow(1, 0, 1)?
        .mul_scalar(0.299)?
        .add_tensor(&generated.narrow(1, 1, 1)?.mul_scalar(0.587)?, 1)?
        .add_tensor(&generated.narrow(1, 2, 1)?.mul_scalar(0.114)?, 1)?;
    Tensor::cat(&[&luma, &luma, &luma], 1)
}

/// A 3×3 convolution, group normalization and SiLU.
#[derive(Debug)]
struct Block {
    convolution: nn::Conv2D,
    weight: Tensor,
    bias: Tensor,
}

impl Block {
    fn new(path: &nn::Path<'_>, input: i64, output: i64, stride: i64) -> Result<Self> {
        Ok(Self {
            convolution: nn::conv2d(
                path / 0,
                input,
                output,
                3,
                nn::ConvConfig {
                    stride,
                    padding: 1,
                    bias: false,
                    ..Default::default()
                },
            )?,
            weight: (path / 1).var("weight", &[output])?,
            bias: (path / 1).var("bias", &[output])?,
        })
    }

    fn forward(&self, input: &Tensor) -> koharu_torch::Result<Tensor> {
        Tensor::group_norm(
            &self.convolution.forward(input)?,
            GROUPS,
            Some(&self.weight),
            Some(&self.bias),
            EPSILON,
            true,
        )?
        .silu()
    }
}
