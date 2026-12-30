//! The detector: RT-DETRv4's hybrid encoder over the ConvNeXt's and the ViT's
//! maps, and D-FINE's decoder. It runs in FP32.
//!
//! D-FINE: https://github.com/ArgoHA/D-FINE-seg/tree/fe23779

use crate::nn::{self, Module, ModuleT};
use anyhow::Result;
use koharu_torch::{IndexOp, Kind, Tensor};

use super::{
    convnext::WIDTHS,
    layers::{Mlp, SelfAttention, bilinear, conv, layer_norm, linear, same, unbiased},
};

const WIDTH: i64 = 256;
const HEADS: i64 = 8;
const HIDDEN: i64 = 1024;
const QUERIES: i64 = 300;
const CLASSES: i64 = 4;
const BINS: i64 = 32;
const LAYERS: usize = 4;
/// Sampling points of a query on each level.
const POINTS: [i64; 3] = [3, 6, 3];

#[derive(Debug)]
pub(super) struct Detector {
    encoder: Encoder,
    decoder: Decoder,
}

/// The decoder's answers, `[1, 300, …]`.
pub(super) struct Proposals {
    /// Class logits: text, sound effect, unused, on an object.
    pub(super) logits: Tensor,
    /// Centres and sizes in `0..=1`.
    pub(super) boxes: Tensor,
    pub(super) queries: Tensor,
}

impl Detector {
    pub(super) fn new(path: nn::Path<'_>) -> Result<Self> {
        Ok(Self {
            encoder: Encoder::new(&path / "encoder")?,
            decoder: Decoder::new(&path / "decoder")?,
        })
    }

    /// `maps` are the ConvNeXt's last three and `vit` the ViT's three.
    pub(super) fn forward(
        &self,
        maps: &[Tensor],
        vit: &[Tensor],
    ) -> koharu_torch::Result<Proposals> {
        self.decoder.forward(&self.encoder.forward(maps, vit)?)
    }
}

/// A convolution with its batch norm and RepVGG branch already fused into it.
#[derive(Debug)]
struct ConvAct {
    convolution: nn::Conv2D,
    activate: bool,
}

impl ConvAct {
    fn new(
        path: nn::Path<'_>,
        input: i64,
        output: i64,
        kernel: i64,
        config: nn::ConvConfig,
        activate: bool,
    ) -> Result<Self> {
        Ok(Self {
            convolution: conv(&path / "conv", input, output, kernel, config)?,
            activate,
        })
    }

    fn plain(path: nn::Path<'_>, input: i64, output: i64, kernel: i64) -> Result<Self> {
        Self::new(path, input, output, kernel, same(kernel), true)
    }

    fn forward(&self, input: &Tensor) -> koharu_torch::Result<Tensor> {
        let output = self.convolution.forward(input)?;
        if self.activate {
            output.silu()
        } else {
            Ok(output)
        }
    }
}

#[derive(Debug)]
struct Csp {
    conv1: ConvAct,
    conv2: ConvAct,
    bottlenecks: [ConvAct; 2],
}

impl Csp {
    fn new(path: nn::Path<'_>, input: i64, output: i64) -> Result<Self> {
        let bottleneck =
            |index: i64| ConvAct::plain(&path / "bottlenecks" / index, output, output, 3);
        Ok(Self {
            conv1: ConvAct::plain(&path / "conv1", input, output, 1)?,
            conv2: ConvAct::plain(&path / "conv2", input, output, 1)?,
            bottlenecks: [bottleneck(0)?, bottleneck(1)?],
        })
    }

    fn forward(&self, input: &Tensor) -> koharu_torch::Result<Tensor> {
        let mut x = self.conv1.forward(input)?;
        for block in &self.bottlenecks {
            x = block.forward(&x)?;
        }
        x.add_tensor(&self.conv2.forward(input)?, 1)
    }
}

/// YOLOv9's RepNCSPELAN4.
#[derive(Debug)]
struct Elan {
    cv1: ConvAct,
    cv2: (Csp, ConvAct),
    cv3: (Csp, ConvAct),
    cv4: ConvAct,
}

