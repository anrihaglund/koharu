use std::{fs, path::Path};

use anyhow::{Context as _, Result, bail};
use hayro::{
    RenderCache, RenderSettings,
    hayro_interpret::{
        BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
        InterpreterCache, InterpreterSettings, SoftMask, TransformExt as _, font::GlyphRun,
        interpret_page,
    },
    hayro_syntax::Pdf,
    kurbo::{Affine, BezPath, Rect},
    render_into,
    vello_cpu::{
        Pixels, Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit,
        color::palette::css::WHITE, peniko::ImageAlphaType,
    },
};
use image::{ExtendedColorType, ImageEncoder as _, codecs::png::PngEncoder};
use koharu_renderer::MAX_SURFACE_PIXELS;
use rayon::prelude::*;

use super::EncodedPage;

/// PDF points to pixels at 300 DPI (a point is 1/72 inch), for a page that
/// isn't a scan, which keeps fine lettering and line art. An A4 page is about
/// 33 MiB of RGBA at this scale; each thread renders one page at a time, so its
/// buffer goes before the thread's next.
const PDF_SCALE: f32 = 300.0 / 72.0;

/// What a page draws, to tell a scan's: the pixels per point of the finest
/// image that covers it, and whether it draws anything else.
struct Scan {
    /// The page's width and height in points.
    size: (f64, f64),
    scale: Option<(f64, f64)>,
    /// A path, visible text, or an image that leaves part of the page bare.
    /// A scan's OCR text is invisible.
    other: bool,
}

impl<'a> Device<'a> for Scan {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {
        self.other = true;
    }

    fn push_clip_path(&mut self, _: &ClipPath) {}

    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }

    fn draw_glyph_run(&mut self, _: &GlyphRun<'_, 'a>, _: DrawProps<'a>, mode: &DrawMode) {
        self.other |= !matches!(mode, DrawMode::Invisible);
    }

    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        // The transform is from the image's pixels. Upright or turned a
        // quarter, they run along the page's axes.
        let scale = match props.transform.as_coeffs() {
            [a, 0.0, 0.0, d, _, _] => (1.0 / a.abs(), 1.0 / d.abs()),
            [0.0, b, c, 0.0, _, _] => (1.0 / c.abs(), 1.0 / b.abs()),
            _ => {
                self.other = true;
                return;
            }
        };
        // To within one of its pixels at each edge.
        let (width, height) = (f64::from(image.width()), f64::from(image.height()));
        let bounds = props
            .transform
            .transform_rect_bbox(Rect::new(0.0, 0.0, width, height));
        let covers = bounds.x0 * scale.0 <= 1.0
            && bounds.y0 * scale.1 <= 1.0
            && (self.size.0 - bounds.x1) * scale.0 <= 1.0
            && (self.size.1 - bounds.y1) * scale.1 <= 1.0;
        if !covers {
            self.other = true;
            return;
        }
        self.scale = Some(
            self.scale
                .map_or(scale, |(x, y)| (x.max(scale.0), y.max(scale.1))),
        );
    }

    fn pop_clip(&mut self) {}

    fn pop_transparency_group(&mut self) {}
}

