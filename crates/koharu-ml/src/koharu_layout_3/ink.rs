//! Where on the page there is ink: BiRefNet-V2's decoder on the ConvNeXt's
//! maps, and [`Detail`], ViTMatte's detail module, which adds to the logits of
//! the text and of the sound effects at the page's full size.
//!
//! BiRefNet-V2: https://github.com/ZhengPeng7/BiRefNet-V2/tree/48156c6

use crate::nn::{self, Module, ModuleT};
use anyhow::Result;
use koharu_torch::{IndexOp, Tensor};

use super::{
    convnext::WIDTHS,
    layers::{ChannelNorm, attend, bilinear, conv, layer_norm, linear, same, unbiased},
};

/// Channels of the decoder's blocks, inputs and outputs.
const INPUTS: [i64; 4] = [1536, 768, 384, 192];
const OUTPUTS: [i64; 4] = [768, 384, 192, 96];
/// Channels of each reference to the page's pixels.
const PIXELS: i64 = 96;
const INNER: i64 = 64;
const WINDOW: i64 = 16;
const HEAD: i64 = 16;

#[derive(Debug)]
pub(super) struct Ink {
    necks: Vec<nn::Conv2D>,
    feeds: Vec<nn::Conv2D>,
    references: Vec<PixelReference>,
    blocks: Vec<Block>,
    outward: Vec<OutwardReference>,
    out: nn::Conv2D,
}

/// What [`Ink::forward`] finds, in the store's precision.
pub(super) struct Found {
    /// Logits of strokes and outline, `[1, 2, H, W]`.
    pub(super) logits: Tensor,
    /// The decoder's last map, `[1, 192, H, W]`, which the logits read.
    pub(super) last: Tensor,
    /// Its map at stride 16, `[1, 384, H/16, W/16]`.
    pub(super) middle: Tensor,
}

impl Ink {
    pub(super) fn new(path: nn::Path<'_>) -> Result<Self> {
        let necks = WIDTHS
            .iter()
            .rev()
            .zip(INPUTS)
            .enumerate()
            .map(|(index, (&width, input))| {
                conv(&path / "pyramid_necks" / index, width, input, 1, same(1))
            })
            .collect::<Result<_>>()?;
        let feeds = INPUTS[..3]
            .iter()
            .enumerate()
            .map(|(index, &width)| conv(&path / "feed" / index, 1024, width, 1, unbiased(same(1))))
            .collect::<Result<_>>()?;
        let references = [32, 16, 8, 4, 1]
            .into_iter()
            .zip(INPUTS.into_iter().chain([PIXELS]))
            .enumerate()
            .map(|(index, (stride, width))| {
                PixelReference::new(&path / "inward_refs" / index, stride, width)
            })
            .collect::<Result<_>>()?;
        let blocks = INPUTS
            .into_iter()
            .zip(OUTPUTS)
            .enumerate()
            .map(|(index, (input, output))| {
                Block::new(&path / "decoder_blocks" / index, input + PIXELS, output)
            })
            .collect::<Result<_>>()?;
        let outward = OUTPUTS[..3]
            .iter()
            .enumerate()
            .map(|(index, &width)| OutwardReference::new(&path / "or_module" / index, width))
            .collect::<Result<_>>()?;
        Ok(Self {
            necks,
            feeds,
            references,
            blocks,
            outward,
            out: conv(&path / "conv_out1", 2 * PIXELS, 2, 1, same(1))?,
        })
    }

    pub(super) fn bias(&self) -> &Tensor {
        self.out
            .bs
            .as_ref()
            .expect("the last convolution has a bias")
    }

