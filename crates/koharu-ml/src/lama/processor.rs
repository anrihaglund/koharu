//! IOPaint-compatible LaMa preprocessing, crop orchestration, and postprocessing.
//!
//! Original implementations:
//! https://github.com/Sanster/IOPaint/blob/61a759fb3f332bacdce8b2813f4837495c9b86e0/iopaint/model/base.py#L57-L192
//! https://github.com/Sanster/IOPaint/blob/61a759fb3f332bacdce8b2813f4837495c9b86e0/iopaint/helper.py#L187-L267

use anyhow::{Context, Result, anyhow, ensure};
use fast_image_resize::{FilterType, ResizeAlg, ResizeOptions, Resizer};
use image::{DynamicImage, GrayImage, Luma, RgbImage};
use imageproc::contours::{BorderType, find_contours_with_threshold};
use imageproc::distance_transform::{
    Norm, distance_transform, euclidean_squared_distance_transform,
};
use koharu_torch::{Device, Kind, MemoryFormat, Scalar, Tensor};

use super::{
    HALO_RADIUS, Inpainted,
    config::{HDStrategy, InpaintRequest},
    model::Model,
};

#[derive(Debug)]
pub(super) struct InpaintModel {
    device: Device,
}

impl InpaintModel {
    pub(super) fn new(device: Device) -> Self {
        Self { device }
    }

    pub(super) fn call(
        &self,
        model: &Model,
        image: &DynamicImage,
        mask: &GrayImage,
        config: &InpaintRequest,
    ) -> Result<Inpainted> {
        let image = image.to_rgb8();
        ensure!(
            image.dimensions() == mask.dimensions(),
            "image and mask dimensions differ: image={:?}, mask={:?}",
            image.dimensions(),
            mask.dimensions()
        );
        ensure!(
            image.width() > 0 && image.height() > 0,
            "image dimensions must be non-zero"
        );

        match config.hd_strategy {
            HDStrategy::Crop
                if image.width().max(image.height()) > config.hd_strategy_crop_trigger_size =>
            {
                let boxes = boxes_from_mask(mask);
                let mut crop_results = Vec::with_capacity(boxes.len());
                for bounding_box in boxes {
                    let crop_box = crop_box(
                        image.width(),
                        image.height(),
                        bounding_box,
                        config.hd_strategy_crop_margin,
                    );
                    let [left, top, right, bottom] = crop_box;
                    let crop_image =
                        image::imageops::crop_imm(&image, left, top, right - left, bottom - top)
                            .to_image();
                    let crop_mask =
                        image::imageops::crop_imm(mask, left, top, right - left, bottom - top)
                            .to_image();
                    crop_results
                        .push((self.pad_forward(model, &crop_image, &crop_mask)?, crop_box));
                }

                // Deliberate divergence: upstream pastes each whole crop, which
                // would put the source back over halo pixels an earlier crop
                // painted.
                let mut painted = GrayImage::new(image.width(), image.height());
                let mut result = image;
                for (crop, [left, top, _, _]) in crop_results {
                    for (x, y, pixel) in crop.painted.enumerate_pixels() {
                        if pixel[0] != 0 {
                            result.put_pixel(left + x, top + y, *crop.image.get_pixel(x, y));
                            painted.put_pixel(left + x, top + y, *pixel);
                        }
                    }
                }
                Ok(Inpainted {
                    image: result,
                    painted,
                })
            }
            HDStrategy::Resize
                if image.width().max(image.height()) > config.hd_strategy_resize_limit =>
            {
                let (width, height) = resize_dimensions(
                    image.width(),
                    image.height(),
                    config.hd_strategy_resize_limit,
                );
                let resized_image = resize_rgb(&image, width, height)?;
                let resized_mask = resize_gray(mask, width, height)?;
                let resized = self.pad_forward(model, &resized_image, &resized_mask)?;
                let mut result = resize_rgb(&resized.image, image.width(), image.height())?;
                let mut painted = resize_gray(&resized.painted, image.width(), image.height())?;
                for ((x, y, painted), mask) in painted.enumerate_pixels_mut().zip(mask.pixels()) {
                    if painted[0] >= 127 || mask[0] >= 127 {
                        *painted = Luma([u8::MAX]);
                    } else {
                        *painted = Luma([0]);
                        result.put_pixel(x, y, *image.get_pixel(x, y));
                    }
                }
                Ok(Inpainted {
                    image: result,
                    painted,
                })
            }
            _ => self.pad_forward(model, &image, mask),
        }
    }