/// A PDF's pages, each rendered with hayro, in parallel and in page order. A
/// page that draws nothing but images that cover it, as a scan's does, comes in
/// at its finest image's own pixels, as Acrobat's Export All Images gives it;
/// any other at `PDF_SCALE`. hayro's caches aren't thread-safe, so each thread
/// keeps its own.
pub(super) fn render(path: &Path) -> Result<Vec<EncodedPage>> {
    let data = fs::read(path).with_context(|| format!("failed to read PDF {}", path.display()))?;
    let pdf = Pdf::new(data)
        .map_err(|error| anyhow::anyhow!("failed to parse PDF {}: {error:?}", path.display()))?;
    let pages = pdf.pages();
    let page_count = pages.len();

    if page_count == 0 {
        bail!("PDF {} contains no pages", path.display());
    }

    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| "page".to_owned());
    let page_number_width = page_count.to_string().len().max(3);

    pages
        .par_iter()
        .enumerate()
        .map_init(
            || (RenderCache::new(), InterpreterCache::new()),
            |(cache, scans), (index, page)| {
                let page_number = index + 1;
                let (width, height) = page.render_dimensions();
                let (width, height) = (f64::from(width), f64::from(height));
                let initial = page.initial_transform(true).to_kurbo();
                let mut scan = Scan {
                    size: (width, height),
                    scale: None,
                    other: false,
                };
                interpret_page(
                    page,
                    &mut Context::new(
                        initial,
                        Rect::new(0.0, 0.0, width, height),
                        scans,
                        page.xref(),
                        InterpreterSettings::default(),
                    ),
                    &mut scan,
                );
                let (x_scale, y_scale) = scan
                    .scale
                    .filter(|_| !scan.other)
                    .unwrap_or((f64::from(PDF_SCALE), f64::from(PDF_SCALE)));
                // A page too large to open or to export as a PSD, as a webtoon
                // strip is, takes both axes down together. The margin keeps
                // rounded sides within the renderer's pixels.
                let (scaled_width, scaled_height) = (width * x_scale, height * y_scale);
                let fit = (f64::from(koharu_psd::MAX_SIDE) / scaled_width.max(scaled_height))
                    .min(
                        (MAX_SURFACE_PIXELS as f64 / (scaled_width * scaled_height)).sqrt() * 0.999,
                    )
                    .min(1.0);
                let (x_scale, y_scale) = (x_scale * fit, y_scale * fit);
                // As `hayro::render`, but rounding the size where it truncates, so
                // a scan's page keeps its last row and column of pixels.
                let mut context = RenderContext::new(
                    (width * x_scale).round().max(1.0) as u16,
                    (height * y_scale).round().max(1.0) as u16,
                );
                render_into(
                    page,
                    cache,
                    &InterpreterSettings::default(),
                    &RenderSettings::default(),
                    &mut context,
                    Affine::scale_non_uniform(x_scale, y_scale) * initial,
                );
                context.flush();
                let mut rendered = Pixmap::new(context.width(), context.height());
                context.render_with(
                    &mut rendered,
                    &mut Resources::default(),
                    RasterizerSettings {
                        target_init: TargetInit::Clear(WHITE),
                        ..Default::default()
                    },
                );
                let (width, height) = (rendered.width().into(), rendered.height().into());
                let (pixels, color) = match rendered.try_take_rgb8(ImageAlphaType::Alpha) {
                    Pixels::Rgb8(pixels) => (pixels, ExtendedColorType::Rgb8),
                    Pixels::Rgba8(pixels) => (pixels, ExtendedColorType::Rgba8),
                };
                let mut bytes = Vec::new();
                PngEncoder::new(&mut bytes)
                    .write_image(&pixels, width, height, color)
                    .with_context(|| {
                        format!(
                            "failed to encode PDF page {page_number} of {} as PNG",
                            path.display()
                        )
                    })?;

                Ok(EncodedPage {
                    name: format!(
                        "{stem}-{page_number:0page_number_width$}.png",
                        page_number_width = page_number_width
                    ),
                    bytes,
                })
            },
        )
        .collect()
}

#[cfg(test)]
mod tests {
    use std::{
        fmt::Write as _,
        time::{SystemTime, UNIX_EPOCH},
    };

    use image::GenericImageView as _;

    use super::*;