    /// `page` is the normalized padded page, `maps` the ConvNeXt's four and
    /// `vit` the ViT's three.
    pub(super) fn forward(
        &self,
        page: &Tensor,
        maps: &[Tensor],
        vit: &[Tensor],
    ) -> koharu_torch::Result<Found> {
        let size = page.size();
        let mut x = None::<Tensor>;
        let mut middle = None;
        for (index, map) in maps.iter().rev().enumerate() {
            let mut y = self.necks[index].forward(map)?;
            // The ViT's last block for the coarsest.
            if let Some(feed) = self.feeds.get(index) {
                let more = feed.forward(&vit[2 - index].to_kind(y.kind())?)?;
                y = y.add_tensor(&bilinear(&more, &y.size()[2..], false)?, 1)?;
            }
            if let Some(x) = &x {
                y = y.add_tensor(&bilinear(x, &y.size()[2..], true)?, 1)?;
            }
            let pixels = self.references[index].forward(page, &y)?;
            let mut next = self.blocks[index].forward(&Tensor::cat(&[&y, &pixels], 1)?)?;
            if index == 1 {
                middle = Some(next.alias()?);
            }
            if let Some(outward) = self.outward.get(index) {
                next = outward.forward(&next)?;
            }
            x = Some(next);
        }
        let x = bilinear(&x.expect("four stages"), &size[2..], true)?;
        let pixels = self.references[4].forward(page, &x)?;
        let last = Tensor::cat(&[&x, &pixels], 1)?;
        Ok(Found {
            logits: self.out.forward(&last)?,
            last,
            middle: middle.expect("four stages"),
        })
    }
}

/// The page's pixels folded to a stage's size, gated by its map.
#[derive(Debug)]
struct PixelReference {
    stride: i64,
    overlap: i64,
    compress: Option<(nn::Conv2D, ChannelNorm)>,
    conv1: nn::Conv2D,
    norm1: ChannelNorm,
    conv2: nn::Conv2D,
    norm2: ChannelNorm,
    gate: Gate,
}

impl PixelReference {
    fn new(path: nn::Path<'_>, stride: i64, width: i64) -> Result<Self> {
        let overlap = (0.2 * stride as f64) as i64;
        let channels = 3 * (stride + 2 * overlap).pow(2);
        let convs = &path / "ipt_blk";
        let compress = if channels > INNER {
            let path = &convs / "compress";
            Some((
                conv(&path / "proj", channels, INNER, 1, unbiased(same(1)))?,
                ChannelNorm::new(&path / "norm" / 1, INNER)?,
            ))
        } else {
            None
        };
        let blocks = &convs / "blocks";
        let gate = &path / "gate";
        Ok(Self {
            stride,
            overlap,
            compress,
            conv1: conv(
                &blocks / 0,
                channels.min(INNER),
                INNER,
                3,
                unbiased(same(3)),
            )?,
            norm1: ChannelNorm::new(&blocks / 1 / 1, INNER)?,
            conv2: conv(&blocks / 3, INNER, PIXELS, 3, unbiased(same(3)))?,
            norm2: ChannelNorm::new(&blocks / 4 / 1, PIXELS)?,
            gate: if stride > 1 {
                Gate::window(gate, width)?
            } else {
                Gate::convolution(gate, width)?
            },
        })
    }

    fn forward(&self, page: &Tensor, map: &Tensor) -> koharu_torch::Result<Tensor> {
        let (stride, overlap) = (self.stride, self.overlap);
        let folded = if overlap > 0 {
            let side = stride + 2 * overlap;
            // [n, c, rows, columns, side, side]
            let patches = page
                .reflection_pad2d([overlap; 4])?
                .unfold(2, side, stride)?
                .unfold(3, side, stride)?;
            patches
                .permute([0, 1, 4, 5, 2, 3])?
                .contiguous(koharu_torch::MemoryFormat::Contiguous)?
                .flatten_using_ints(1, 3)?
        } else if stride > 1 {
            page.pixel_unshuffle(stride)?
        } else {
            page.alias()?
        };
        let folded = match &self.compress {
            Some((projection, norm)) => {
                norm.forward(&projection.forward(&folded)?)?.gelu("none")?
            }
            None => folded,
        };
        let pixels = self
            .norm1
            .forward(&self.conv1.forward(&folded)?)?
            .gelu("none")?;
        let pixels = self
            .norm2
            .forward(&self.conv2.forward(&pixels)?)?
            .gelu("none")?;
        self.gate.forward(map, &pixels)
    }
}

