//! DINOv3 ConvNeXt-Tiny, giving its four stages' maps at strides 4 to 32.

use crate::nn::{self, Module};
use anyhow::Result;
use koharu_torch::Tensor;

use super::layers::{ChannelNorm, conv, layer_norm, linear, same};

pub(super) const WIDTHS: [i64; 4] = [96, 192, 384, 768];
const DEPTHS: [usize; 4] = [3, 3, 9, 3];

#[derive(Debug)]
pub(super) struct ConvNext {
    stages: Vec<Stage>,
}

#[derive(Debug)]
struct Stage {
    convolution: nn::Conv2D,
    norm: ChannelNorm,
    /// The first stage normalizes after its stem, the others before they shrink.
    stem: bool,
    layers: Vec<Layer>,
}

#[derive(Debug)]
struct Layer {
    depthwise: nn::Conv2D,
    norm: nn::LayerNorm,
    expand: nn::Linear,
    reduce: nn::Linear,
    gamma: Tensor,
}

impl ConvNext {
    pub(super) fn new(path: nn::Path<'_>) -> Result<Self> {
        let stages = (0..WIDTHS.len())
            .map(|index| {
                let path = &path / "stages" / index;
                let width = WIDTHS[index];
                let down = &path / "downsample_layers";
                let stem = index == 0;
                let shrink = |stride| nn::ConvConfig {
                    stride,
                    ..Default::default()
                };
                let (convolution, norm) = if stem {
                    (
                        conv(&down / 0, 3, width, 4, shrink(4))?,
                        ChannelNorm::new(&down / 1, width)?,
                    )
                } else {
                    let before = WIDTHS[index - 1];
                    (
                        conv(&down / 1, before, width, 2, shrink(2))?,
                        ChannelNorm::new(&down / 0, before)?,
                    )
                };
                let layers = (0..DEPTHS[index])
                    .map(|layer| Layer::new(&path / "layers" / layer, width))
                    .collect::<Result<_>>()?;
                Ok(Stage {
                    convolution,
                    norm,
                    stem,
                    layers,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self { stages })
    }

    pub(super) fn forward(&self, input: &Tensor) -> koharu_torch::Result<Vec<Tensor>> {
        let mut maps = Vec::with_capacity(self.stages.len());
        let mut x = input.alias()?;
        for stage in &self.stages {
            x = if stage.stem {
                stage.norm.forward(&stage.convolution.forward(&x)?)?
            } else {
                stage.convolution.forward(&stage.norm.forward(&x)?)?
            };
            for layer in &stage.layers {
                x = layer.forward(&x)?;
            }
            maps.push(x.alias()?);
        }
        Ok(maps)
    }
}

impl Layer {
    fn new(path: nn::Path<'_>, width: i64) -> Result<Self> {
        let config = nn::ConvConfig {
            groups: width,
            ..same(7)
        };
        Ok(Self {
            depthwise: conv(&path / "depthwise_conv", width, width, 7, config)?,
            norm: layer_norm(&path / "layer_norm", width, 1e-6)?,
            expand: linear(&path / "pointwise_conv1", width, 4 * width)?,
            reduce: linear(&path / "pointwise_conv2", 4 * width, width)?,
            gamma: path.var("gamma", &[width])?,
        })
    }

    fn forward(&self, input: &Tensor) -> koharu_torch::Result<Tensor> {
        let y = self
            .norm
            .forward(&self.depthwise.forward(input)?.permute([0, 2, 3, 1])?)?;
        let y = self
            .reduce
            .forward(&self.expand.forward(&y)?.gelu("none")?)?
            .mul_tensor(&self.gamma)?;
        input.add_tensor(&y.permute([0, 3, 1, 2])?, 1)
    }
}