impl Elan {
    fn new(path: nn::Path<'_>) -> Result<Self> {
        let half = WIDTH / 2;
        let branch = |name: &str, input: i64| -> Result<(Csp, ConvAct)> {
            Ok((
                Csp::new(&path / name / 0, input, half)?,
                ConvAct::plain(&path / name / 1, half, half, 3)?,
            ))
        };
        Ok(Self {
            cv1: ConvAct::plain(&path / "cv1", 2 * WIDTH, 2 * WIDTH, 1)?,
            cv2: branch("cv2", WIDTH)?,
            cv3: branch("cv3", half)?,
            cv4: ConvAct::plain(&path / "cv4", 3 * WIDTH, WIDTH, 1)?,
        })
    }

    fn forward(&self, input: &Tensor) -> koharu_torch::Result<Tensor> {
        let halves = self.cv1.forward(input)?.chunk(2, 1)?;
        let second = self.cv2.1.forward(&self.cv2.0.forward(&halves[1])?)?;
        let third = self.cv3.1.forward(&self.cv3.0.forward(&second)?)?;
        self.cv4
            .forward(&Tensor::cat(&[&halves[0], &halves[1], &second, &third], 1)?)
    }
}

/// YOLOv10's spatial-channel decoupled downsampling.
#[derive(Debug)]
struct Down {
    cv1: ConvAct,
    cv2: ConvAct,
}

impl Down {
    fn new(path: nn::Path<'_>) -> Result<Self> {
        let shrink = nn::ConvConfig {
            stride: 2,
            groups: WIDTH,
            ..same(3)
        };
        Ok(Self {
            cv1: ConvAct::new(&path / "cv1", WIDTH, WIDTH, 1, same(1), false)?,
            cv2: ConvAct::new(&path / "cv2", WIDTH, WIDTH, 3, shrink, false)?,
        })
    }

    fn forward(&self, input: &Tensor) -> koharu_torch::Result<Tensor> {
        self.cv2.forward(&self.cv1.forward(input)?)
    }
}

#[derive(Debug)]
struct EncoderLayer {
    attention: SelfAttention,
    linear1: nn::Linear,
    linear2: nn::Linear,
    norm1: nn::LayerNorm,
    norm2: nn::LayerNorm,
}

#[derive(Debug)]
struct Encoder {
    projections: Vec<(nn::Conv2D, nn::BatchNorm)>,
    joins: Vec<nn::Conv2D>,
    layer: EncoderLayer,
    laterals: [ConvAct; 2],
    fpn: [Elan; 2],
    downs: [Down; 2],
    pan: [Elan; 2],
}

impl Encoder {
    fn new(path: nn::Path<'_>) -> Result<Self> {
        let projections = WIDTHS[1..]
            .iter()
            .enumerate()
            .map(|(index, &width)| {
                let path = &path / "input_proj" / index;
                Ok((
                    conv(&path / "conv", width, WIDTH, 1, unbiased(same(1)))?,
                    nn::batch_norm2d(&path / "norm", WIDTH, Default::default())?,
                ))
            })
            .collect::<Result<_>>()?;
        let joins = (0..3)
            .map(|index| conv(&path / "join" / index, 1024, WIDTH, 1, unbiased(same(1))))
            .collect::<Result<_>>()?;
        let layer = &path / "encoder";
        let lateral = |index: i64| {
            ConvAct::new(
                &path / "lateral_convs" / index,
                WIDTH,
                WIDTH,
                1,
                same(1),
                false,
            )
        };
        let fpn = |index: i64| Elan::new(&path / "fpn_blocks" / index);
        let down = |index: i64| Down::new(&path / "downsample_convs" / index);
        let pan = |index: i64| Elan::new(&path / "pan_blocks" / index);
        Ok(Self {
            projections,
            joins,
            layer: EncoderLayer {
                attention: SelfAttention::new(&layer / "self_attn", WIDTH, HEADS)?,
                linear1: linear(&layer / "linear1", WIDTH, HIDDEN)?,
                linear2: linear(&layer / "linear2", HIDDEN, WIDTH)?,
                norm1: layer_norm(&layer / "norm1", WIDTH, 1e-5)?,
                norm2: layer_norm(&layer / "norm2", WIDTH, 1e-5)?,
            },
            laterals: [lateral(0)?, lateral(1)?],
            fpn: [fpn(0)?, fpn(1)?],
            downs: [down(0)?, down(1)?],
            pan: [pan(0)?, pan(1)?],
        })
    }

