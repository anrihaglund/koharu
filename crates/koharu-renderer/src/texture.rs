//! A texture sampled from a painted area of a page, reproducible anywhere on it.
//!
//! Screentones repeat on a lattice, often a rotated one. That lattice is measured
//! from the sample and every new pixel is copied from the lattice-equivalent spot
//! inside it, so dots stay crisp and stay in phase with the page. Texture that
//! does not repeat is grown once by an inpainting model and then mirror-tiled.

use image::{GrayImage, Luma, Rgb, RgbImage, Rgba, RgbaImage};

/// Longest side of the patch searched for repetition.
const ANALYSIS_SIDE: u32 = 192;
/// Longest period searched for, in pixels.
const MAX_PERIOD: i64 = 48;
/// Shifts shorter than this are just a pixel resembling its neighbour.
const MIN_PERIOD: i64 = 3;
/// Correlation a shift needs to count as a repeat.
const MIN_CORRELATION: f64 = 0.45;
/// Luma variance below which the sample is a flat tone.
const FLAT_VARIANCE: f64 = 6.0;
/// Side of the canvas the model grows a non-repeating sample into.
const GROWN_MIN: u32 = 256;
const GROWN_MAX: u32 = 768;

type Vector = (f64, f64);

#[derive(Clone, Debug)]
enum Pattern {
    Flat([u8; 3]),
    Lattice {
        a: Vector,
        b: Vector,
        anchor: Vector,
    },
    /// Not repeating: mirror-tiled from `tile`, whose top-left sits at `offset`
    /// in sample coordinates.
    Irregular {
        tile: RgbImage,
        offset: (i64, i64),
    },
}

#[derive(Clone, Debug)]
pub struct Texture {
    sample: RgbImage,
    known: GrayImage,
    /// Page position of the sample's top-left pixel.
    origin: (i64, i64),
    pattern: Pattern,
}

impl Texture {
    /// `known` marks (non-zero) the painted pixels of `sample`, which sits at
    /// `origin` on the page. Returns `None` when nothing is marked.
    #[must_use]
    pub fn new(sample: RgbImage, known: GrayImage, origin: (i64, i64)) -> Option<Self> {
        if sample.dimensions() != known.dimensions() {
            return None;
        }
        let stats = Stats::of(&sample, &known)?;
        let pattern = if stats.variance < FLAT_VARIANCE {
            Pattern::Flat(stats.mean_color)
        } else if let Some((a, b)) = lattice(&sample, &known) {
            Pattern::Lattice {
                a,
                b,
                anchor: stats.anchor,
            }
        } else {
            // Until a model grows it, the sample's box mirrors itself, gaps
            // filled with the mean tone.
            let mut tile = sample.clone();
            for (pixel, mask) in tile.pixels_mut().zip(known.pixels()) {
                if mask.0[0] == 0 {
                    *pixel = Rgb(stats.mean_color);
                }
            }
            Pattern::Irregular {
                tile,
                offset: (0, 0),
            }
        };
        Some(Self {
            sample,
            known,
            origin,
            pattern,
        })
    }

    /// The canvas and mask (white = to be generated) a model should complete to
    /// grow this texture, or `None` when it repeats and needs no model.
    #[must_use]
    pub fn growth_request(&self) -> Option<(RgbImage, GrayImage)> {
        let Pattern::Irregular { tile, .. } = &self.pattern else {
            return None;
        };
        let (width, height) = self.sample.dimensions();
        let side = (width.max(height) * 2).clamp(GROWN_MIN, GROWN_MAX);
        let (dx, dy) = self.growth_offset(side);
        // Start from the mirrored sample so the model continues it.
        let canvas = RgbImage::from_fn(side, side, |x, y| {
            mirrored(tile, i64::from(x) + dx, i64::from(y) + dy)
        });
        let mask = GrayImage::from_fn(side, side, |x, y| {
            let (sx, sy) = (i64::from(x) + dx, i64::from(y) + dy);
            let painted = sx >= 0
                && sy >= 0
                && sx < i64::from(width)
                && sy < i64::from(height)
                && self.known.get_pixel(sx as u32, sy as u32).0[0] != 0;
            Luma([if painted { 0 } else { 255 }])
        });
        Some((canvas, mask))
    }

    /// Takes the model's completion of [`Texture::growth_request`].
    pub fn grow(&mut self, completed: RgbImage) {
        if completed.width() != completed.height() || completed.width() == 0 {
            return;
        }
        let offset = self.growth_offset(completed.width());
        if let Pattern::Irregular { .. } = self.pattern {
            self.pattern = Pattern::Irregular {
                tile: completed,
                offset,
            };
        }
    }