/// What the pixels say, let through where the decoder's own map asks for it.
#[derive(Debug)]
enum Gate {
    /// Attention in windows of 16 × 16.
    Window {
        query: (nn::Conv2D, ChannelNorm),
        key_value: (nn::Conv2D, ChannelNorm),
        out: nn::Conv2D,
        gate: nn::Conv2D,
    },
    Convolution {
        semantic: nn::Conv2D,
        detail: nn::Conv2D,
        branch1: nn::Conv2D,
        branch3: (nn::Conv2D, nn::Conv2D),
        norm: ChannelNorm,
        out: nn::Conv2D,
    },
}

impl Gate {
    fn window(path: nn::Path<'_>, width: i64) -> Result<Self> {
        let projection =
            |name: &str, input: i64, output: i64| -> Result<(nn::Conv2D, ChannelNorm)> {
                Ok((
                    conv(&path / name / 0, input, output, 1, unbiased(same(1)))?,
                    ChannelNorm::new(&path / name / 1 / 1, output)?,
                ))
            };
        Ok(Self::Window {
            query: projection("q_proj", PIXELS, PIXELS)?,
            key_value: projection("kv_proj", width, 2 * PIXELS)?,
            out: conv(&path / "out_proj", PIXELS, PIXELS, 1, unbiased(same(1)))?,
            gate: conv(&path / "gate_proj", PIXELS, PIXELS, 1, same(1))?,
        })
    }

    fn convolution(path: nn::Path<'_>, width: i64) -> Result<Self> {
        let inner = (PIXELS / 4).max(16);
        let depthwise = nn::ConvConfig {
            groups: 2 * inner,
            ..unbiased(same(3))
        };
        Ok(Self::Convolution {
            semantic: conv(&path / "conv_sem_align", width, inner, 1, unbiased(same(1)))?,
            detail: conv(
                &path / "conv_det_align",
                PIXELS,
                inner,
                1,
                unbiased(same(1)),
            )?,
            branch1: conv(&path / "branch_1x1", 2 * inner, inner, 1, unbiased(same(1)))?,
            branch3: (
                conv(&path / "branch_3x3" / 0, 2 * inner, 2 * inner, 3, depthwise)?,
                conv(
                    &path / "branch_3x3" / 1,
                    2 * inner,
                    inner,
                    1,
                    unbiased(same(1)),
                )?,
            ),
            norm: ChannelNorm::new(&path / "norm" / 1, inner)?,
            out: conv(&path / "conv_out", inner, PIXELS, 1, same(1))?,
        })
    }

    fn forward(&self, map: &Tensor, pixels: &Tensor) -> koharu_torch::Result<Tensor> {
        let gate = match self {
            Self::Window {
                query,
                key_value,
                out,
                gate,
            } => {
                let query = query.1.forward(&query.0.forward(pixels)?)?;
                let key_value = key_value.1.forward(&key_value.0.forward(map)?)?;
                gate.forward(&out.forward(&windowed(&query, &key_value)?)?)?
            }
            Self::Convolution {
                semantic,
                detail,
                branch1,
                branch3,
                norm,
                out,
            } => {
                let joined = Tensor::cat(&[&semantic.forward(map)?, &detail.forward(pixels)?], 1)?;
                let branches = branch1
                    .forward(&joined)?
                    .add_tensor(&branch3.1.forward(&branch3.0.forward(&joined)?)?, 1)?;
                out.forward(&norm.forward(&branches)?.gelu("none")?)?
            }
        };
        pixels.mul_tensor(&gate.sigmoid()?)
    }
}