    /// Returns the maps at strides 8, 16 and 32.
    fn forward(&self, maps: &[Tensor], vit: &[Tensor]) -> koharu_torch::Result<[Tensor; 3]> {
        let mut levels = Vec::with_capacity(3);
        for ((map, (projection, norm)), (join, tokens)) in maps
            .iter()
            .zip(&self.projections)
            .zip(self.joins.iter().zip(vit))
        {
            let tokens = bilinear(tokens, &map.size()[2..], false)?;
            let joined = projection
                .forward(map)?
                .add_tensor(&join.forward(&tokens)?, 1)?;
            levels.push(norm.forward_t(&joined, false)?);
        }

        let size = levels[2].size();
        let (batch, height, width) = (size[0], size[2], size[3]);
        let x = levels[2].flatten_using_ints(2, -1)?.permute([0, 2, 1])?;
        let place = place(height, width, &x)?;
        let queries = x.add_tensor(&place, 1)?;
        let layer = &self.layer;
        let x = layer
            .norm1
            .forward(&x.add_tensor(&layer.attention.forward(&queries, &x)?, 1)?)?;
        let fed = layer
            .linear2
            .forward(&layer.linear1.forward(&x)?.gelu("none")?)?;
        let x = layer.norm2.forward(&x.add_tensor(&fed, 1)?)?;
        let x = x
            .permute([0, 2, 1])?
            .reshape([batch, WIDTH, height, width])?;
        let deep = self.laterals[0].forward(&x)?;

        let up = |input: &Tensor| {
            let size = input.size();
            input.upsample_nearest2d([size[2] * 2, size[3] * 2], None::<f64>, None::<f64>)
        };
        let middle = self.fpn[0].forward(&Tensor::cat(&[&up(&deep)?, &levels[1]], 1)?)?;
        let middle = self.laterals[1].forward(&middle)?;
        let fine = self.fpn[1].forward(&Tensor::cat(&[&up(&middle)?, &levels[0]], 1)?)?;
        let down = self.downs[0].forward(&fine)?;
        let middle = self.pan[0].forward(&Tensor::cat(&[&down, &middle], 1)?)?;
        let down = self.downs[1].forward(&middle)?;
        let coarse = self.pan[1].forward(&Tensor::cat(&[&down, &deep], 1)?)?;
        Ok([fine, middle, coarse])
    }
}

/// The sine-cosine place of each cell of a `height` × `width` map, `[1, hw, 256]`.
fn place(height: i64, width: i64, like: &Tensor) -> koharu_torch::Result<Tensor> {
    let count = WIDTH / 4;
    let omega = (0..count)
        .map(|index| 1.0 / 10000.0f32.powf(index as f32 / count as f32))
        .collect::<Vec<_>>();
    let mut values = Vec::with_capacity((height * width * WIDTH) as usize);
    for row in 0..height {
        for column in 0..width {
            for at in [row, column] {
                for function in [f32::sin, f32::cos] {
                    values.extend(omega.iter().map(|omega| function(at as f32 * omega)));
                }
            }
        }
    }
    Tensor::from_slice(&values)?
        .view([1, height * width, WIDTH])?
        .to(like.device())
}

#[derive(Debug)]
struct DecoderLayer {
    attention: SelfAttention,
    offsets: nn::Linear,
    weights: nn::Linear,
    gate: nn::Linear,
    gate_norm: nn::LayerNorm,
    linear1: nn::Linear,
    linear2: nn::Linear,
    norm1: nn::LayerNorm,
    norm3: nn::LayerNorm,
    box_head: Mlp,
}

#[derive(Debug)]
struct Decoder {
    output_projection: nn::Linear,
    output_norm: nn::LayerNorm,
    encoder_scores: nn::Linear,
    encoder_boxes: Mlp,
    query_place: Mlp,
    first_boxes: Mlp,
    layers: Vec<DecoderLayer>,
    scores: nn::Linear,
    quality: Mlp,
    up: Tensor,
    reg_scale: Tensor,
}

