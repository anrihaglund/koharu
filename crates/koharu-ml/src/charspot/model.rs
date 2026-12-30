//! Inference-only charspot v2 network: a CNN with a small attention stage that
//! finds every character of a crop, and a transformer over the found boxes that
//! classifies them and predicts their reading order.
//!
//! Upstream, with the released checkpoint's branches only:
//! https://github.com/muscgab/manga-ocr-charspot/blob/e2b0f7fa6d76e6b02e5d48156fe5992fba986410/manga_ocr_charspot/models/v2.py
//! https://github.com/muscgab/manga-ocr-charspot/blob/e2b0f7fa6d76e6b02e5d48156fe5992fba986410/manga_ocr_charspot/models/charspot_v2.py
//!
//! Upstream runs its norms, softmaxes, and box sampling in F32 whatever the
//! precision of the rest, and so does this.

use std::path::Path;

use anyhow::Result;
use koharu_torch::{Device, Kind, Scalar, Tensor};

use crate::nn::{self, Module};

use super::config::Arch;

#[derive(Debug)]
pub(super) struct Model {
    vs: nn::VarStore,
    dense: Dense,
    tail: Tail,
}

/// What the dense network says of a crop.
pub(super) struct Maps {
    /// Logits of a character's centre, `[1, 1, h, w]` at stride 4, F32.
    pub(super) heat: Tensor,
    /// Each cell's box as offsets and log sizes, `[1, 4, h, w]`, F32.
    pub(super) boxes: Tensor,
    /// Logits of a cell being ruby, `[1, 1, h, w]`, F32.
    pub(super) ruby: Tensor,
    emb4: Tensor,
    emb8: Tensor,
    context: Tensor,
}

/// What the tail says of `n` boxes.
pub(super) struct Reading {
    /// `[n, classes]`.
    pub(super) classes: Tensor,
    /// `[n, 3]`: no mark, `゛`, `゜`.
    pub(super) marks: Tensor,
    /// `[n, n]`: how likely each box is read right after each other.
    pub(super) pair: Tensor,
    /// `[n]`: how likely each box is read first.
    pub(super) start: Tensor,
    /// `[n]`: how likely each box is read last.
    pub(super) end: Tensor,
}

impl Model {
    pub(super) fn new(arch: &Arch, device: Device, kind: Kind) -> Result<Self> {
        let vs = nn::VarStore::new(device, kind);
        let dense = Dense::new(&(&vs.root() / "dense"), arch)?;
        let tail = Tail::new(&(&vs.root() / "tail"), arch)?;
        Ok(Self { vs, dense, tail })
    }

    pub(super) fn load(&mut self, path: impl AsRef<Path>) -> Result<()> {
        self.vs.load(path)?;
        Ok(())
    }

    /// `image` is `[1, 3, h, w]` of 0 to 255, its sides multiples of 16.
    pub(super) fn find(&self, image: &Tensor) -> Result<Maps> {
        self.dense.forward(image, self.vs.kind())
    }

    /// `boxes` are `[n, 4]` in the crop's pixels, `geometry` `[n, 4]` of each
    /// box's centre and size in units of the median box.
    pub(super) fn read(&self, maps: &Maps, boxes: &Tensor, geometry: &Tensor) -> Result<Reading> {
        self.tail.forward(maps, boxes, geometry)
    }
}

/// `linspace` of the centres of `count` cells of the unit interval, stretched by
/// `scale` about its middle, as `(x, y)` of a `count` by `count` grid.
fn grid(count: i64, scale: f64, device: Device) -> Result<(Tensor, Tensor)> {
    let half = 0.5 / count as f64;
    let centres = Tensor::linspace(half, 1.0 - half, count, (Kind::Float, device))?;
    let centres = centres
        .sub_scalar(0.5, 1)?
        .mul_scalar(scale)?
        .add_scalar(0.5, 1)?;
    let x = centres
        .view([1, count])?
        .repeat([count, 1])?
        .view([1, 1, count * count])?;
    let y = centres
        .view([count, 1])?
        .repeat([1, count])?
        .view([1, 1, count * count])?;
    Ok((x, y))
}

/// Bilinear samples of `features`, at `stride`, at `(fx, fy)` within each of
/// `boxes`, `[batch, boxes, 4]`; `[batch, channels, boxes, points]`, F32.
fn sample(
    features: &Tensor,
    boxes: &Tensor,
    fx: &Tensor,
    fy: &Tensor,
    stride: i64,
) -> Result<Tensor> {
    let size = features.size();
    let (height, width) = (size[2], size[3]);
    let boxes = boxes.to_kind(Kind::Float)?;
    let (x0, y0) = (boxes.narrow(-1, 0, 1)?, boxes.narrow(-1, 1, 1)?);
    let (x1, y1) = (boxes.narrow(-1, 2, 1)?, boxes.narrow(-1, 3, 1)?);
    let px = x0.add_tensor(&fx.mul_tensor(&x1.sub_tensor(&x0, 1)?)?, 1)?;
    let py = y0.add_tensor(&fy.mul_tensor(&y1.sub_tensor(&y0, 1)?)?, 1)?;
    let to_unit = |v: Tensor, extent: i64| -> koharu_torch::Result<Tensor> {
        v.div_scalar((extent * stride) as f64)?
            .mul_scalar(2.0)?
            .sub_scalar(1.0, 1)
    };
    let grid = Tensor::stack(&[to_unit(px, width)?, to_unit(py, height)?], -1)?;
    // Bilinear, zeros outside, corners not aligned.
    Ok(Tensor::grid_sampler(
        &features.to_kind(Kind::Float)?,
        &grid,
        0,
        0,
        false,
    )?)
}