/// Attention of `query`, `[n, c, h, w]`, on `key_value`, `[n, 2c, h, w]`, within
/// each window.
fn windowed(query: &Tensor, key_value: &Tensor) -> koharu_torch::Result<Tensor> {
    let size = query.size();
    let (batch, channels, height, width) = (size[0], size[1], size[2], size[3]);
    let (rows, columns, window_height, window_width) = if height <= WINDOW && width <= WINDOW {
        (1, 1, height, width)
    } else {
        let count = |length: i64| (length + WINDOW - 1) / WINDOW;
        (count(height), count(width), WINDOW, WINDOW)
    };
    let pad = [
        0,
        columns * window_width - width,
        0,
        rows * window_height - height,
    ];
    // [parts, windows, heads, cells, head]
    let windows = |input: &Tensor, parts: i64| -> koharu_torch::Result<Tensor> {
        input
            .pad(&pad[..], "constant", None)?
            .reshape([
                batch,
                parts * channels,
                rows,
                window_height,
                columns,
                window_width,
            ])?
            .permute([0, 2, 4, 1, 3, 5])?
            .reshape([
                batch * rows * columns,
                parts,
                channels / HEAD,
                HEAD,
                window_height * window_width,
            ])?
            .permute([1, 0, 2, 4, 3])?
            .contiguous(koharu_torch::MemoryFormat::Contiguous)
    };
    let key_value = windows(key_value, 2)?;
    let attended = attend(
        &windows(query, 1)?.i(0)?,
        &key_value.i(0)?,
        &key_value.i(1)?,
    )?;
    attended
        .swapaxes(2, 3)?
        .reshape([batch, rows, columns, channels, window_height, window_width])?
        .permute([0, 3, 1, 4, 2, 5])?
        .reshape([
            batch,
            channels,
            rows * window_height,
            columns * window_width,
        ])?
        .narrow(2, 0, height)?
        .narrow(3, 0, width)
}

#[derive(Debug)]
struct Block {
    conv_in: nn::Conv2D,
    norm_in: ChannelNorm,
    dual: DualBranch,
    conv_out: nn::Conv2D,
    norm_out: ChannelNorm,
    shortcut: nn::Conv2D,
    shortcut_norm: ChannelNorm,
}

impl Block {
    fn new(path: nn::Path<'_>, input: i64, output: i64) -> Result<Self> {
        let shortcut = &path / "shortcut";
        Ok(Self {
            conv_in: conv(&path / "conv_in", input, INNER, 1, same(1))?,
            norm_in: ChannelNorm::new(&path / "norm_in" / 1, INNER)?,
            dual: DualBranch::new(&path / "dual_branch")?,
            conv_out: conv(&path / "conv_out", INNER, output, 3, same(3))?,
            norm_out: ChannelNorm::new(&path / "norm_out" / 1, output)?,
            shortcut: conv(&shortcut / 0, input, output, 1, unbiased(same(1)))?,
            shortcut_norm: ChannelNorm::new(&shortcut / 1 / 1, output)?,
        })
    }

    fn forward(&self, input: &Tensor) -> koharu_torch::Result<Tensor> {
        let x = self
            .norm_in
            .forward(&self.conv_in.forward(input)?)?
            .gelu("none")?;
        let x = self
            .norm_out
            .forward(&self.conv_out.forward(&self.dual.forward(&x)?)?)?;
        x.add_tensor(
            &self.shortcut_norm.forward(&self.shortcut.forward(input)?)?,
            1,
        )
    }
}

/// A boundary branch and a large-kernel attention block, fused by a gate.
#[derive(Debug)]
struct DualBranch {
    boundary1: nn::Conv2D,
    boundary_norm1: ChannelNorm,
    boundary2: nn::Conv2D,
    boundary_norm2: ChannelNorm,
    norm1: ChannelNorm,
    proj_in: nn::Conv2D,
    depthwise: nn::Conv2D,
    dilated: nn::Conv2D,
    pointwise: nn::Conv2D,
    proj_out: nn::Conv2D,
    norm2: nn::LayerNorm,
    fc1: nn::Linear,
    fc2: nn::Linear,
    gate: nn::Conv2D,
    projection: nn::Conv2D,
}

