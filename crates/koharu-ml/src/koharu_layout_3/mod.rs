//! Koharu Layout 3: finds a manga or comic page's lettering, dialogue and
//! hand-drawn sound effects alike, and masks its ink.
//!
//! A ConvNeXt-Tiny and a ViT-L read the page; D-FINE's decoder proposes boxes;
//! the sound effects are looked at again; BiRefNet-V2's and ViTMatte's decoders
//! paint each kept box's ink. It runs the `apexH1` checkpoint.
//!
//! Upstream:
//! https://huggingface.co/anrihaglund/koharu-layout-3-rc/blob/4586e4d3a777b6786a79b2555336ef0e96221b91/koharu_layout.py

mod check;
mod config;
mod convnext;
mod detector;
mod ink;
mod layers;
mod network;
mod order;
mod vit;

use anyhow::{Context, Result};
use image::DynamicImage;
use koharu_torch::Device;

use crate::backend::TryIntoDevice;

use self::{config::Config, network::Network};

crate::model_repository!("anrihaglund/koharu-layout-3-rc" @ "4586e4d3a777b6786a79b2555336ef0e96221b91" {
    WEIGHTS = "apexH1.safetensors",
});

/// Each kind's lowest confidence a detection keeps, between 0 and 1, or the
/// checkpoint's.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Options {
    pub text: Option<f32>,
    /// Over the detector's and the second look's judgement together.
    pub onomatopoeia: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Onomatopoeia,
}

/// A page's lettering, in reading order.
#[derive(Debug, Clone)]
pub struct Layout {
    pub width: u32,
    pub height: u32,
    pub lettering: Vec<Lettering>,
}

#[derive(Debug, Clone)]
pub struct Lettering {
    pub kind: Kind,
    pub score: f32,
    /// `x0, y0, x1, y1` in the page's pixels.
    pub bbox: [f32; 4],
    pub mask: Mask,
}

/// A 0/1 mask of the pixels of one rectangle of the page, row by row.
#[derive(Debug, Clone, Default)]
pub struct Mask {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Mask {
    /// The mask of `pixels`, `width` wide at (`x`, `y`), cut to the extent of
    /// its non-zero ones and made 0 or 255.
    fn cropped(x: u32, y: u32, width: u32, pixels: &[u8]) -> Self {
        let width = width as usize;
        let mut extent: Option<[usize; 4]> = None;
        for (index, _) in pixels.iter().enumerate().filter(|&(_, &pixel)| pixel != 0) {
            let (column, row) = (index % width, index / width);
            let [left, top, right, bottom] = extent.unwrap_or([column, row, column, row]);
            extent = Some([left.min(column), top, right.max(column), bottom.max(row)]);
        }
        let Some([left, top, right, bottom]) = extent else {
            return Self::default();
        };
        let pixels = (top..=bottom)
            .flat_map(|row| &pixels[row * width + left..=row * width + right])
            .map(|&pixel| if pixel == 0 { 0 } else { u8::MAX })
            .collect();
        Self {
            x: x + left as u32,
            y: y + top as u32,
            width: (right - left + 1) as u32,
            height: (bottom - top + 1) as u32,
            pixels,
        }
    }
}

#[derive(Debug)]
pub struct KoharuLayout3 {
    network: Network,
}

impl KoharuLayout3 {
    pub async fn load(device: crate::Device) -> Result<Self> {
        let device: Device = device.try_into_device()?;
        let weights_path = WEIGHTS
            .resolve()
            .await
            .context("failed to resolve Koharu Layout 3's weights")?;
        let config = Config::read(&weights_path)?;
        let mut network = Network::new(config, device, crate::backend::precision(device))?;
        network
            .load(&weights_path)
            .with_context(|| format!("failed to load {}", weights_path.display()))?;
        Ok(Self { network })
    }

    /// The page's lettering, masked at the page's size.
    pub fn inference(&self, image: &DynamicImage, options: &Options) -> Result<Layout> {
        koharu_torch::inference_mode(|| self.network.read(image, options))
    }
}

#[cfg(test)]
mod tests {
    use super::Mask;

    #[test]
    fn a_mask_is_cut_to_its_ink() {
        let pixels = [
            0, 0, 0, 0, //
            0, 0, 1, 0, //
            0, 1, 0, 0, //
            0, 0, 0, 0,
        ];
        let mask = Mask::cropped(10, 20, 4, &pixels);
        assert_eq!((mask.x, mask.y, mask.width, mask.height), (11, 21, 2, 2));
        assert_eq!(mask.pixels, [0, 255, 255, 0]);
        assert_eq!(Mask::cropped(0, 0, 4, &[0; 8]).pixels.len(), 0);
    }
}