/// RMS norm over the last dimension, in F32.
#[derive(Debug)]
struct RmsNorm {
    weight: Tensor,
}

impl RmsNorm {
    fn new(path: &nn::Path<'_>, size: i64) -> Result<Self> {
        Ok(Self {
            weight: path.var("w", &[size])?,
        })
    }

    fn forward(&self, x: &Tensor) -> koharu_torch::Result<Tensor> {
        rms(x, &self.weight, -1)
    }
}

/// RMS norm over the channels of a map.
#[derive(Debug)]
struct ChannelRmsNorm {
    weight: Tensor,
}

impl ChannelRmsNorm {
    fn new(path: &nn::Path<'_>, channels: i64) -> Result<Self> {
        Ok(Self {
            weight: path.var("w", &[1, channels, 1, 1])?,
        })
    }

    fn forward(&self, x: &Tensor) -> koharu_torch::Result<Tensor> {
        rms(x, &self.weight, 1)
    }
}

fn rms(x: &Tensor, weight: &Tensor, dim: i64) -> koharu_torch::Result<Tensor> {
    let float = x.to_kind(Kind::Float)?;
    let scale = float
        .pow_tensor_scalar(2.0)?
        .mean_dim(&[dim][..], true, Kind::Float)?
        .add_scalar(1e-6, 1)?
        .rsqrt()?;
    float
        .mul_tensor(&scale)?
        .mul_tensor(&weight.to_kind(Kind::Float)?)?
        .to_kind(x.kind())
}

fn convolution(
    path: nn::Path<'_>,
    channels: (i64, i64),
    kernel: [i64; 2],
    stride: i64,
    padding: [i64; 2],
    groups: i64,
    bias: bool,
) -> Result<nn::Conv2D> {
    Ok(nn::conv(
        path,
        channels.0,
        channels.1,
        kernel,
        nn::ConvConfigND {
            stride: [stride, stride],
            padding,
            dilation: [1, 1],
            groups,
            bias,
            padding_mode: nn::PaddingMode::Zeros,
        },
    )?)
}

/// A square convolution without bias.
fn plain(path: nn::Path<'_>, channels: (i64, i64), kernel: i64, stride: i64) -> Result<nn::Conv2D> {
    convolution(
        path,
        channels,
        [kernel; 2],
        stride,
        [(kernel - 1) / 2; 2],
        1,
        false,
    )
}

/// A depthwise convolution without bias.
fn depthwise(
    path: nn::Path<'_>,
    channels: i64,
    kernel: [i64; 2],
    stride: i64,
) -> Result<nn::Conv2D> {
    convolution(
        path,
        (channels, channels),
        kernel,
        stride,
        [(kernel[0] - 1) / 2, (kernel[1] - 1) / 2],
        channels,
        false,
    )
}

fn linear(path: nn::Path<'_>, from: i64, to: i64, bias: bool) -> Result<nn::Linear> {
    Ok(nn::linear(path, from, to, nn::LinearConfig { bias })?)
}

#[derive(Debug)]
struct Stem {
    c1: nn::Conv2D,
    n1: ChannelRmsNorm,
    b1: nn::Conv2D,
    nb1: ChannelRmsNorm,
    b2: nn::Conv2D,
    nb2: ChannelRmsNorm,
    c2: nn::Conv2D,
    n2: ChannelRmsNorm,
    c3: nn::Conv2D,
    n3: ChannelRmsNorm,
}

impl Stem {
    fn new(path: &nn::Path<'_>, c: i64) -> Result<Self> {
        Ok(Self {
            c1: plain(path / "c1", (3, c / 2), 3, 2)?,
            n1: ChannelRmsNorm::new(&(path / "n1"), c / 2)?,
            b1: convolution(path / "b1", (c / 2, c / 4), [2, 2], 1, [0, 0], 1, false)?,
            nb1: ChannelRmsNorm::new(&(path / "nb1"), c / 4)?,
            b2: convolution(path / "b2", (c / 4, c / 2), [2, 2], 1, [0, 0], 1, false)?,
            nb2: ChannelRmsNorm::new(&(path / "nb2"), c / 2)?,
            c2: plain(path / "c2", (c, c / 2), 3, 2)?,
            n2: ChannelRmsNorm::new(&(path / "n2"), c / 2)?,
            c3: plain(path / "c3", (c / 2, c), 1, 1)?,
            n3: ChannelRmsNorm::new(&(path / "n3"), c)?,
        })
    }

    fn forward(&self, x: &Tensor) -> Result<Tensor> {
        let x = self.n1.forward(&self.c1.forward(x)?)?.silu()?;
        let padded = x.pad([0, 1, 0, 1], "constant", None)?;
        let b = self.nb1.forward(&self.b1.forward(&padded)?)?.silu()?;
        let b = b.pad([0, 1, 0, 1], "constant", None)?;
        let b = self.nb2.forward(&self.b2.forward(&b)?)?.silu()?;
        let m = padded.max_pool2d([2, 2], [1, 1], [0, 0], [1, 1], false)?;
        let y = self
            .n2
            .forward(&self.c2.forward(&Tensor::cat(&[m, b], 1)?)?)?
            .silu()?;
        Ok(self.n3.forward(&self.c3.forward(&y)?)?.silu()?)
    }
}

#[derive(Debug)]
struct SqueezeExcite {
    a: nn::Conv2D,
    b: nn::Conv2D,
}

impl SqueezeExcite {
    fn new(path: &nn::Path<'_>, c: i64) -> Result<Self> {
        let mid = 16.max(c / 4);
        Ok(Self {
            a: convolution(path / "a", (c, mid), [1, 1], 1, [0, 0], 1, true)?,
            b: convolution(path / "b", (mid, c), [1, 1], 1, [0, 0], 1, true)?,
        })
    }