    fn growth_offset(&self, side: u32) -> (i64, i64) {
        let (width, height) = self.sample.dimensions();
        (
            (i64::from(width) - i64::from(side)) / 2,
            (i64::from(height) - i64::from(side)) / 2,
        )
    }

    /// The texture's color at page pixel (`x`, `y`).
    #[must_use]
    pub fn pixel(&self, x: i64, y: i64) -> [u8; 3] {
        let (sx, sy) = (x - self.origin.0, y - self.origin.1);
        match &self.pattern {
            Pattern::Flat(color) => *color,
            Pattern::Irregular { tile, offset } => mirrored(tile, sx - offset.0, sy - offset.1).0,
            Pattern::Lattice { a, b, anchor } => self.equivalent(sx, sy, *a, *b, *anchor),
        }
    }

    /// The painted pixel a whole number of periods away from (`x`, `y`).
    fn equivalent(&self, x: i64, y: i64, a: Vector, b: Vector, anchor: Vector) -> [u8; 3] {
        let determinant = a.0 * b.1 - a.1 * b.0;
        let (qx, qy) = (x as f64 - anchor.0, y as f64 - anchor.1);
        let s = (qx * b.1 - qy * b.0) / determinant;
        let t = (a.0 * qy - a.1 * qx) / determinant;
        let (s, t) = (s - s.round(), t - t.round());
        // Nearest cell around the anchor first, then further out for one that
        // was painted.
        for ring in 0_i32..=3 {
            for i in -ring..=ring {
                for j in -ring..=ring {
                    if i.abs().max(j.abs()) != ring {
                        continue;
                    }
                    let (u, v) = (s + f64::from(i), t + f64::from(j));
                    let px = (anchor.0 + u * a.0 + v * b.0).round();
                    let py = (anchor.1 + u * a.1 + v * b.1).round();
                    if px >= 0.0
                        && py >= 0.0
                        && px < f64::from(self.sample.width())
                        && py < f64::from(self.sample.height())
                        && self.known.get_pixel(px as u32, py as u32).0[0] != 0
                    {
                        return self.sample.get_pixel(px as u32, py as u32).0;
                    }
                }
            }
        }
        mirrored(&self.sample, x, y).0
    }

    /// An opaque image of the texture over the page rectangle at `origin`.
    #[must_use]
    pub fn render(&self, origin: (i64, i64), width: u32, height: u32) -> RgbaImage {
        RgbaImage::from_fn(width, height, |x, y| {
            let [r, g, b] = self.pixel(origin.0 + i64::from(x), origin.1 + i64::from(y));
            Rgba([r, g, b, 255])
        })
    }
}

/// `image` at any coordinate, reflected at its edges.
fn mirrored(image: &RgbImage, x: i64, y: i64) -> Rgb<u8> {
    let reflect = |value: i64, length: u32| {
        let length = i64::from(length);
        let value = value.rem_euclid(length * 2);
        (if value < length {
            value
        } else {
            length * 2 - 1 - value
        }) as u32
    };
    *image.get_pixel(reflect(x, image.width()), reflect(y, image.height()))
}

struct Stats {
    variance: f64,
    mean_color: [u8; 3],
    /// The painted pixel nearest the middle of the painted area.
    anchor: Vector,
}

impl Stats {
    fn of(sample: &RgbImage, known: &GrayImage) -> Option<Self> {
        let painted = || {
            known
                .enumerate_pixels()
                .filter(|(_, _, mask)| mask.0[0] != 0)
                .map(|(x, y, _)| (x, y))
        };
        let count = painted().count() as f64;
        if count == 0.0 {
            return None;
        }
        let mut color = [0.0; 3];
        let (mut sum, mut squares, mut cx, mut cy) = (0.0, 0.0, 0.0, 0.0);
        for (x, y) in painted() {
            let pixel = sample.get_pixel(x, y);
            for (total, value) in color.iter_mut().zip(pixel.0) {
                *total += f64::from(value);
            }
            let value = luma(pixel);
            sum += value;
            squares += value * value;
            cx += f64::from(x);
            cy += f64::from(y);
        }
        let (cx, cy) = (cx / count, cy / count);
        let distance = |(x, y): (u32, u32)| (f64::from(x) - cx).hypot(f64::from(y) - cy);
        let anchor = painted().min_by(|a, b| distance(*a).total_cmp(&distance(*b)))?;
        Some(Self {
            variance: squares / count - (sum / count).powi(2),
            mean_color: color.map(|total| (total / count).round() as u8),
            anchor: (f64::from(anchor.0), f64::from(anchor.1)),
        })
    }
}