impl DualBranch {
    fn new(path: nn::Path<'_>) -> Result<Self> {
        let boundary = &path / "boundary_branch";
        let context = &path / "context_branch";
        let lka = &context / "lka";
        let ffn = &context / "ffn";
        let groups = |config: nn::ConvConfig| nn::ConvConfig {
            groups: INNER,
            ..config
        };
        let dilated = nn::ConvConfig {
            padding: 9,
            dilation: 3,
            groups: INNER,
            ..Default::default()
        };
        let thin = groups(unbiased(same(3)));
        Ok(Self {
            boundary1: conv(&boundary / 0, INNER, INNER, 3, thin)?,
            boundary_norm1: ChannelNorm::new(&boundary / 1 / 1, INNER)?,
            boundary2: conv(&boundary / 3, INNER, INNER, 3, thin)?,
            boundary_norm2: ChannelNorm::new(&boundary / 4 / 1, INNER)?,
            norm1: ChannelNorm::new(&context / "norm1" / 1, INNER)?,
            proj_in: conv(&context / "proj_in", INNER, INNER, 1, same(1))?,
            depthwise: conv(&lka / "dw", INNER, INNER, 5, groups(same(5)))?,
            dilated: conv(&lka / "dw_dilated", INNER, INNER, 7, dilated)?,
            pointwise: conv(&lka / "pw", INNER, INNER, 1, same(1))?,
            proj_out: conv(&context / "proj_out", INNER, INNER, 1, same(1))?,
            norm2: layer_norm(&context / "norm2", INNER, 1e-5)?,
            fc1: linear(&ffn / "fc1", INNER, 2 * INNER)?,
            fc2: linear(&ffn / "fc2", 2 * INNER, INNER)?,
            gate: conv(&path / "fusion_gate" / 0, 2 * INNER, INNER, 1, same(1))?,
            projection: conv(&path / "fusion_proj", 2 * INNER, INNER, 1, same(1))?,
        })
    }

    fn forward(&self, input: &Tensor) -> koharu_torch::Result<Tensor> {
        let boundary = self
            .boundary_norm1
            .forward(&self.boundary1.forward(input)?)?
            .gelu("none")?;
        let boundary = self
            .boundary_norm2
            .forward(&self.boundary2.forward(&boundary)?)?;

        let x = self
            .proj_in
            .forward(&self.norm1.forward(input)?)?
            .gelu("none")?;
        let attention = self
            .pointwise
            .forward(&self.dilated.forward(&self.depthwise.forward(&x)?)?)?;
        let x = input.add_tensor(&self.proj_out.forward(&x.mul_tensor(&attention)?)?, 1)?;
        let size = x.size();
        let tokens = self
            .norm2
            .forward(&x.flatten_using_ints(2, -1)?.swapaxes(1, 2)?)?;
        let fed = self
            .fc2
            .forward(&self.fc1.forward(&tokens)?.gelu("none")?)?;
        let context = x.add_tensor(&fed.swapaxes(1, 2)?.reshape(&size[..])?, 1)?;

        let both = Tensor::cat(&[&boundary, &context], 1)?;
        let gate = self.gate.forward(&both)?.sigmoid()?;
        let inverse = gate.neg()?.add_scalar(1.0, 1)?;
        gate.mul_tensor(&boundary)?
            .add_tensor(&inverse.mul_tensor(&context)?, 1)?
            .add_tensor(&self.projection.forward(&both)?.mul_scalar(0.1)?, 1)
    }
}

#[derive(Debug)]
struct OutwardReference {
    conv1: nn::Conv2D,
    norm1: ChannelNorm,
    conv2: nn::Conv2D,
    norm2: ChannelNorm,
    attention: nn::Conv2D,
}

impl OutwardReference {
    fn new(path: nn::Path<'_>, width: i64) -> Result<Self> {
        const HIDDEN: i64 = 16;
        let features = &path / "feat";
        let depthwise = nn::ConvConfig {
            groups: width,
            ..unbiased(same(3))
        };
        Ok(Self {
            conv1: conv(&features / 0, width, width, 3, depthwise)?,
            norm1: ChannelNorm::new(&features / 1 / 1, width)?,
            conv2: conv(&features / 3, width, HIDDEN, 1, unbiased(same(1)))?,
            norm2: ChannelNorm::new(&features / 4 / 1, HIDDEN)?,
            attention: conv(&path / "gdt_convs_attn", HIDDEN, width, 1, same(1))?,
        })
    }