    fn forward(&self, x: &Tensor) -> Result<Tensor> {
        let squeezed = x
            .to_kind(Kind::Float)?
            .mean_dim(&[2, 3][..], true, Kind::Float)?
            .to_kind(x.kind())?;
        let gate = self
            .b
            .forward(&self.a.forward(&squeezed)?.silu()?)?
            .sigmoid()?;
        Ok(x.mul_tensor(&gate)?)
    }
}

#[derive(Debug)]
struct Block {
    depthwise: nn::Conv2D,
    n1: ChannelRmsNorm,
    se: Option<SqueezeExcite>,
    ls1: Tensor,
    n2: ChannelRmsNorm,
    pw1: nn::Conv2D,
    pw2: nn::Conv2D,
    ls2: Tensor,
    gated: bool,
}

impl Block {
    fn new(path: &nn::Path<'_>, c: i64, se: bool, gated: bool) -> Result<Self> {
        let hidden = (c * 2 + 16) / 32 * 32;
        Ok(Self {
            depthwise: depthwise(path / "dw" / "dw3", c, [3, 3], 1)?,
            n1: ChannelRmsNorm::new(&(path / "n1"), c)?,
            se: se
                .then(|| SqueezeExcite::new(&(path / "se"), c))
                .transpose()?,
            ls1: path.var("ls1", &[1, c, 1, 1])?,
            n2: ChannelRmsNorm::new(&(path / "n2"), c)?,
            pw1: plain(
                path / "pw1",
                (c, if gated { 2 * hidden } else { hidden }),
                1,
                1,
            )?,
            pw2: plain(path / "pw2", (hidden, c), 1, 1)?,
            ls2: path.var("ls2", &[1, c, 1, 1])?,
            gated,
        })
    }

    fn forward(&self, x: &Tensor) -> Result<Tensor> {
        let mut y = self.n1.forward(&self.depthwise.forward(x)?)?;
        if let Some(se) = &self.se {
            y = se.forward(&y)?;
        }
        let x = x.add_tensor(&self.ls1.mul_tensor(&y)?, 1)?;
        let z = self.pw1.forward(&self.n2.forward(&x)?)?;
        let z = if self.gated {
            let halves = z.chunk(2, 1)?;
            halves[0].silu()?.mul_tensor(&halves[1])?
        } else {
            z.silu()?
        };
        Ok(x.add_tensor(&self.ls2.mul_tensor(&self.pw2.forward(&z)?)?, 1)?)
    }
}

#[derive(Debug)]
struct Down {
    dw: nn::Conv2D,
    n1: ChannelRmsNorm,
    pw1: nn::Conv2D,
    n2: ChannelRmsNorm,
    pw2: nn::Conv2D,
    n3: ChannelRmsNorm,
    skip: nn::Conv2D,
    ns: ChannelRmsNorm,
}

impl Down {
    fn new(path: &nn::Path<'_>, from: i64, to: i64) -> Result<Self> {
        Ok(Self {
            dw: depthwise(path / "dw", from, [3, 3], 2)?,
            n1: ChannelRmsNorm::new(&(path / "n1"), from)?,
            pw1: plain(path / "pw1", (from, to), 1, 1)?,
            n2: ChannelRmsNorm::new(&(path / "n2"), to)?,
            pw2: plain(path / "pw2", (to, to), 1, 1)?,
            n3: ChannelRmsNorm::new(&(path / "n3"), to)?,
            skip: plain(path / "skip", (from, to), 1, 1)?,
            ns: ChannelRmsNorm::new(&(path / "ns"), to)?,
        })
    }

    fn forward(&self, x: &Tensor) -> Result<Tensor> {
        let main = self
            .n2
            .forward(&self.pw1.forward(&self.n1.forward(&self.dw.forward(x)?)?)?)?
            .silu()?;
        let main = self.n3.forward(&self.pw2.forward(&main)?)?;
        let pooled = x.avg_pool2d([2, 2], [2, 2], [0, 0], true, true, None)?;
        let shortcut = self.ns.forward(&self.skip.forward(&pooled)?)?;
        Ok(main.add_tensor(&shortcut, 1)?)
    }
}

#[derive(Debug)]
struct Stage {
    down: Option<Down>,
    blocks: Vec<Block>,
}

impl Stage {
    fn new(
        path: &nn::Path<'_>,
        channels: (i64, i64),
        count: usize,
        down: bool,
        se: bool,
        gated: bool,
    ) -> Result<Self> {
        let first = usize::from(down);
        Ok(Self {
            down: down
                .then(|| Down::new(&(path / 0), channels.0, channels.1))
                .transpose()?,
            blocks: (first..count)
                .map(|index| {
                    Block::new(
                        &(path / index),
                        channels.1,
                        se && (index - first) % 2 == 0,
                        gated,
                    )
                })
                .collect::<Result<_>>()?,
        })
    }

    fn forward(&self, x: &Tensor) -> Result<Tensor> {
        let mut x = match &self.down {
            Some(down) => down.forward(x)?,
            None => x.alias()?,
        };
        for block in &self.blocks {
            x = block.forward(&x)?;
        }
        Ok(x)
    }
}

/// A gated feed-forward layer.
#[derive(Debug)]
struct SwiGlu {
    w12: nn::Linear,
    w3: nn::Linear,
}

impl SwiGlu {
    fn new(path: &nn::Path<'_>, d: i64, hidden: i64) -> Result<Self> {
        Ok(Self {
            w12: linear(path / "w12", d, 2 * hidden, false)?,
            w3: linear(path / "w3", hidden, d, false)?,
        })
    }

