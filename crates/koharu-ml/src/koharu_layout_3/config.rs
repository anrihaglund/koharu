//! What the checkpoint's metadata says of how to run it.

use std::{fs::File, path::Path};

use anyhow::{Context, Result};
use safetensors::SafeTensors;
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub(super) struct Config {
    /// A page's longest side, and the most pixels it is read at.
    pub(super) long_side: u32,
    pub(super) area: u64,
    /// The ViT reads the page shrunk by this.
    pub(super) vit_scale: f64,
    pub(super) vit_taps: Vec<usize>,
    /// How many of the detector's queries are considered.
    pub(super) proposals: i64,
    /// The detector's confidence text needs, and a sound effect to be taken
    /// without a second look.
    pub(super) bar: f32,
    pub(super) rule: Rule,
    /// The logit where no box looks.
    pub(super) low: f64,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub(super) struct Rule {
    /// The check's share of a sound effect's logit; the detector's is the rest.
    pub(super) share: f32,
    /// The logit a sound effect needs.
    pub(super) bar: f32,
    /// The detector's confidence a sound effect needs to be looked at closely,
    /// and to be taken where the others cover less than half of it.
    pub(super) second_chance: f32,
}

impl Config {
    pub(super) fn read(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        // The runtime keeps a pinned file read-only once it is checked.
        let mapping = unsafe { memmap2::Mmap::map(&file) }?;
        let (_, header) = SafeTensors::read_metadata(&mapping)?;
        let config = header
            .metadata()
            .as_ref()
            .and_then(|metadata| metadata.get("config"))
            .context("the weights carry no config")?;
        Ok(serde_json::from_str(config)?)
    }
}
