//! DINOv3 ViT-L/16 on the page shrunk, giving normalized maps after chosen
//! blocks, at stride 16 of what it reads.

use crate::nn::{self, Module};
use anyhow::Result;
use koharu_torch::{Kind, Tensor};

use super::layers::{attend, conv, layer_norm, linear, linear_without_bias};

const WIDTH: i64 = 1024;
const DEPTH: usize = 24;
const HEADS: i64 = 16;
const HEAD: i64 = WIDTH / HEADS;
const REGISTERS: i64 = 4;
/// The class token and the registers, which have no place on the page.
const PREFIX: i64 = 1 + REGISTERS;

#[derive(Debug)]
pub(super) struct ViT {
    scale: f64,
    taps: Vec<usize>,
    class_token: Tensor,
    register_tokens: Tensor,
    patches: nn::Conv2D,
    layers: Vec<Layer>,
    norm: nn::LayerNorm,
}

#[derive(Debug)]
struct Layer {
    norm1: nn::LayerNorm,
    norm2: nn::LayerNorm,
    query: nn::Linear,
    key: nn::Linear,
    value: nn::Linear,
    out: nn::Linear,
    up: nn::Linear,
    down: nn::Linear,
    scale1: Tensor,
    scale2: Tensor,
}

impl ViT {
    pub(super) fn new(path: nn::Path<'_>, scale: f64, taps: &[usize]) -> Result<Self> {
        let embeddings = &path / "embeddings";
        let config = nn::ConvConfig {
            stride: 16,
            ..Default::default()
        };
        Ok(Self {
            scale,
            taps: taps.to_vec(),
            class_token: embeddings.var("cls_token", &[1, 1, WIDTH])?,
            register_tokens: embeddings.var("register_tokens", &[1, REGISTERS, WIDTH])?,
            patches: conv(&embeddings / "patch_embeddings", 3, WIDTH, 16, config)?,
            layers: (0..DEPTH)
                .map(|index| Layer::new(&path / "layer" / index))
                .collect::<Result<_>>()?,
            norm: layer_norm(&path / "norm", WIDTH, 1e-5)?,
        })
    }

    pub(super) fn forward(&self, page: &Tensor) -> koharu_torch::Result<Vec<Tensor>> {
        let size = page.size();
        let side = |length: i64| (length as f64 * self.scale / 16.0).round_ties_even() as i64 * 16;
        let (height, width) = (side(size[2]), side(size[3]));
        let shrunk =
            page.internal_upsample_bilinear2d_aa([height, width], false, None::<f64>, None::<f64>)?;
        let (rows, columns) = (height / 16, width / 16);
        let patches = self
            .patches
            .forward(&shrunk)?
            .flatten_using_ints(2, -1)?
            .swapaxes(1, 2)?;
        let mut tokens = Tensor::cat(&[&self.class_token, &self.register_tokens, &patches], 1)?;
        let rope = rope(rows, columns, page)?;

        let mut maps = Vec::with_capacity(self.taps.len());
        for (index, layer) in self.layers.iter().enumerate() {
            tokens = layer.forward(&tokens, &rope)?;
            if self.taps.contains(&index) {
                maps.push(
                    self.norm
                        .forward(&tokens)?
                        .narrow(1, PREFIX, rows * columns)?
                        .swapaxes(1, 2)?
                        .reshape([size[0], WIDTH, rows, columns])?,
                );
            }
        }
        Ok(maps)
    }
}

/// DINOv3's rotary embedding of each patch's place, cosines and sines.
fn rope(rows: i64, columns: i64, like: &Tensor) -> koharu_torch::Result<(Tensor, Tensor)> {
    // The checkpoint's frequencies were rounded to BF16 with the rest of the ViT.
    let turns = (0..HEAD / 4)
        .map(|index| 1.0 / 100.0f32.powf(index as f32 * 4.0 / HEAD as f32))
        .collect::<Vec<_>>();
    let turns = Vec::<f32>::try_from(
        Tensor::from_slice(&turns)?
            .to_kind(Kind::BFloat16)?
            .to_kind(Kind::Float)?,
    )?;
    let centre = |index: i64, count: i64| 2.0 * ((index as f32 + 0.5) / count as f32) - 1.0;
    let mut angles = Vec::with_capacity((rows * columns * HEAD) as usize);
    for row in 0..rows {
        for column in 0..columns {
            let start = angles.len();
            for place in [centre(row, rows), centre(column, columns)] {
                angles.extend(
                    turns
                        .iter()
                        .map(|turn| std::f32::consts::TAU * place * turn),
                );
            }
            angles.extend_from_within(start..);
        }
    }
    let angles = Tensor::from_slice(&angles)?
        .view([rows * columns, HEAD])?
        .to(like.device())?;
    Ok((
        angles.cos()?.to_kind(like.kind())?,
        angles.sin()?.to_kind(like.kind())?,
    ))
}

impl Layer {
    fn new(path: nn::Path<'_>) -> Result<Self> {
        let attention = &path / "attention";
        let mlp = &path / "mlp";
        Ok(Self {
            norm1: layer_norm(&path / "norm1", WIDTH, 1e-5)?,
            norm2: layer_norm(&path / "norm2", WIDTH, 1e-5)?,
            query: linear(&attention / "q_proj", WIDTH, WIDTH)?,
            key: linear_without_bias(&attention / "k_proj", WIDTH, WIDTH)?,
            value: linear(&attention / "v_proj", WIDTH, WIDTH)?,
            out: linear(&attention / "o_proj", WIDTH, WIDTH)?,
            up: linear(&mlp / "up_proj", WIDTH, 4 * WIDTH)?,
            down: linear(&mlp / "down_proj", 4 * WIDTH, WIDTH)?,
            scale1: (&path / "layer_scale1").var("lambda1", &[WIDTH])?,
            scale2: (&path / "layer_scale2").var("lambda1", &[WIDTH])?,
        })
    }

    fn forward(
        &self,
        input: &Tensor,
        (cos, sin): &(Tensor, Tensor),
    ) -> koharu_torch::Result<Tensor> {
        let size = input.size();
        let (batch, tokens) = (size[0], size[1]);
        let split = |projection: &nn::Linear, x: &Tensor| {
            projection
                .forward(x)?
                .view([batch, tokens, HEADS, HEAD])?
                .swapaxes(1, 2)
        };
        let turn = |x: Tensor| -> koharu_torch::Result<Tensor> {
            let patches = x.narrow(2, PREFIX, tokens - PREFIX)?;
            let halves = patches.chunk(2, -1)?;
            let rotated = Tensor::cat(&[&halves[1].neg()?, &halves[0]], -1)?;
            let turned = patches
                .mul_tensor(cos)?
                .add_tensor(&rotated.mul_tensor(sin)?, 1)?;
            Tensor::cat(&[&x.narrow(2, 0, PREFIX)?, &turned], 2)
        };
        let normed = self.norm1.forward(input)?;
        let attended = attend(
            &turn(split(&self.query, &normed)?)?,
            &turn(split(&self.key, &normed)?)?,
            &split(&self.value, &normed)?,
        )?;
        let attended = self
            .out
            .forward(&attended.swapaxes(1, 2)?.reshape([batch, tokens, WIDTH])?)?;
        let x = attended.mul_tensor(&self.scale1)?.add_tensor(input, 1)?;
        self.down
            .forward(&self.up.forward(&self.norm2.forward(&x)?)?.gelu("none")?)?
            .mul_tensor(&self.scale2)?
            .add_tensor(&x, 1)
    }
}