    fn forward(&self, x: &Tensor) -> koharu_torch::Result<Tensor> {
        let halves = self.w12.forward(x)?.chunk(2, -1)?;
        self.w3.forward(&halves[0].silu()?.mul_tensor(&halves[1])?)
    }
}

/// The attention, residual scales, and feed-forward shared by both
/// transformers. `T` is `[b, n, d]`.
#[derive(Debug)]
struct Attention {
    heads: i64,
    head: i64,
    n1: RmsNorm,
    qkv: nn::Linear,
    qn: RmsNorm,
    kn: RmsNorm,
    proj: nn::Linear,
    ls1: Tensor,
    n2: RmsNorm,
    ffn: SwiGlu,
    ls2: Tensor,
}

impl Attention {
    fn new(path: &nn::Path<'_>, d: i64, heads: i64, hidden: i64) -> Result<Self> {
        let head = d / heads;
        Ok(Self {
            heads,
            head,
            n1: RmsNorm::new(&(path / "n1"), d)?,
            qkv: linear(path / "qkv", d, 3 * d, false)?,
            qn: RmsNorm::new(&(path / "qn"), head)?,
            kn: RmsNorm::new(&(path / "kn"), head)?,
            proj: linear(path / "proj", d, d, false)?,
            ls1: path.var("ls1", &[d])?,
            n2: RmsNorm::new(&(path / "n2"), d)?,
            ffn: SwiGlu::new(&(path / "ffn"), d, hidden)?,
            ls2: path.var("ls2", &[d])?,
        })
    }

    /// The queries, keys, and values of `t`, each `[b, heads, n, head]`.
    fn split(&self, t: &Tensor) -> Result<(Tensor, Tensor, Tensor)> {
        let size = t.size();
        let parts = self
            .qkv
            .forward(&self.n1.forward(t)?)?
            .view([size[0], size[1], 3, self.heads, self.head])?
            .permute([2, 0, 3, 1, 4])?;
        Ok((
            self.qn.forward(&parts.select_int(0, 0)?)?,
            self.kn.forward(&parts.select_int(0, 1)?)?,
            parts.select_int(0, 2)?,
        ))
    }

    /// Adds the attended values, `[b, heads, n, head]`, to `t`.
    fn attended(&self, t: &Tensor, values: &Tensor) -> Result<Tensor> {
        let size = t.size();
        let joined = values
            .swapaxes(1, 2)?
            .reshape([size[0], size[1], size[2]])?;
        Ok(t.add_tensor(
            &self
                .ls1
                .to_kind(t.kind())?
                .mul_tensor(&self.proj.forward(&joined)?)?,
            1,
        )?)
    }

    fn feed_forward(&self, t: &Tensor) -> Result<Tensor> {
        Ok(t.add_tensor(
            &self
                .ls2
                .to_kind(t.kind())?
                .mul_tensor(&self.ffn.forward(&self.n2.forward(t)?)?)?,
            1,
        )?)
    }
}

/// A block of the attention stage over the stride-16 map.
#[derive(Debug)]
struct VisualBlock {
    cpe_h: nn::Conv2D,
    cpe_v: nn::Conv2D,
    attention: Attention,
}

impl VisualBlock {
    fn new(path: &nn::Path<'_>, d: i64, heads: i64, hidden: i64) -> Result<Self> {
        Ok(Self {
            cpe_h: depthwise(path / "cpe_h", d, [1, 7], 1)?,
            cpe_v: depthwise(path / "cpe_v", d, [7, 1], 1)?,
            attention: Attention::new(path, d, heads, hidden)?,
        })
    }

    fn forward(&self, x: &Tensor, rope: &(Tensor, Tensor)) -> Result<Tensor> {
        let size = x.size();
        let x = x
            .add_tensor(&self.cpe_h.forward(x)?, 1)?
            .add_tensor(&self.cpe_v.forward(x)?, 1)?;
        let t = x.flatten_using_ints(2, -1)?.swapaxes(1, 2)?;
        let (q, k, v) = self.attention.split(&t)?;
        let turn = |x: Tensor| -> Result<Tensor> {
            let (cos, sin) = (rope.0.to_kind(x.kind())?, rope.1.to_kind(x.kind())?);
            let halves = x.chunk(2, -1)?;
            let rotated = Tensor::cat(&[halves[1].neg()?, halves[0].alias()?], -1)?;
            Ok(x.mul_tensor(&cos)?
                .add_tensor(&rotated.mul_tensor(&sin)?, 1)?)
        };
        let attended = Tensor::scaled_dot_product_attention(
            &turn(q)?,
            &turn(k)?,
            &v,
            None::<&Tensor>,
            0.0,
            false,
            None,
            false,
        )?;
        let t = self.attention.attended(&t, &attended)?;
        let t = self.attention.feed_forward(&t)?;
        Ok(t.swapaxes(1, 2)?.reshape(size.as_slice())?)
    }
}

/// Cosines and sines of each cell's row and column, `[1, 1, cells, head]`.
fn rope_2d(height: i64, width: i64, head: i64, device: Device) -> Result<(Tensor, Tensor)> {
    let quarter = head / 4;
    let inverse = Tensor::arange(quarter, (Kind::Float, device))?
        .div_scalar(quarter as f64)?
        .mul_scalar(-(10_000f64.ln()))?
        .exp()?;
    let rows = Tensor::arange(height, (Kind::Float, device))?
        .view([height, 1])?
        .repeat([1, width])?
        .view([-1, 1])?;
    let columns = Tensor::arange(width, (Kind::Float, device))?
        .view([1, width])?
        .repeat([height, 1])?
        .view([-1, 1])?;
    let angles = Tensor::cat(
        &[rows.mul_tensor(&inverse)?, columns.mul_tensor(&inverse)?],
        -1,
    )?;
    let angles = Tensor::cat(&[angles.alias()?, angles], -1)?;
    let angles = angles.view([1, 1, height * width, head])?;
    Ok((angles.cos()?, angles.sin()?))
}

