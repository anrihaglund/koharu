//! Layers the parts of the network share.

use crate::nn::{self, Module};
use anyhow::Result;
use koharu_torch::Tensor;

pub(super) fn linear(path: nn::Path<'_>, input: i64, output: i64) -> Result<nn::Linear> {
    Ok(nn::linear(path, input, output, Default::default())?)
}

pub(super) fn linear_without_bias(
    path: nn::Path<'_>,
    input: i64,
    output: i64,
) -> Result<nn::Linear> {
    let config = nn::LinearConfig { bias: false };
    Ok(nn::linear(path, input, output, config)?)
}

pub(super) fn conv(
    path: nn::Path<'_>,
    input: i64,
    output: i64,
    kernel: i64,
    config: nn::ConvConfig,
) -> Result<nn::Conv2D> {
    Ok(nn::conv2d(path, input, output, kernel, config)?)
}

/// A convolution that keeps the size of its input at stride 1.
pub(super) fn same(kernel: i64) -> nn::ConvConfig {
    nn::ConvConfig {
        padding: (kernel - 1) / 2,
        ..Default::default()
    }
}

pub(super) fn unbiased(config: nn::ConvConfig) -> nn::ConvConfig {
    nn::ConvConfig {
        bias: false,
        ..config
    }
}

pub(super) fn layer_norm(path: nn::Path<'_>, width: i64, eps: f64) -> Result<nn::LayerNorm> {
    let config = nn::LayerNormConfig {
        eps,
        ..Default::default()
    };
    Ok(nn::layer_norm(path, vec![width], config)?)
}

/// Layer normalization over the channels of `[n, c, h, w]`.
#[derive(Debug)]
pub(super) struct ChannelNorm(nn::LayerNorm);

impl ChannelNorm {
    pub(super) fn new(path: nn::Path<'_>, channels: i64) -> Result<Self> {
        Ok(Self(layer_norm(path, channels, 1e-6)?))
    }

    pub(super) fn forward(&self, input: &Tensor) -> koharu_torch::Result<Tensor> {
        self.0
            .forward(&input.permute([0, 2, 3, 1])?)?
            .permute([0, 3, 1, 2])
    }
}

/// Linear layers with a ReLU between each.
#[derive(Debug)]
pub(super) struct Mlp(Vec<nn::Linear>);

impl Mlp {
    pub(super) fn new(path: nn::Path<'_>, widths: &[i64]) -> Result<Self> {
        widths
            .windows(2)
            .enumerate()
            .map(|(index, pair)| linear(&path / "layers" / index, pair[0], pair[1]))
            .collect::<Result<_>>()
            .map(Self)
    }

    pub(super) fn forward(&self, input: &Tensor) -> koharu_torch::Result<Tensor> {
        let mut output = input.alias()?;
        for (index, layer) in self.0.iter().enumerate() {
            if index > 0 {
                output = output.relu()?;
            }
            output = layer.forward(&output)?;
        }
        Ok(output)
    }
}

/// `torch.nn.MultiheadAttention`'s self-attention, batch first.
#[derive(Debug)]
pub(super) struct SelfAttention {
    weight: Tensor,
    bias: Tensor,
    out: nn::Linear,
    heads: i64,
}

impl SelfAttention {
    pub(super) fn new(path: nn::Path<'_>, width: i64, heads: i64) -> Result<Self> {
        Ok(Self {
            weight: path.var("in_proj_weight", &[3 * width, width])?,
            bias: path.var("in_proj_bias", &[3 * width])?,
            out: linear(&path / "out_proj", width, width)?,
            heads,
        })
    }

    /// `queries` are what query and key are made of, `values` the value.
    pub(super) fn forward(
        &self,
        queries: &Tensor,
        values: &Tensor,
    ) -> koharu_torch::Result<Tensor> {
        let size = queries.size();
        let (batch, tokens, width) = (size[0], size[1], size[2]);
        let project = |input: &Tensor, part: i64| -> koharu_torch::Result<Tensor> {
            Tensor::linear(
                input,
                &self.weight.narrow(0, part * width, width)?,
                Some(&self.bias.narrow(0, part * width, width)?),
            )?
            .view([batch, tokens, self.heads, width / self.heads])?
            .swapaxes(1, 2)
        };
        let attended = attend(
            &project(queries, 0)?,
            &project(queries, 1)?,
            &project(values, 2)?,
        )?;
        self.out
            .forward(&attended.swapaxes(1, 2)?.reshape([batch, tokens, width])?)
    }
}

/// Attention over `[n, heads, tokens, width]`, scaled by the width's root.
pub(super) fn attend(query: &Tensor, key: &Tensor, value: &Tensor) -> koharu_torch::Result<Tensor> {
    Tensor::scaled_dot_product_attention(query, key, value, None, 0.0, false, None, false)
}

pub(super) fn bilinear(
    input: &Tensor,
    size: &[i64],
    align_corners: bool,
) -> koharu_torch::Result<Tensor> {
    input.upsample_bilinear2d(size, align_corners, None::<f64>, None::<f64>)
}
