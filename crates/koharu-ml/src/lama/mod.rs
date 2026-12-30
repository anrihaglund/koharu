//! LaMa-Halo inference with IOPaint-compatible orchestration.

mod config;
mod halo;
mod model;
mod processor;

use anyhow::{Context, Result};
use image::{DynamicImage, GrayImage, RgbImage};
use koharu_torch::Device;

use crate::backend::TryIntoDevice;

pub use self::config::{HDStrategy, InpaintRequest};
use self::{config::FFCResNetGeneratorConfig, model::Model, processor::InpaintModel};

crate::model_repository!("anrihaglund/lama-halo" @ "ef4ff7cc85b2f43804e56483a07bf491da3f6a1d" {
    WEIGHTS = "model.safetensors"
});

/// How far outside the mask, in pixels of L1 distance, lettering that leaked
/// past it is erased too.
pub const HALO_RADIUS: u8 = 6;

/// An inpainted image and the pixels of it that are generated, non-zero: the
/// mask's and the halo's. Every other pixel is the input's.
#[derive(Debug)]
pub struct Inpainted {
    pub image: RgbImage,
    pub painted: GrayImage,
}

#[derive(Debug)]
pub struct LaMa {
    model: Model,
    processor: InpaintModel,
}

impl LaMa {
    pub async fn load(device: crate::Device) -> Result<Self> {
        let device: Device = device.try_into_device()?;
        let weights_path = WEIGHTS
            .resolve()
            .await
            .context("failed to resolve LaMa weights")?;
        let mut model = Model::new(
            &FFCResNetGeneratorConfig::default(),
            device,
            crate::backend::precision(device),
        )?;
        model
            .load(&weights_path)
            .context("failed to load LaMa safetensors")?;
        Ok(Self {
            model,
            processor: InpaintModel::new(device),
        })
    }

    pub fn inference(
        &self,
        image: &DynamicImage,
        mask: &GrayImage,
        config: &InpaintRequest,
    ) -> Result<Inpainted> {
        koharu_torch::inference_mode(|| self.processor.call(&self.model, image, mask, config))
    }
}