#[derive(Debug)]
struct Encoder {
    head: i64,
    down: nn::Conv2D,
    local_h: nn::Conv2D,
    local_v: nn::Conv2D,
    local_n: ChannelRmsNorm,
    blocks: Vec<VisualBlock>,
    skip: nn::Conv2D,
}

impl Encoder {
    fn new(path: &nn::Path<'_>, arch: &Arch) -> Result<Self> {
        let d = arch.d_att;
        let c = arch.c[2];
        let blocks = path / "blocks";
        Ok(Self {
            head: d / arch.att_heads,
            down: plain(path / "down", (c, d), 1, 1)?,
            local_h: depthwise(path / "local_h", d, [1, 7], 1)?,
            local_v: depthwise(path / "local_v", d, [7, 1], 1)?,
            local_n: ChannelRmsNorm::new(&(path / "local_n"), d)?,
            blocks: (0..arch.att_layers)
                .map(|index| VisualBlock::new(&(&blocks / index), d, arch.att_heads, arch.att_ffn))
                .collect::<Result<_>>()?,
            skip: plain(path / "skip", (c, d), 1, 1)?,
        })
    }

    fn forward(&self, f16: &Tensor) -> Result<Tensor> {
        let size = f16.size();
        let rope = rope_2d(size[2], size[3], self.head, f16.device())?;
        let z = self.down.forward(f16)?;
        let local = self
            .local_h
            .forward(&z)?
            .add_tensor(&self.local_v.forward(&z)?, 1)?;
        let mut z = z.add_tensor(&self.local_n.forward(&local)?.silu()?, 1)?;
        for block in &self.blocks {
            z = block.forward(&z, &rope)?;
        }
        Ok(z.add_tensor(&self.skip.forward(f16)?, 1)?)
    }
}

#[derive(Debug)]
struct Refine {
    dw: nn::Conv2D,
    n: ChannelRmsNorm,
    pw: nn::Conv2D,
}

impl Refine {
    fn new(path: &nn::Path<'_>, c: i64) -> Result<Self> {
        Ok(Self {
            dw: depthwise(path / "dw" / "dw7", c, [7, 7], 1)?,
            n: ChannelRmsNorm::new(&(path / "n"), c)?,
            pw: plain(path / "pw", (c, c), 1, 1)?,
        })
    }

    fn forward(&self, x: &Tensor) -> Result<Tensor> {
        let y = self.pw.forward(&self.n.forward(&self.dw.forward(x)?)?)?;
        Ok(x.add_tensor(&y.silu()?, 1)?)
    }
}

#[derive(Debug)]
struct Dense {
    mean: Tensor,
    std: Tensor,
    stem: Stem,
    stages: [Stage; 3],
    s16: Encoder,
    lat16: nn::Conv2D,
    lat8: nn::Conv2D,
    lat4: nn::Conv2D,
    ref8: Refine,
    ref4: Refine,
    det_dw: nn::Conv2D,
    det_n: ChannelRmsNorm,
    det_pw: nn::Conv2D,
    heat: nn::Conv2D,
    boxes: nn::Conv2D,
    ruby: nn::Conv2D,
    emb4: nn::Conv2D,
    emb8: nn::Conv2D,
}

impl Dense {
    fn new(path: &nn::Path<'_>, arch: &Arch) -> Result<Self> {
        let [c1, c2, c3] = arch.c;
        let neck = arch.neck_c;
        let backbone = path / "bb";
        let head = |name: &str, out: i64| {
            convolution(path / name, (neck, out), [1, 1], 1, [0, 0], 1, true)
        };
        Ok(Self {
            // The reference keeps these in F32 under autocast.
            mean: path.var_with_kind("mean", &[1, 3, 1, 1], Kind::Float)?,
            std: path.var_with_kind("std", &[1, 3, 1, 1], Kind::Float)?,
            stem: Stem::new(&(&backbone / "stem"), c1)?,
            stages: [
                Stage::new(
                    &(&backbone / "s1"),
                    (c1, c1),
                    arch.n[0],
                    false,
                    true,
                    arch.glus[0],
                )?,
                Stage::new(
                    &(&backbone / "s2"),
                    (c1, c2),
                    arch.n[1],
                    true,
                    false,
                    arch.glus[1],
                )?,
                Stage::new(
                    &(&backbone / "s3"),
                    (c2, c3),
                    arch.n[2],
                    true,
                    true,
                    arch.glus[2],
                )?,
            ],
            s16: Encoder::new(&(path / "s16"), arch)?,
            lat16: plain(path / "lat16", (arch.d_att, neck), 1, 1)?,
            lat8: plain(path / "lat8", (c2, neck), 1, 1)?,
            lat4: plain(path / "lat4", (c1, neck), 1, 1)?,
            ref8: Refine::new(&(path / "ref8"), neck)?,
            ref4: Refine::new(&(path / "ref4"), neck)?,
            det_dw: depthwise(path / "det_dw", neck, [5, 5], 1)?,
            det_n: ChannelRmsNorm::new(&(path / "det_n"), neck)?,
            det_pw: plain(path / "det_pw", (neck, neck), 1, 1)?,
            heat: head("heat", 1)?,
            boxes: head("box", 4)?,
            ruby: head("ruby", 1)?,
            emb4: plain(path / "emb4", (neck, arch.p4_emb), 1, 1)?,
            emb8: plain(path / "emb8", (neck, arch.p8_emb), 1, 1)?,
        })
    }