fn luma(pixel: &Rgb<u8>) -> f64 {
    let [r, g, b] = pixel.0;
    0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b)
}

/// The two shortest independent shifts under which the painted pixels repeat.
fn lattice(sample: &RgbImage, known: &GrayImage) -> Option<(Vector, Vector)> {
    let width = sample.width().min(ANALYSIS_SIDE) as i64;
    let height = sample.height().min(ANALYSIS_SIDE) as i64;
    let left = (i64::from(sample.width()) - width) / 2;
    let top = (i64::from(sample.height()) - height) / 2;
    let mut values = vec![None; (width * height) as usize];
    for y in 0..height {
        for x in 0..width {
            let (px, py) = ((left + x) as u32, (top + y) as u32);
            if known.get_pixel(px, py).0[0] != 0 {
                values[(y * width + x) as usize] = Some(luma(sample.get_pixel(px, py)));
            }
        }
    }
    let count = values.iter().flatten().count();
    let mean = values.iter().flatten().sum::<f64>() / count.max(1) as f64;
    for value in values.iter_mut().flatten() {
        *value -= mean;
    }

    let reach_x = MAX_PERIOD.min(width / 2);
    let reach_y = MAX_PERIOD.min(height / 2);
    let correlation = |dx: i64, dy: i64| {
        let (mut product, mut first, mut second, mut pairs) = (0.0, 0.0, 0.0, 0usize);
        for y in (-dy).max(0)..height - dy.max(0) {
            for x in (-dx).max(0)..width - dx.max(0) {
                let a = values[(y * width + x) as usize];
                let b = values[((y + dy) * width + x + dx) as usize];
                if let (Some(a), Some(b)) = (a, b) {
                    product += a * b;
                    first += a * a;
                    second += b * b;
                    pairs += 1;
                }
            }
        }
        if pairs < 64 || first * second == 0.0 {
            0.0
        } else {
            product / (first * second).sqrt()
        }
    };

    // A shift and its opposite correlate the same, so half the plane is enough.
    let columns = reach_x * 2 + 1;
    let table: Vec<f64> = (0..=reach_y)
        .flat_map(|dy| (-reach_x..=reach_x).map(move |dx| (dx, dy)))
        .map(|(dx, dy)| correlation(dx, dy))
        .collect();
    let at = |dx: i64, dy: i64| {
        let (dx, dy) = if dy < 0 { (-dx, -dy) } else { (dx, dy) };
        (dx.abs() <= reach_x && dy <= reach_y)
            .then(|| table[(dy * columns + dx + reach_x) as usize])
    };

    let mut peaks = Vec::new();
    for dy in 0..=reach_y {
        for dx in -reach_x..=reach_x {
            if (dy == 0 && dx <= 0) || dx * dx + dy * dy < MIN_PERIOD * MIN_PERIOD {
                continue;
            }
            let Some(value) = at(dx, dy) else { continue };
            let is_peak = value >= MIN_CORRELATION
                && (-1..=1).all(|j| {
                    (-1..=1).all(|i| at(dx + i, dy + j).is_none_or(|other| other <= value))
                });
            if is_peak {
                peaks.push((dx, dy, value));
            }
        }
    }
    let best = peaks.iter().map(|peak| peak.2).fold(0.0, f64::max);
    peaks.retain(|peak| peak.2 >= best * 0.8);
    peaks.sort_by_key(|(dx, dy, _)| dx * dx + dy * dy);
    let &(ax, ay, _) = peaks.first()?;
    let &(bx, by, _) = peaks.iter().find(|(bx, by, _)| {
        let cross = (ax * by - ay * bx).abs() as f64;
        cross > 0.5 * ((ax * ax + ay * ay) as f64).sqrt() * ((bx * bx + by * by) as f64).sqrt()
    })?;

    // Sharpen each period: follow it to its furthest multiple inside the search
    // window and fit the peak there between pixels.
    let refine = |x: i64, y: i64| {
        let mut period = (x as f64, y as f64);
        for multiple in 1_i64.. {
            let (gx, gy) = (
                (period.0 * multiple as f64).round() as i64,
                (period.1 * multiple as f64).round() as i64,
            );
            if gx.abs() >= reach_x || gy.abs() >= reach_y {
                break;
            }
            let near = (-1..=1)
                .flat_map(|j| (-1..=1).map(move |i| (gx + i, gy + j)))
                .filter_map(|(x, y)| at(x, y).map(|value| (x, y, value)))
                .max_by(|a, b| a.2.total_cmp(&b.2));
            let Some((px, py, value)) = near else { break };
            if value < MIN_CORRELATION {
                break;
            }
            let offset = |before: Option<f64>, after: Option<f64>| match (before, after) {
                (Some(before), Some(after)) if before + after - 2.0 * value < -1e-9 => {
                    (0.5 * (before - after) / (before + after - 2.0 * value)).clamp(-0.5, 0.5)
                }
                _ => 0.0,
            };
            period = (
                (px as f64 + offset(at(px - 1, py), at(px + 1, py))) / multiple as f64,
                (py as f64 + offset(at(px, py - 1), at(px, py + 1))) / multiple as f64,
            );
        }
        period
    };
    Some((refine(ax, ay), refine(bx, by)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A dot screen turned 45 degrees with a period that is not a whole number.
    fn screentone(x: i64, y: i64) -> u8 {
        let period = 8.5;
        let angle = std::f64::consts::FRAC_PI_4;
        let u = x as f64 * angle.cos() + y as f64 * angle.sin();
        let v = y as f64 * angle.cos() - x as f64 * angle.sin();
        let wave =
            (std::f64::consts::TAU * u / period).cos() + (std::f64::consts::TAU * v / period).cos();
        if wave > 0.7 { 30 } else { 235 }
    }

    fn sampled(origin: (i64, i64), value: impl Fn(i64, i64) -> u8) -> (RgbImage, GrayImage) {
        let sample = RgbImage::from_fn(120, 100, |x, y| {
            Rgb([value(origin.0 + i64::from(x), origin.1 + i64::from(y)); 3])
        });
        // A round brush dab, not a full rectangle.
        let known = GrayImage::from_fn(120, 100, |x, y| {
            let inside = (f64::from(x) - 60.0).hypot(f64::from(y) - 50.0) < 46.0;
            Luma([if inside { 255 } else { 0 }])
        });
        (sample, known)
    }

    #[test]
    fn a_rotated_screentone_is_reproduced_in_phase_away_from_the_sample() {
        let (sample, known) = sampled((300, 200), screentone);
        let texture = Texture::new(sample, known, (300, 200)).unwrap();
        assert!(matches!(texture.pattern, Pattern::Lattice { .. }));
        assert!(texture.growth_request().is_none());
        let mut wrong = 0;
        let filled = texture.render((480, 260), 80, 60);
        for (x, y, pixel) in filled.enumerate_pixels() {
            let expected = screentone(480 + i64::from(x), 260 + i64::from(y));
            if pixel.0[0].abs_diff(expected) > 40 {
                wrong += 1;
            }
        }
        // Only pixels on a dot's edge may round the other way.
        assert!(wrong < 80 * 60 / 8, "{wrong} of {} pixels differ", 80 * 60);
    }

    #[test]
    fn a_flat_tone_fills_with_its_color() {
        let (sample, known) = sampled((0, 0), |_, _| 180);
        let texture = Texture::new(sample, known, (0, 0)).unwrap();
        assert_eq!(texture.pixel(-500, 900), [180; 3]);
    }

    #[test]
    fn noise_is_grown_by_a_model_around_the_painted_pixels() {
        let noise = |x: i64, y: i64| {
            let mut hash = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
                ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
            hash ^= hash >> 29;
            (hash.wrapping_mul(0xBF58_476D_1CE4_E5B9) >> 56) as u8
        };
        let (sample, known) = sampled((0, 0), noise);
        let mut texture = Texture::new(sample, known, (0, 0)).unwrap();
        let (canvas, mask) = texture.growth_request().expect("noise does not repeat");
        assert_eq!(canvas.dimensions(), mask.dimensions());
        // The painted middle is kept, the rest is generated.
        let middle = canvas.width() / 2;
        assert_eq!(mask.get_pixel(middle, middle).0[0], 0);
        assert_eq!(mask.get_pixel(0, 0).0[0], 255);
        texture.grow(RgbImage::from_pixel(
            canvas.width(),
            canvas.height(),
            Rgb([7; 3]),
        ));
        assert_eq!(texture.pixel(60, 50), [7; 3]);
    }

    #[test]
    fn an_empty_mask_has_no_texture() {
        let sample = RgbImage::new(8, 8);
        assert!(Texture::new(sample, GrayImage::new(8, 8), (0, 0)).is_none());
    }
}
