//! The checkpoint's `config.json`.

use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub(super) struct Config {
    /// Classes of one character; the rest are punctuation pairs and triples,
    /// and the last one rejects a box.
    pub(super) n_cls: usize,
    pub(super) rej_id: i64,
    /// The classes of `゛` and `゜`.
    pub(super) mark_ids: [usize; 2],
    pub(super) arch: Arch,
    pub(super) input: Input,
    pub(super) decode: Decode,
}

#[derive(Debug, Deserialize)]
pub(super) struct Arch {
    pub(super) c: [i64; 3],
    pub(super) n: [usize; 3],
    pub(super) glus: [bool; 3],
    pub(super) d_att: i64,
    pub(super) att_layers: usize,
    pub(super) att_heads: i64,
    pub(super) att_ffn: i64,
    pub(super) neck_c: i64,
    pub(super) p4_emb: i64,
    pub(super) p8_emb: i64,
    pub(super) emb_dim: i64,
    pub(super) d: i64,
    pub(super) layers: usize,
    pub(super) theads: i64,
    pub(super) tffn: i64,
    pub(super) n_out: i64,
    /// How many of the reading layers look back at the image.
    pub(super) lookback_layers: usize,
    pub(super) lookback_d: i64,
    pub(super) lookback_heads: i64,
    pub(super) lookback_scale: f64,
}

#[derive(Debug, Deserialize)]
pub(super) struct Input {
    /// The most 16-pixel cells a crop is resized to.
    pub(super) budget_cells: u64,
}

#[derive(Debug, Deserialize)]
pub(super) struct Decode {
    pub(super) heat_threshold: f32,
    pub(super) nms_iou: f32,
    pub(super) nms_centre_inside: f32,
    pub(super) ruby_threshold: f32,
    pub(super) stride: u32,
    pub(super) max_candidates: usize,
    pub(super) mark_threshold: f32,
    pub(super) beam_width: usize,
}