    fn pad_forward(&self, model: &Model, image: &RgbImage, mask: &GrayImage) -> Result<Inpainted> {
        let width = image.width();
        let height = image.height();
        let image_tensor = Tensor::from_slice(image.as_raw())?
            .view([i64::from(height), i64::from(width), 3])?
            .to(self.device)?
            .permute([2, 0, 1])?
            .unsqueeze(0)?
            .contiguous(MemoryFormat::Contiguous)?;
        let model_image =
            pad_img_to_modulo(image_tensor.to_kind(Kind::Float)?.div_scalar(255.0)?, 8)?;
        let halo = HaloInputs::new(mask, 8);
        let shape = [1, 1, i64::from(halo.height), i64::from(halo.width)];
        let tensor = |values: &[f32]| -> Result<Tensor> {
            Ok(Tensor::from_slice(values)?.view(shape)?.to(self.device)?)
        };
        let (output, painted) = model.forward(
            &model_image,
            &tensor(&halo.mask)?,
            &tensor(&halo.distance)?,
            &tensor(&halo.ring)?,
        )?;
        let crop = |tensor: Tensor| -> Result<Tensor> {
            Ok(tensor
                .narrow(2, 0, i64::from(height))?
                .narrow(3, 0, i64::from(width))?)
        };
        let output = crop(output)?
            .clamp(Some(Scalar::from(0.0)), Some(Scalar::from(1.0)))?
            .mul_scalar(255.0)?;
        let painted = crop(painted)?;
        // Unpainted pixels come from the bytes, as `x / 255 * 255` may round down.
        let output = output
            .mul_tensor(&painted)?
            .add_tensor(
                &image_tensor
                    .to_kind(Kind::Float)?
                    .mul_tensor(&painted.neg()?.add_scalar(1.0, 1)?)?,
                1,
            )?
            .to_kind(Kind::Uint8)?;
        Ok(Inpainted {
            image: post_process(&output, width, height)?,
            painted: GrayImage::from_raw(
                width,
                height,
                to_bytes(&painted.mul_scalar(255.0)?.to_kind(Kind::Uint8)?)?,
            )
            .context("failed to convert the LaMa painted mask")?,
        })
    }
}

/// What the halo detector reads of a mask, padded on every side the image is.
struct HaloInputs {
    width: u32,
    height: u32,
    /// Binary.
    mask: Vec<f32>,
    /// `(d(mask) - d(!mask)) / 64` in `-1..=1`, where `d` is each pixel's
    /// Euclidean distance to the nearest pixel outside the set.
    distance: Vec<f32>,
    /// The unmasked pixels within [`HALO_RADIUS`] of the mask.
    ring: Vec<f32>,
}

impl HaloInputs {
    fn new(mask: &GrayImage, modulo: u32) -> Self {
        let width = ceil_modulo(mask.width(), modulo);
        let height = ceil_modulo(mask.height(), modulo);
        let inside = GrayImage::from_fn(width, height, |x, y| {
            let x = symmetric_index(x, mask.width());
            let y = symmetric_index(y, mask.height());
            Luma([u8::from(mask.get_pixel(x, y)[0] > 0)])
        });
        let outside = GrayImage::from_fn(width, height, |x, y| {
            Luma([u8::from(inside.get_pixel(x, y)[0] == 0)])
        });
        // Each transform measures to the nearest non-zero pixel.
        let to_outside = euclidean_squared_distance_transform(&outside);
        let to_inside = euclidean_squared_distance_transform(&inside);
        let distance = to_outside
            .pixels()
            .zip(to_inside.pixels())
            .map(|(outside, inside)| {
                (((outside[0].sqrt() - inside[0].sqrt()) / 64.0) as f32).clamp(-1.0, 1.0)
            })
            .collect();
        let ring = distance_transform(&inside, Norm::L1)
            .pixels()
            .map(|pixel| f32::from(u8::from((1..=HALO_RADIUS).contains(&pixel[0]))))
            .collect();
        Self {
            width,
            height,
            mask: inside.pixels().map(|pixel| f32::from(pixel[0])).collect(),
            distance,
            ring,
        }
    }
}