    fn forward(&self, image: &Tensor, kind: Kind) -> Result<Maps> {
        let x = image
            .to_kind(Kind::Float)?
            .sub_tensor(&self.mean, 1)?
            .div_tensor(&self.std)?
            .to_kind(kind)?;
        let f4 = self.stages[0].forward(&self.stem.forward(&x)?)?;
        let f8 = self.stages[1].forward(&f4)?;
        let f16 = self.stages[2].forward(&f8)?;
        let context = self.s16.forward(&f16)?;
        let upsample = |x: &Tensor, like: &Tensor| -> Result<Tensor> {
            let size = like.size();
            Ok(x.upsample_nearest2d([size[2], size[3]], None::<f64>, None::<f64>)?)
        };
        let p8 = self.ref8.forward(
            &self
                .lat8
                .forward(&f8)?
                .add_tensor(&upsample(&self.lat16.forward(&context)?, &f8)?, 1)?,
        )?;
        let p4 = self.ref4.forward(
            &self
                .lat4
                .forward(&f4)?
                .add_tensor(&upsample(&p8, &f4)?, 1)?,
        )?;
        let tower = self
            .det_pw
            .forward(&self.det_n.forward(&self.det_dw.forward(&p4)?)?)?;
        let d4 = p4.add_tensor(&tower.silu()?, 1)?;
        let float = |x: Tensor| x.to_kind(Kind::Float);
        Ok(Maps {
            heat: float(self.heat.forward(&d4)?)?,
            boxes: float(self.boxes.forward(&d4)?)?,
            ruby: float(self.ruby.forward(&d4)?)?,
            emb4: self.emb4.forward(&p4)?,
            emb8: self.emb8.forward(&p8)?,
            context,
        })
    }
}

/// Each box's stroke features at stride 4 and 8, and its size.
#[derive(Debug)]
struct Summarizer {
    c4_1: nn::Conv2D,
    n4_1: ChannelRmsNorm,
    c4_2: nn::Conv2D,
    p8_fc: nn::Linear,
    fuse: nn::Linear,
    size: (nn::Linear, nn::Linear),
    roi_n: RmsNorm,
}

impl Summarizer {
    fn new(path: &nn::Path<'_>, arch: &Arch) -> Result<Self> {
        let e = arch.emb_dim;
        let e4 = e * 3 / 4;
        let size = path / "size_mlp";
        Ok(Self {
            c4_1: plain(path / "c4_1", (arch.p4_emb, 192), 3, 2)?,
            n4_1: ChannelRmsNorm::new(&(path / "n4_1"), 192)?,
            c4_2: convolution(path / "c4_2", (192, e4), [2, 2], 1, [0, 0], 1, false)?,
            p8_fc: linear(path / "p8_fc", 4 * arch.p8_emb, e - e4, false)?,
            fuse: linear(path / "fuse", e, e, false)?,
            size: (
                linear(&size / 0, 4, 32, true)?,
                linear(&size / 2, 32, e, true)?,
            ),
            roi_n: RmsNorm::new(&(path / "roi_n"), e)?,
        })
    }

    /// `[n, emb_dim]` for `[1, n, 4]` boxes and geometry.
    fn forward(&self, maps: &Maps, boxes: &Tensor, geometry: &Tensor) -> Result<Tensor> {
        let count = boxes.size()[1];
        let device = boxes.device();
        // `[1, channels, n, k * k]` to `[n, channels, k, k]`.
        let summary = |features: &Tensor, k: i64, stride: i64| -> Result<Tensor> {
            let (fx, fy) = grid(k, 1.0, device)?;
            let sampled = sample(features, boxes, &fx, &fy, stride)?;
            let channels = features.size()[1];
            Ok(sampled
                .permute([0, 2, 1, 3])?
                .reshape([count, channels, k, k])?
                .to_kind(features.kind())?)
        };
        let s4 = summary(&maps.emb4, 4, 4)?;
        let s8 = summary(&maps.emb8, 2, 8)?;
        let e4 = self
            .c4_2
            .forward(&self.n4_1.forward(&self.c4_1.forward(&s4)?)?.silu()?)?
            .flatten_using_ints(1, -1)?;
        let e8 = self.p8_fc.forward(&s8.flatten_using_ints(1, -1)?)?;
        let e = self.fuse.forward(&Tensor::cat(&[e4, e8], -1)?)?;
        let geometry = geometry.to_kind(Kind::Float)?.view([count, 4])?;
        let extent = geometry.narrow(1, 2, 2)?;
        let size = Tensor::cat(
            &[
                extent.alias()?,
                extent.clamp_min(Scalar::from(1e-3))?.log()?,
            ],
            -1,
        )?
        .to_kind(e.kind())?;
        let size = self.size.1.forward(&self.size.0.forward(&size)?.silu()?)?;
        Ok(self.roi_n.forward(&e.add_tensor(&size, 1)?)?)
    }
}

/// Tokens of each character's surroundings and of the whole image, which the
/// later reading layers look at again.
#[derive(Debug)]
struct Context {
    scale: f64,
    proj4: nn::Linear,
    proj8: nn::Linear,
    proj16: nn::Linear,
    pos4: Tensor,
    pos8: Tensor,
    global_type: Tensor,
    local_norm: RmsNorm,
    global_norm: RmsNorm,
}