impl Decoder {
    fn new(path: nn::Path<'_>) -> Result<Self> {
        let output = &path / "enc_output";
        let points = HEADS * POINTS.iter().sum::<i64>();
        let layers = (0..LAYERS)
            .map(|index| {
                let layer = &path / "layers" / index;
                let cross = &layer / "cross_attn";
                let gateway = &layer / "gateway";
                Ok(DecoderLayer {
                    attention: SelfAttention::new(&layer / "self_attn", WIDTH, HEADS)?,
                    offsets: linear(&cross / "sampling_offsets", WIDTH, 2 * points)?,
                    weights: linear(&cross / "attention_weights", WIDTH, points)?,
                    gate: linear(&gateway / "gate", 2 * WIDTH, 2 * WIDTH)?,
                    gate_norm: layer_norm(&gateway / "norm", WIDTH, 1e-5)?,
                    linear1: linear(&layer / "linear1", WIDTH, HIDDEN)?,
                    linear2: linear(&layer / "linear2", HIDDEN, WIDTH)?,
                    norm1: layer_norm(&layer / "norm1", WIDTH, 1e-5)?,
                    norm3: layer_norm(&layer / "norm3", WIDTH, 1e-5)?,
                    box_head: Mlp::new(
                        &path / "dec_bbox_head" / index,
                        &[WIDTH, WIDTH, WIDTH, 4 * (BINS + 1)],
                    )?,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            output_projection: linear(&output / "proj", WIDTH, WIDTH)?,
            output_norm: layer_norm(&output / "norm", WIDTH, 1e-5)?,
            encoder_scores: linear(&path / "enc_score_head", WIDTH, CLASSES)?,
            encoder_boxes: Mlp::new(&path / "enc_bbox_head", &[WIDTH, WIDTH, WIDTH, 4])?,
            query_place: Mlp::new(&path / "query_pos_head", &[4, 2 * WIDTH, WIDTH])?,
            first_boxes: Mlp::new(&path / "pre_bbox_head", &[WIDTH, WIDTH, WIDTH, 4])?,
            layers,
            scores: linear(&path / "dec_score_head", WIDTH, CLASSES)?,
            quality: Mlp::new(&path / "lqe", &[20, 64, 1])?,
            up: path.var("up", &[1])?,
            reg_scale: path.var("reg_scale", &[1])?,
        })
    }

    fn forward(&self, maps: &[Tensor; 3]) -> koharu_torch::Result<Proposals> {
        let shapes = maps.each_ref().map(|map| {
            let size = map.size();
            [size[2], size[3]]
        });
        let flat = maps
            .iter()
            .map(|map| map.flatten_using_ints(2, -1)?.permute([0, 2, 1]))
            .collect::<koharu_torch::Result<Vec<_>>>()?;
        let memory = Tensor::cat(&flat, 1)?;
        let device = memory.device();

        // The encoder's own proposals, one a cell; the likeliest become queries.
        let (anchors, inside) = anchors(&shapes, &memory)?;
        let found = self.output_norm.forward(
            &self
                .output_projection
                .forward(&memory.mul_tensor(&inside)?)?,
        )?;
        let (likeliest, _) = self.encoder_scores.forward(&found)?.max_dim(-1, false)?;
        let (_, top) = likeliest.topk(QUERIES, -1, true, true)?;
        let top = top.unsqueeze(-1)?;
        let mut x = found.gather(1, &top.repeat([1, 1, WIDTH])?, false)?;
        let mut boxes = self
            .encoder_boxes
            .forward(&x)?
            .add_tensor(&anchors.gather(1, &top.repeat([1, 1, 4])?, false)?, 1)?
            .sigmoid()?;

        let lengths = shapes.map(|[height, width]| height * width);
        let values = memory
            .reshape([1, -1, HEADS, WIDTH / HEADS])?
            .permute([0, 2, 3, 1])?
            .split_with_sizes(&lengths[..], -1)?;
        let shares = POINTS
            .iter()
            .flat_map(|&count| std::iter::repeat_n(1.0 / count as f32, count as usize))
            .collect::<Vec<_>>();
        let shares = Tensor::from_slice(&shares)?.view([-1, 1])?.to(device)?;
        let project = self.bin_values()?;
        let scale = f64::try_from(&self.reg_scale)?;

        let mut before = None::<Tensor>;
        let mut corners = None::<Tensor>;
        let mut start = None::<Tensor>;
        for layer in &self.layers {
            let place = self
                .query_place
                .forward(&boxes)?
                .clamp(Some((-10.0).into()), Some(10.0.into()))?;

            let queries = x.add_tensor(&place, 1)?;
            let attended = layer.attention.forward(&queries, &x)?;
            x = layer.norm1.forward(&x.add_tensor(&attended, 1)?)?;
            let sampled = sample(
                layer,
                &x.add_tensor(&place, 1)?,
                &boxes,
                &values,
                &shapes,
                &shares,
            )?;
            let gates = layer
                .gate
                .forward(&Tensor::cat(&[&x, &sampled], -1)?)?
                .sigmoid()?
                .chunk(2, -1)?;
            x = layer.gate_norm.forward(
                &gates[0]
                    .mul_tensor(&x)?
                    .add_tensor(&gates[1].mul_tensor(&sampled)?, 1)?,
            )?;
            let fed = layer.linear2.forward(&layer.linear1.forward(&x)?.relu()?)?;
            let clamped = x
                .add_tensor(&fed, 1)?
                .clamp(Some((-65504.0).into()), Some(65504.0.into()))?;
            x = layer.norm3.forward(&clamped)?;

            if start.is_none() {
                let clipped = boxes.clamp(Some(0.0.into()), Some(1.0.into()))?;
                let inverse = clipped
                    .clamp_min(1e-5)?
                    .div_tensor(&clipped.neg()?.add_scalar(1.0, 1)?.clamp_min(1e-5)?)?
                    .log()?;
                start = Some(
                    self.first_boxes
                        .forward(&x)?
                        .add_tensor(&inverse, 1)?
                        .sigmoid()?,
                );
            }
            let start = start.as_ref().expect("set on the first layer");
            let input = match &before {
                Some(before) => x.add_tensor(before, 1)?,
                None => x.alias()?,
            };
            let mut distribution = layer.box_head.forward(&input)?;
            if let Some(corners) = &corners {
                distribution = distribution.add_tensor(corners, 1)?;
            }
            // Each side's distance from the first box, the mean over its bins.
            let far = distribution
                .reshape([-1, BINS + 1])?
                .softmax_int(1, Kind::Float)?
                .matmul(&project.unsqueeze(1)?)?
                .reshape([1, -1, 4])?;
            let centre = start.i((.., .., 0..2))?;
            let unit = start.i((.., .., 2..4))?.div_scalar(scale)?;
            let low = centre.sub_tensor(
                &far.i((.., .., 0..2))?
                    .add_scalar(0.5 * scale, 1)?
                    .mul_tensor(&unit)?,
                1,
            )?;
            let high = centre.add_tensor(
                &far.i((.., .., 2..4))?
                    .add_scalar(0.5 * scale, 1)?
                    .mul_tensor(&unit)?,
                1,
            )?;
            boxes = Tensor::cat(
                &[
                    &low.add_tensor(&high, 1)?.div_scalar(2.0)?,
                    &high.sub_tensor(&low, 1)?,
                ],
                -1,
            )?;
            corners = Some(distribution);
            before = Some(x.alias()?);
        }

        let corners = corners.expect("the decoder has layers");
        let (spread, _) = corners
            .reshape([1, -1, 4, BINS + 1])?
            .softmax_int(-1, Kind::Float)?
            .topk(4, -1, true, true)?;
        let mean = spread.mean_dim(&[-1i64][..], true, Kind::Float)?;
        let spread = Tensor::cat(&[&spread, &mean], -1)?.reshape([1, -1, 20])?;
        let logits = self
            .scores
            .forward(&x)?
            .add_tensor(&self.quality.forward(&spread)?, 1)?;
        Ok(Proposals {
            logits,
            boxes,
            queries: x,
        })
    }

    /// D-FINE's weighting function W(n).
    fn bin_values(&self) -> koharu_torch::Result<Tensor> {
        let scale = f64::try_from(&self.reg_scale)?.abs();
        let bound = f64::try_from(&self.up)?.abs() * scale;
        let step = (bound + 1.0).powf(2.0 / (BINS - 2) as f64);
        let half = (BINS / 2) as i32;
        let mut values = vec![-2.0 * bound];
        values.extend((1..half).rev().map(|index| 1.0 - step.powi(index)));
        values.push(0.0);
        values.extend((1..half).map(|index| step.powi(index) - 1.0));
        values.push(2.0 * bound);
        let values = values
            .into_iter()
            .map(|value| value as f32)
            .collect::<Vec<_>>();
        Tensor::from_slice(&values)?.to(self.up.device())
    }
}

/// Multi-scale deformable cross-attention: each query reads a few points about
/// its box on every level.
fn sample(
    layer: &DecoderLayer,
    queries: &Tensor,
    boxes: &Tensor,
    values: &[Tensor],
    shapes: &[[i64; 2]; 3],
    shares: &Tensor,
) -> koharu_torch::Result<Tensor> {
    let count = queries.size()[1];
    let total = POINTS.iter().sum::<i64>();
    let offsets = layer
        .offsets
        .forward(queries)?
        .reshape([1, count, HEADS, total, 2])?;
    let weights = layer
        .weights
        .forward(queries)?
        .reshape([1, count, HEADS, total])?
        .softmax_int(-1, Kind::Float)?;
    let centre = boxes.i((.., .., 0..2))?.unsqueeze(2)?.unsqueeze(2)?;
    let size = boxes.i((.., .., 2..4))?.unsqueeze(2)?.unsqueeze(2)?;
    let at = centre.add_tensor(
        &offsets
            .mul_tensor(shares)?
            .mul_tensor(&size)?
            .mul_scalar(0.5)?,
        1,
    )?;
    // [heads, queries, points, 2]
    let grids = at
        .permute([0, 2, 1, 3, 4])?
        .flatten_using_ints(0, 1)?
        .split_with_sizes(&POINTS[..], -2)?;
    let seen = values
        .iter()
        .zip(&grids)
        .zip(shapes)
        .map(|((values, grid), &[height, width])| {
            Tensor::grid_sampler(
                &values.reshape([HEADS, WIDTH / HEADS, height, width])?,
                &grid.mul_scalar(2.0)?.sub_scalar(1.0, 1)?,
                0,
                0,
                false,
            )
        })
        .collect::<koharu_torch::Result<Vec<_>>>()?;
    let weights = weights
        .permute([0, 2, 1, 3])?
        .reshape([HEADS, 1, count, total])?;
    Tensor::cat(&seen, -1)?
        .mul_tensor(&weights)?
        .sum_dim_intlist(&[-1i64][..], false, Kind::Float)?
        .reshape([1, -1, count])?
        .permute([0, 2, 1])
}

/// Each cell's anchor in logit space, `[1, hw, 4]`, and whether it lies inside
/// the page, `[1, hw, 1]`, 0 or 1.
fn anchors(shapes: &[[i64; 2]; 3], like: &Tensor) -> koharu_torch::Result<(Tensor, Tensor)> {
    let mut anchors = Vec::new();
    let mut inside = Vec::new();
    for (level, &[height, width]) in shapes.iter().enumerate() {
        let side = 0.05 * (1 << level) as f32;
        for row in 0..height {
            for column in 0..width {
                let anchor = [
                    (column as f32 + 0.5) / width as f32,
                    (row as f32 + 0.5) / height as f32,
                    side,
                    side,
                ];
                let good = anchor.iter().all(|&value| value > 0.01 && value < 0.99);
                anchors.extend(anchor.map(|value| {
                    if good {
                        (value / (1.0 - value)).ln()
                    } else {
                        f32::INFINITY
                    }
                }));
                inside.push(f32::from(u8::from(good)));
            }
        }
    }
    let count = inside.len() as i64;
    Ok((
        Tensor::from_slice(&anchors)?
            .view([1, count, 4])?
            .to(like.device())?,
        Tensor::from_slice(&inside)?
            .view([1, count, 1])?
            .to(like.device())?,
    ))
}