fn resize_dimensions(width: u32, height: u32, size_limit: u32) -> (u32, u32) {
    let ratio = size_limit as f64 / width.max(height) as f64;
    (
        (width as f64 * ratio + 0.5) as u32,
        (height as f64 * ratio + 0.5) as u32,
    )
}

fn resize_rgb(image: &RgbImage, width: u32, height: u32) -> Result<RgbImage> {
    let mut output = RgbImage::new(width, height);
    Resizer::new()
        .resize(
            image,
            &mut output,
            &ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::CatmullRom)),
        )
        .map_err(|error| anyhow!("failed to resize LaMa RGB image: {error}"))?;
    Ok(output)
}

fn resize_gray(image: &GrayImage, width: u32, height: u32) -> Result<GrayImage> {
    let mut output = GrayImage::new(width, height);
    Resizer::new()
        .resize(
            image,
            &mut output,
            &ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::CatmullRom)),
        )
        .map_err(|error| anyhow!("failed to resize LaMa mask: {error}"))?;
    Ok(output)
}

fn boxes_from_mask(mask: &GrayImage) -> Vec<[u32; 4]> {
    let width = mask.width();
    let mut left = width;
    let mut top = mask.height();
    let mut right = 0;
    let mut bottom = 0;
    for y in 0..mask.height() {
        let row = &mask.as_raw()[y as usize * width as usize..(y + 1) as usize * width as usize];
        let Some(row_left) = row.iter().position(|value| *value > 127) else {
            continue;
        };
        let row_right = row
            .iter()
            .rposition(|value| *value > 127)
            .expect("masked row must have a right edge");
        left = left.min(row_left as u32);
        top = top.min(y);
        right = right.max(row_right as u32 + 1);
        bottom = y + 1;
    }
    if right <= left || bottom <= top {
        return Vec::new();
    }

    let cropped_width = right - left;
    let cropped_height = bottom - top;
    let padded_width = cropped_width + 2;
    let mut padded = GrayImage::new(padded_width, cropped_height + 2);
    for y in 0..cropped_height as usize {
        let source_start = (top as usize + y) * width as usize + left as usize;
        let target_start = (y + 1) * padded_width as usize + 1;
        padded.as_flat_samples_mut().samples[target_start..target_start + cropped_width as usize]
            .copy_from_slice(&mask.as_raw()[source_start..source_start + cropped_width as usize]);
    }

    // Where crops overlap, the last one pasted wins, so their order shows.
    // OpenCV, which upstream finds contours with, lists them last found first.
    find_contours_with_threshold::<u32>(&padded, 127)
        .into_iter()
        .rev()
        .filter(|contour| contour.border_type == BorderType::Outer && contour.parent.is_none())
        .filter_map(|contour| {
            let mut points = contour.points.into_iter();
            let first = points.next()?;
            let mut contour_left = first.x;
            let mut contour_top = first.y;
            let mut contour_right = first.x;
            let mut contour_bottom = first.y;
            for point in points {
                contour_left = contour_left.min(point.x);
                contour_top = contour_top.min(point.y);
                contour_right = contour_right.max(point.x);
                contour_bottom = contour_bottom.max(point.y);
            }
            Some([
                left + contour_left.saturating_sub(1),
                top + contour_top.saturating_sub(1),
                (left + contour_right).min(mask.width()),
                (top + contour_bottom).min(mask.height()),
            ])
        })
        .filter(|[left, top, right, bottom]| right > left && bottom > top)
        .collect()
}

fn crop_box(
    image_width: u32,
    image_height: u32,
    [left, top, right, bottom]: [u32; 4],
    margin: u32,
) -> [u32; 4] {
    let image_width = i64::from(image_width);
    let image_height = i64::from(image_height);
    let crop_width = i64::from(right - left) + i64::from(margin) * 2;
    let crop_height = i64::from(bottom - top) + i64::from(margin) * 2;
    let center_x = (i64::from(left) + i64::from(right)) / 2;
    let center_y = (i64::from(top) + i64::from(bottom)) / 2;

    let raw_left = center_x - crop_width / 2;
    let raw_right = center_x + crop_width / 2;
    let raw_top = center_y - crop_height / 2;
    let raw_bottom = center_y + crop_height / 2;

    let mut left = raw_left.max(0);
    let mut right = raw_right.min(image_width);
    let mut top = raw_top.max(0);
    let mut bottom = raw_bottom.min(image_height);

    if raw_left < 0 {
        right += -raw_left;
    }
    if raw_right > image_width {
        left -= raw_right - image_width;
    }
    if raw_top < 0 {
        bottom += -raw_top;
    }
    if raw_bottom > image_height {
        top -= raw_bottom - image_height;
    }

    [
        left.clamp(0, image_width) as u32,
        top.clamp(0, image_height) as u32,
        right.clamp(0, image_width) as u32,
        bottom.clamp(0, image_height) as u32,
    ]
}