impl Context {
    fn new(path: &nn::Path<'_>, arch: &Arch) -> Result<Self> {
        let d = arch.lookback_d;
        Ok(Self {
            scale: arch.lookback_scale,
            proj4: linear(path / "proj4", arch.p4_emb, d, false)?,
            proj8: linear(path / "proj8", arch.p8_emb, d, false)?,
            proj16: linear(path / "proj16", arch.d_att, d, false)?,
            pos4: path.var("pos4", &[1, 1, 36, d])?,
            pos8: path.var("pos8", &[1, 1, 9, d])?,
            global_type: path.var("glb_type", &[1, 1, d])?,
            local_norm: RmsNorm::new(&(path / "loc_n"), d)?,
            global_norm: RmsNorm::new(&(path / "glb_n"), d)?,
        })
    }

    /// `([1, n, 45, d], [1, cells, d])`.
    fn forward(&self, maps: &Maps, boxes: &Tensor) -> Result<(Tensor, Tensor)> {
        let device = boxes.device();
        let local = |features: &Tensor, k: i64, stride: i64| -> Result<Tensor> {
            let (fx, fy) = grid(k, self.scale, device)?;
            Ok(sample(features, boxes, &fx, &fy, stride)?
                .permute([0, 2, 3, 1])?
                .to_kind(features.kind())?)
        };
        let t4 = self.proj4.forward(&local(&maps.emb4, 6, 4)?)?;
        let t8 = self.proj8.forward(&local(&maps.emb8, 3, 8)?)?;
        let local = Tensor::cat(
            &[
                t4.add_tensor(&self.pos4.to_kind(t4.kind())?, 1)?,
                t8.add_tensor(&self.pos8.to_kind(t8.kind())?, 1)?,
            ],
            2,
        )?;
        let global = self
            .proj16
            .forward(&maps.context.flatten_using_ints(2, -1)?.swapaxes(1, 2)?)?;
        let global = global.add_tensor(&self.global_type.to_kind(global.kind())?, 1)?;
        Ok((
            self.local_norm.forward(&local)?,
            self.global_norm.forward(&global)?,
        ))
    }
}

/// Gated cross-attention of each character over its own and the whole image's
/// tokens, under one softmax.
#[derive(Debug)]
struct Lookback {
    heads: i64,
    head: i64,
    n_q: RmsNorm,
    q_proj: nn::Linear,
    kv_proj: nn::Linear,
    qn: RmsNorm,
    kn: RmsNorm,
    out_proj: nn::Linear,
    gate: Tensor,
}

impl Lookback {
    fn new(path: &nn::Path<'_>, arch: &Arch) -> Result<Self> {
        let (d, context, heads) = (arch.d, arch.lookback_d, arch.lookback_heads);
        let head = context / heads;
        Ok(Self {
            heads,
            head,
            n_q: RmsNorm::new(&(path / "n_q"), d)?,
            q_proj: linear(path / "q_proj", d, context, false)?,
            kv_proj: linear(path / "kv_proj", context, 2 * context, false)?,
            qn: RmsNorm::new(&(path / "qn"), head)?,
            kn: RmsNorm::new(&(path / "kn"), head)?,
            out_proj: linear(path / "out_proj", context, d, false)?,
            gate: path.var("gate", &[d])?,
        })
    }

    fn forward(&self, h: &Tensor, local: &Tensor, global: &Tensor) -> Result<Tensor> {
        let (batch, n) = (h.size()[0], h.size()[1]);
        let (tokens, cells) = (local.size()[2], global.size()[1]);
        let (heads, head) = (self.heads, self.head);
        let q = self.qn.forward(
            &self
                .q_proj
                .forward(&self.n_q.forward(h)?)?
                .view([batch, n, heads, head])?,
        )?;
        let near = self
            .kv_proj
            .forward(local)?
            .view([batch, n, tokens, 2, heads, head])?;
        let far = self
            .kv_proj
            .forward(global)?
            .view([batch, cells, 2, heads, head])?;
        // `[b, n, heads, tokens, head]` and `[b, heads, cells, head]`.
        let near_keys = self
            .kn
            .forward(&near.select_int(3, 0)?)?
            .permute([0, 1, 3, 2, 4])?;
        let near_values = near.select_int(3, 1)?.permute([0, 1, 3, 2, 4])?;
        let far_keys = self.kn.forward(&far.select_int(2, 0)?)?.swapaxes(1, 2)?;
        let far_values = far.select_int(2, 1)?.swapaxes(1, 2)?;
        let near_scores = near_keys.matmul(&q.unsqueeze(-1)?)?.squeeze_dim(-1)?;
        let far_scores = q
            .swapaxes(1, 2)?
            .matmul(&far_keys.swapaxes(-2, -1)?)?
            .swapaxes(1, 2)?;
        let weights = Tensor::cat(
            &[
                near_scores.to_kind(Kind::Float)?,
                far_scores.to_kind(Kind::Float)?,
            ],
            -1,
        )?
        .mul_scalar((head as f64).powf(-0.5))?
        .softmax_int(-1, Kind::Float)?
        .to_kind(near_values.kind())?;
        let near_weights = weights.narrow(-1, 0, tokens)?;
        let far_weights = weights.narrow(-1, tokens, cells)?;
        let near_out = near_weights
            .unsqueeze(-2)?
            .matmul(&near_values)?
            .squeeze_dim(-2)?;
        let far_out = far_weights
            .swapaxes(1, 2)?
            .matmul(&far_values)?
            .swapaxes(1, 2)?;
        let joined = near_out
            .add_tensor(&far_out, 1)?
            .reshape([batch, n, heads * head])?;
        Ok(h.add_tensor(
            &self
                .gate
                .to_kind(h.kind())?
                .mul_tensor(&self.out_proj.forward(&joined)?)?,
            1,
        )?)
    }
}