    fn forward(&self, input: &Tensor) -> koharu_torch::Result<Tensor> {
        let x = self
            .norm1
            .forward(&self.conv1.forward(input)?)?
            .gelu("none")?;
        let x = self.norm2.forward(&self.conv2.forward(&x)?)?.gelu("none")?;
        let attention = self.attention.forward(&x)?.sigmoid()?;
        input.mul_tensor(&attention.add_scalar(1.0, 1)?)
    }
}

/// Channels of the coarse context [`Detail`] reads: the ConvNeXt's stride-16
/// map, the ink decoder's and the ViT's.
const CONTEXT: i64 = 384 + 384 + 1024;

#[derive(Debug)]
pub(super) struct Detail {
    stream: Vec<ConvNormRelu>,
    fusion: Vec<ConvNormRelu>,
    matting: nn::Conv2D,
    matting_norm: nn::BatchNorm,
    matting_out: nn::Conv2D,
}

#[derive(Debug)]
struct ConvNormRelu {
    conv: nn::Conv2D,
    norm: nn::BatchNorm,
}

impl ConvNormRelu {
    fn new(path: nn::Path<'_>, input: i64, output: i64, stride: i64) -> Result<Self> {
        let config = nn::ConvConfig {
            stride,
            ..unbiased(same(3))
        };
        Ok(Self {
            conv: conv(&path / "conv", input, output, 3, config)?,
            norm: nn::batch_norm2d(&path / "batch_norm", output, Default::default())?,
        })
    }

    fn forward(&self, input: &Tensor) -> koharu_torch::Result<Tensor> {
        self.norm
            .forward_t(&self.conv.forward(input)?, false)?
            .relu()
    }
}

impl Detail {
    pub(super) fn new(path: nn::Path<'_>) -> Result<Self> {
        // The page's three channels and the logits' three.
        const PAGE: i64 = 6;
        let stream = [(PAGE, 16), (16, 32), (32, 64)]
            .into_iter()
            .enumerate()
            .map(|(index, (input, output))| {
                ConvNormRelu::new(&path / "convstream" / index, input, output, 2)
            })
            .collect::<Result<_>>()?;
        let fusion = [
            (CONTEXT + 64, 96),
            (96 + 32, 48),
            (48 + 16, 24),
            (24 + PAGE, 16),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (input, output))| {
            ConvNormRelu::new(&path / "fusion_blocks" / index, input, output, 1)
        })
        .collect::<Result<_>>()?;
        let matting = &path / "matting_convs";
        Ok(Self {
            stream,
            fusion,
            matting: conv(&matting / 0, 16, 16, 3, same(3))?,
            matting_norm: nn::batch_norm2d(&matting / 1, 16, Default::default())?,
            matting_out: conv(&matting / 3, 16, 2, 1, same(1))?,
        })
    }

    /// `context` is at stride 16, `page` the normalized padded page and
    /// `logits` the ink's two channels and the letters' prior. Returns
    /// `[1, 2, H, W]`.
    pub(super) fn forward(
        &self,
        context: &Tensor,
        page: &Tensor,
        logits: &Tensor,
    ) -> koharu_torch::Result<Tensor> {
        let squashed = logits.sigmoid()?.mul_scalar(2.0)?.sub_scalar(1.0, 1)?;
        let mut maps = vec![Tensor::cat(&[page, &squashed], 1)?];
        for block in &self.stream {
            let next = block.forward(maps.last().expect("never empty"))?;
            maps.push(next);
        }
        let mut context = context.alias()?;
        for (block, map) in self.fusion.iter().zip(maps.iter().rev()) {
            let up = bilinear(&context, &map.size()[2..], false)?;
            context = block.forward(&Tensor::cat(&[map, &up], 1)?)?;
        }
        let x = self
            .matting_norm
            .forward_t(&self.matting.forward(&context)?, false)?
            .relu()?;
        self.matting_out.forward(&x)
    }
}