fn post_process(tensor: &Tensor, width: u32, height: u32) -> Result<RgbImage> {
    RgbImage::from_raw(width, height, to_bytes(tensor)?)
        .context("failed to convert LaMa tensor to RGB image")
}

/// The bytes of a `[1, C, H, W]` tensor, channels interleaved.
fn to_bytes(tensor: &Tensor) -> Result<Vec<u8>> {
    let tensor = tensor
        .squeeze_dim(0)?
        .permute([1, 2, 0])?
        .contiguous(MemoryFormat::Contiguous)?
        .to(Device::Cpu)?
        .view([-1])?;
    Ok(Vec::<u8>::try_from(&tensor)?)
}

fn pad_img_to_modulo(tensor: Tensor, modulo: u32) -> Result<Tensor> {
    let height = tensor.size()[2] as u32;
    let width = tensor.size()[3] as u32;
    let out_height = ceil_modulo(height, modulo);
    let out_width = ceil_modulo(width, modulo);
    let height_indices = symmetric_indices(height, out_height, tensor.device())?;
    let width_indices = symmetric_indices(width, out_width, tensor.device())?;
    Ok(tensor
        .index_select(2, &height_indices)?
        .index_select(3, &width_indices)?)
}

fn ceil_modulo(value: u32, modulo: u32) -> u32 {
    if value.is_multiple_of(modulo) {
        value
    } else {
        (value / modulo + 1) * modulo
    }
}

fn symmetric_indices(length: u32, output_length: u32, device: Device) -> Result<Tensor> {
    if !device.is_cuda() {
        let indices = (0..output_length)
            .map(|index| i64::from(symmetric_index(index, length)))
            .collect::<Vec<_>>();
        return Ok(Tensor::from_slice(&indices)?.to(device)?);
    }
    let length = i64::from(length);
    let period = length * 2;
    let indices = Tensor::arange(i64::from(output_length), (Kind::Int64, device))?;
    let indices =
        indices.sub_tensor(&indices.floor_divide_scalar(period)?.mul_scalar(period)?, 1)?;
    Ok(indices.where_self(
        &indices.lt_scalar(length)?,
        &indices.sub_scalar(period, 1)?.neg()?.sub_scalar(1, 1)?,
    )?)
}

fn symmetric_index(index: u32, length: u32) -> u32 {
    let index = index % (length * 2);
    if index < length {
        index
    } else {
        length * 2 - index - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halo_inputs_measure_from_the_padded_mask() {
        let mut mask = GrayImage::new(30, 24);
        mask.put_pixel(10, 8, Luma([u8::MAX]));
        let halo = HaloInputs::new(&mask, 8);
        assert_eq!((halo.width, halo.height), (32, 24));
        let at = |x: u32, y: u32| (y * halo.width + x) as usize;

        assert_eq!(halo.mask[at(10, 8)], 1.0);
        assert_eq!(halo.distance[at(10, 8)], 1.0 / 64.0);
        assert_eq!(halo.distance[at(13, 12)], -5.0 / 64.0);
        assert_eq!(halo.ring[at(10, 8)], 0.0);
        assert_eq!(halo.ring[at(16, 8)], 1.0);
        assert_eq!(halo.ring[at(17, 8)], 0.0);
        assert_eq!(halo.ring[at(14, 11)], 0.0);
    }

    #[test]
    fn boxes_come_in_the_order_opencv_lists_contours() {
        let mask = GrayImage::from_fn(8, 8, |x, y| {
            Luma([if matches!((x, y), (1, 1) | (5, 5)) {
                255
            } else {
                0
            }])
        });
        assert_eq!(boxes_from_mask(&mask), [[5, 5, 6, 6], [1, 1, 2, 2]]);
    }
}
