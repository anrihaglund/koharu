//! An imported page's pixels as the app reads them. Every page is drawn, read
//! by the models, and exported upright and as sRGB, but only the browser
//! follows a file's EXIF orientation and colour profile; the native decoders
//! ignore both. So import applies them: it turns a page as its orientation
//! says, and converts it from the profile it embeds, as Photoshop and browsers
//! read it; a file with none is sRGB.

use std::io::Cursor;

use anyhow::{Context as _, Result};
use image::{
    DynamicImage, ImageDecoder as _, ImageReader,
    codecs::png::{CompressionType, FilterType, PngEncoder},
    metadata::Orientation,
};
use moxcms::{ColorProfile, DataColorSpace, Layout, Transform8BitExecutor, TransformOptions};

/// The encoded `image`, upright and in sRGB, as a PNG if either changes its
/// pixels, and as it is otherwise. A profile is ignored when it can't apply:
/// one that doesn't parse, which a browser ignores too; one of other channels
/// than the image decodes to, as a CMYK JPEG's, which the decoder has already
/// made RGB; or one moxcms can't convert. So is one whose conversion moves no
/// channel more than a level, which no one sees, so a page tagged sRGB keeps
/// its bytes rather than becoming a larger PNG.
pub fn normalize(image: Vec<u8>) -> Result<Vec<u8>> {
    let (icc, color, orientation) = {
        let mut decoder = ImageReader::new(Cursor::new(&image))
            .with_guessed_format()?
            .into_decoder()?;
        (
            decoder.icc_profile()?,
            decoder.color_type(),
            decoder.orientation()?,
        )
    };
    let conversion = icc
        .and_then(|icc| ColorProfile::new_from_slice(&icc).ok())
        .and_then(|profile| {
            let layout = match (profile.color_space, color.has_color(), color.has_alpha()) {
                (DataColorSpace::Rgb, true, false) => Layout::Rgb,
                (DataColorSpace::Rgb, true, true) => Layout::Rgba,
                (DataColorSpace::Gray, false, false) => Layout::Gray,
                (DataColorSpace::Gray, false, true) => Layout::GrayAlpha,
                _ => return None,
            };
            let transform = profile
                .create_transform_8bit(
                    layout,
                    &ColorProfile::new_srgb(),
                    layout,
                    TransformOptions::default(),
                )
                .ok()?;
            Some((layout, transform))
        });
    let turned = orientation != Orientation::NoTransforms;
    if !turned && conversion.is_none() {
        return Ok(image);
    }
    let mut decoded = image::load_from_memory(&image)?;
    decoded.apply_orientation(orientation);
    if let Some((layout, transform)) = conversion {
        match to_srgb(&decoded, layout, transform.as_ref())? {
            Some(converted) => decoded = converted,
            None if !turned => return Ok(image),
            None => {}
        }
    }
    let mut png = Vec::new();
    decoded.write_with_encoder(PngEncoder::new_with_quality(
        &mut png,
        CompressionType::Default,
        FilterType::Adaptive,
    ))?;
    Ok(png)
}

/// `image` converted to sRGB at 8 bits, or `None` if no channel would move
/// more than a level.
fn to_srgb(
    image: &DynamicImage,
    layout: Layout,
    transform: &Transform8BitExecutor,
) -> Result<Option<DynamicImage>> {
    let (width, height) = (image.width(), image.height());
    let source = match layout {
        Layout::Rgb => image.to_rgb8().into_raw(),
        Layout::Rgba => image.to_rgba8().into_raw(),
        Layout::Gray => image.to_luma8().into_raw(),
        _ => image.to_luma_alpha8().into_raw(),
    };
    let mut pixels = vec![0; source.len()];
    transform.transform(&source, &mut pixels)?;
    if pixels.iter().zip(&source).all(|(a, b)| a.abs_diff(*b) <= 1) {
        return Ok(None);
    }
    let converted = match layout {
        Layout::Rgb => image::RgbImage::from_raw(width, height, pixels).map(Into::into),
        Layout::Rgba => image::RgbaImage::from_raw(width, height, pixels).map(Into::into),
        Layout::Gray => image::GrayImage::from_raw(width, height, pixels).map(Into::into),
        _ => image::GrayAlphaImage::from_raw(width, height, pixels).map(Into::into),
    };
    converted
        .context("converted pixels do not fill the page")
        .map(Some)
}

#[cfg(test)]
mod tests {
    use image::{ExtendedColorType, ImageEncoder as _, codecs::jpeg::JpegEncoder};

    use super::*;

    fn tagged(pixels: &[u8], color: ExtendedColorType, icc: Option<Vec<u8>>) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = PngEncoder::new(&mut out);
        if let Some(icc) = icc {
            encoder.set_icc_profile(icc).expect("png embeds a profile");
        }
        encoder
            .write_image(pixels, 4, 4, color)
            .expect("encode fixture");
        out
    }

    fn green() -> Vec<u8> {
        (0..16).flat_map(|_| [30, 200, 60]).collect()
    }

    #[test]
    fn an_adobe_rgb_page_is_converted_to_srgb() {
        let adobe = ColorProfile::new_adobe_rgb()
            .encode()
            .expect("encode profile");
        let source = tagged(&green(), ExtendedColorType::Rgb8, Some(adobe));
        let converted = normalize(source.clone()).expect("convert");
        let before = image::load_from_memory(&source).expect("decode").to_rgb8();
        let after = image::load_from_memory(&converted)
            .expect("decode")
            .to_rgb8();
        assert_ne!(before.get_pixel(0, 0), after.get_pixel(0, 0));
    }

    #[test]
    fn a_page_with_no_usable_profile_keeps_its_bytes() {
        let plain = tagged(&green(), ExtendedColorType::Rgb8, None);
        assert_eq!(normalize(plain.clone()).expect("convert"), plain);

        let srgb = ColorProfile::new_srgb().encode().expect("encode profile");
        let tagged_srgb = tagged(&green(), ExtendedColorType::Rgb8, Some(srgb));
        assert_eq!(
            normalize(tagged_srgb.clone()).expect("convert"),
            tagged_srgb
        );

        let broken = tagged(&green(), ExtendedColorType::Rgb8, Some(vec![1, 2, 3, 4]));
        assert_eq!(normalize(broken.clone()).expect("convert"), broken);
    }

    #[test]
    fn a_grey_page_with_a_grey_profile_is_converted() {
        let grey: Vec<u8> = (0..16).map(|level| level * 16).collect();
        let profile = ColorProfile::new_gray_with_gamma(1.0)
            .encode()
            .expect("encode profile");
        let source = tagged(&grey, ExtendedColorType::L8, Some(profile));
        assert_ne!(normalize(source.clone()).expect("convert"), source);
    }

    #[test]
    fn a_page_is_turned_as_its_exif_orientation_says() {
        // Little-endian TIFF with one entry: orientation 6, a quarter turn.
        let exif = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        let mut jpeg = Vec::new();
        let mut encoder = JpegEncoder::new(&mut jpeg);
        encoder
            .set_exif_metadata(exif.to_vec())
            .expect("jpeg embeds exif");
        encoder
            .write_image(&[128; 16 * 8], 16, 8, ExtendedColorType::L8)
            .expect("encode fixture");

        let upright = normalize(jpeg).expect("turn");
        let image = image::load_from_memory(&upright).expect("decode");
        assert_eq!((image.width(), image.height()), (8, 16));
    }
}