    /// A PDF of one page of `size` points per entry: its content stream, and
    /// the 144 by 144 pixel gray image the page may draw as `/Im0`.
    fn pdf(size: (u32, u32), contents: &[&str]) -> Vec<u8> {
        let image = vec![0x80_u8; 144 * 144 * 3];
        let count = contents.len();
        let mut objects: Vec<Vec<u8>> = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            format!(
                "<< /Type /Pages /Kids [{}] /Count {count} >>",
                (0..count)
                    .map(|page| format!("{} 0 R", 4 + page * 2))
                    .collect::<Vec<_>>()
                    .join(" ")
            )
            .into_bytes(),
            [
                b"<< /Type /XObject /Subtype /Image /Width 144 /Height 144 \
                  /ColorSpace /DeviceRGB /BitsPerComponent 8 /Length 62208 >>\nstream\n"
                    .as_slice(),
                &image,
                b"\nendstream",
            ]
            .concat(),
        ];
        for (page, content) in contents.iter().enumerate() {
            objects.push(
                format!(
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] \
                     /Resources << /XObject << /Im0 3 0 R >> >> /Contents {} 0 R >>",
                    size.0,
                    size.1,
                    5 + page * 2
                )
                .into_bytes(),
            );
            objects.push(
                format!(
                    "<< /Length {} >>\nstream\n{content}endstream",
                    content.len()
                )
                .into_bytes(),
            );
        }
        let mut pdf = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::with_capacity(objects.len());
        for (index, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
            pdf.extend_from_slice(object);
            pdf.extend_from_slice(b"\nendobj\n");
        }
        let xref = pdf.len();
        let mut trailer = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
        for offset in offsets {
            writeln!(&mut trailer, "{offset:010} 00000 n ").expect("write xref");
        }
        write!(
            &mut trailer,
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .expect("write trailer");
        pdf.extend_from_slice(trailer.as_bytes());
        pdf
    }

    fn render_pages(contents: &[&str]) -> Vec<(String, (u32, u32))> {
        render_sized((72, 72), contents)
    }

    fn render_sized(size: (u32, u32), contents: &[&str]) -> Vec<(String, (u32, u32))> {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "koharu-import-pdf-{}-{timestamp}.pdf",
            std::process::id()
        ));
        fs::write(&path, pdf(size, contents)).expect("write PDF fixture");
        let pages = render(&path).expect("render PDF");
        fs::remove_file(&path).expect("remove PDF fixture");
        pages
            .into_iter()
            .map(|page| {
                let image =
                    image::load_from_memory_with_format(&page.bytes, image::ImageFormat::Png)
                        .expect("decode rendered page");
                (page.name, image.dimensions())
            })
            .collect()
    }

    #[test]
    fn renders_pdf_pages_as_300_dpi_pngs() {
        let pages = render_pages(&["0 0 0 rg\n0 0 72 72 re f\n"]);
        assert_eq!(pages.len(), 1);
        assert!(pages[0].0.ends_with("-001.png"));
        assert_eq!(pages[0].1, (300, 300));
    }

    #[test]
    fn a_page_too_long_to_open_is_scaled_down_whole() {
        // 20000 points is over 83000 pixels at 300 DPI.
        let pages = render_sized((72, 20000), &["0 0 0 rg\n0 0 72 20000 re f\n"]);
        assert_eq!(pages[0].1, (108, 30000));
    }

    #[test]
    fn a_scan_comes_in_at_its_images_own_pixels() {
        // The image's 144 pixels over 72 points are 2 per point.
        let pages = render_pages(&["q 72 0 0 72 0 0 cm /Im0 Do Q\n"]);
        assert_eq!(pages[0].1, (144, 144));
    }

    #[test]
    fn a_page_with_anything_else_drawn_is_not_a_scan() {
        let pages = render_pages(&[
            "q 72 0 0 72 0 0 cm /Im0 Do Q 0 0 0 rg 10 10 20 20 re f\n",
            // An image that leaves part of the page bare.
            "q 36 0 0 36 0 0 cm /Im0 Do Q\n",
        ]);
        assert_eq!(pages[0].1, (300, 300));
        assert_eq!(pages[1].1, (300, 300));
    }

    #[test]
    fn pages_keep_their_order_and_numbers() {
        let pages = render_pages(&[
            "q 72 0 0 72 0 0 cm /Im0 Do Q\n",
            "0 0 0 rg 0 0 72 72 re f\n",
            "q 72 0 0 72 0 0 cm /Im0 Do Q\n",
        ]);
        let names = pages
            .iter()
            .map(|page| &page.0[page.0.len() - 7..])
            .collect::<Vec<_>>();
        assert_eq!(names, ["001.png", "002.png", "003.png"]);
        let sizes = pages.iter().map(|page| page.1).collect::<Vec<_>>();
        assert_eq!(sizes, [(144, 144), (300, 300), (144, 144)]);
    }
}