/// A block of the reading transformer, with a bias from where boxes are.
#[derive(Debug)]
struct OrderBlock {
    attention: Attention,
    lookback: Option<Lookback>,
}

impl OrderBlock {
    fn new(path: &nn::Path<'_>, arch: &Arch, looks_back: bool) -> Result<Self> {
        Ok(Self {
            attention: Attention::new(path, arch.d, arch.theads, arch.tffn)?,
            lookback: looks_back
                .then(|| Lookback::new(&(path / "lb"), arch))
                .transpose()?,
        })
    }

    fn forward(&self, h: &Tensor, bias: &Tensor, context: &(Tensor, Tensor)) -> Result<Tensor> {
        let (q, k, v) = self.attention.split(h)?;
        let scores = q
            .to_kind(Kind::Float)?
            .matmul(&k.to_kind(Kind::Float)?.swapaxes(-2, -1)?)?
            .mul_scalar((self.attention.head as f64).powf(-0.5))?
            .add_tensor(&bias.to_kind(Kind::Float)?, 1)?;
        let attended = scores
            .softmax_int(-1, Kind::Float)?
            .to_kind(v.kind())?
            .matmul(&v)?;
        let mut h = self.attention.attended(h, &attended)?;
        if let Some(lookback) = &self.lookback {
            h = lookback.forward(&h, &context.0, &context.1)?;
        }
        self.attention.feed_forward(&h)
    }
}

#[derive(Debug)]
struct Tail {
    summarizer: Summarizer,
    input: nn::Linear,
    relative: (nn::Linear, nn::Linear),
    blocks: Vec<OrderBlock>,
    norm: RmsNorm,
    context: Context,
    classes: nn::Linear,
    marks: nn::Linear,
    pa: nn::Linear,
    pb: nn::Linear,
    pc: nn::Linear,
    pout: nn::Linear,
    start: nn::Linear,
    end: nn::Linear,
}

impl Tail {
    fn new(path: &nn::Path<'_>, arch: &Arch) -> Result<Self> {
        let d = arch.d;
        let features = arch.emb_dim + d;
        let relative = path / "rel_bias";
        let blocks = path / "blocks";
        Ok(Self {
            summarizer: Summarizer::new(path, arch)?,
            input: linear(path / "inp", arch.emb_dim + 4, d, false)?,
            relative: (
                linear(&relative / 0, 4, 32, true)?,
                linear(&relative / 2, 32, arch.theads, true)?,
            ),
            blocks: (0..arch.layers)
                .map(|index| {
                    OrderBlock::new(&(&blocks / index), arch, index < arch.lookback_layers)
                })
                .collect::<Result<_>>()?,
            norm: RmsNorm::new(&(path / "out_n"), d)?,
            context: Context::new(&(path / "lb_ctx"), arch)?,
            classes: linear(path / "cls", features, arch.n_out, true)?,
            marks: linear(path / "mark" / "net", features, 3, true)?,
            pa: linear(path / "pa", d, d, true)?,
            pb: linear(path / "pb", d, d, false)?,
            pc: linear(path / "pc", 4, d, false)?,
            pout: linear(path / "pout", d, 1, true)?,
            start: linear(path / "start", d, 1, true)?,
            end: linear(path / "end", d, 1, true)?,
        })
    }

    fn forward(&self, maps: &Maps, boxes: &Tensor, geometry: &Tensor) -> Result<Reading> {
        let (boxes, geometry) = (boxes.unsqueeze(0)?, geometry.unsqueeze(0)?);
        let e = self.summarizer.forward(maps, &boxes, &geometry)?;
        let context = self.context.forward(maps, &boxes)?;
        let g = geometry.to_kind(Kind::Float)?;
        let position = g.narrow(-1, 0, 2)?;
        let extent = g.narrow(-1, 2, 2)?.clamp_min(Scalar::from(1e-3))?;
        let relative = Tensor::cat(
            &[
                position
                    .unsqueeze(1)?
                    .sub_tensor(&position.unsqueeze(2)?, 1)?,
                extent
                    .unsqueeze(1)?
                    .div_tensor(&extent.unsqueeze(2)?)?
                    .log()?,
            ],
            -1,
        )?
        .to_kind(e.kind())?;
        let count = e.size()[0];
        let input = Tensor::cat(&[e.alias()?, g.view([count, 4])?.to_kind(e.kind())?], -1)?;
        let mut h = self.input.forward(&input)?.unsqueeze(0)?;
        let bias = self
            .relative
            .1
            .forward(&self.relative.0.forward(&relative)?.silu()?)?
            .permute([0, 3, 1, 2])?;
        for block in &self.blocks {
            h = block.forward(&h, &bias, &context)?;
        }
        let h = self.norm.forward(&h)?;
        let features = Tensor::cat(&[e.alias()?, h.select_int(0, 0)?], -1)?;
        let pair = self
            .pa
            .forward(&h)?
            .unsqueeze(2)?
            .add_tensor(&self.pb.forward(&h)?.unsqueeze(1)?, 1)?
            .add_tensor(&self.pc.forward(&relative)?, 1)?;
        let pair = self.pout.forward(&pair.silu()?)?;
        let row = |layer: &nn::Linear| -> Result<Tensor> { Ok(layer.forward(&h)?.view([count])?) };
        Ok(Reading {
            classes: self.classes.forward(&features)?,
            marks: self.marks.forward(&features)?,
            pair: pair.view([count, count])?,
            start: row(&self.start)?,
            end: row(&self.end)?,
        })
    }
}
