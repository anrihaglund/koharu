//! Crop preprocessing, box decoding, and the reading order.
//!
//! Upstream:
//! https://github.com/muscgab/manga-ocr-charspot/blob/e2b0f7fa6d76e6b02e5d48156fe5992fba986410/manga_ocr_charspot/core.py

use anyhow::Result;
use fast_image_resize::{FilterType, ResizeAlg};
use image::RgbImage;

use super::config::Decode;

/// Pillow's bicubic filter.
const RESIZE: ResizeAlg = ResizeAlg::Convolution(FilterType::CatmullRom);
/// The side of a grid cell in pixels, and in the cells upstream counts the
/// budget in.
const CELL: u32 = 16;
const BUDGET_CELL: f64 = 14.0;

/// A crop resized to at most the budget's cells and padded with its border's
/// median colour to a multiple of the cell, as `[3, height, width]`.
pub(super) struct Input {
    pub(super) pixels: Vec<u8>,
    pub(super) width: u32,
    pub(super) height: u32,
}

/// The scale and grid rows and columns for a crop.
fn pad_grid(height: u32, width: u32, budget: u64) -> (f64, u32, u32) {
    let (height, width) = (f64::from(height), f64::from(width));
    let cells =
        |scale: f64| (height * scale / BUDGET_CELL).ceil() * (width * scale / BUDGET_CELL).ceil();
    let (mut low, mut high) = (1e-4, 1000.0);
    for _ in 0..60 {
        let middle = (low + high) / 2.0;
        if cells(middle) <= budget as f64 {
            low = middle;
        } else {
            high = middle;
        }
    }
    (
        low * f64::from(CELL) / BUDGET_CELL,
        (height * low / BUDGET_CELL).ceil() as u32,
        (width * low / BUDGET_CELL).ceil() as u32,
    )
}

pub(super) fn preprocess(image: &RgbImage, budget: u64) -> Result<Input> {
    let (scale, rows, columns) = pad_grid(image.height(), image.width(), budget);
    let fit = |side: u32, cells: u32| {
        ((f64::from(side) * scale).round_ties_even() as u32).clamp(1, cells * CELL)
    };
    let (resized_width, resized_height) = (fit(image.width(), columns), fit(image.height(), rows));
    // Upstream resizes with Pillow, whose fixed-point rounding differs from
    // this resizer's in a few values, by at most two levels.
    let resized = crate::image::resize(image, resized_width, resized_height, RESIZE)?;

    let border: Vec<[u8; 3]> = (0..resized_width)
        .map(|x| resized.get_pixel(x, 0).0)
        .chain((0..resized_width).map(|x| resized.get_pixel(x, resized_height - 1).0))
        .chain((0..resized_height).map(|y| resized.get_pixel(0, y).0))
        .chain((0..resized_height).map(|y| resized.get_pixel(resized_width - 1, y).0))
        .collect();
    let fill: [u8; 3] = std::array::from_fn(|channel| {
        let mut values: Vec<u8> = border.iter().map(|pixel| pixel[channel]).collect();
        values.sort_unstable();
        let middle = values.len() / 2;
        // An even count, so NumPy's median is the mean of the middle two.
        ((u16::from(values[middle - 1]) + u16::from(values[middle])) / 2) as u8
    });

    let (width, height) = (columns * CELL, rows * CELL);
    let mut pixels = Vec::with_capacity((3 * width * height) as usize);
    for (channel, &fill) in fill.iter().enumerate() {
        for y in 0..height {
            for x in 0..width {
                pixels.push(if x < resized_width && y < resized_height {
                    resized.get_pixel(x, y)[channel]
                } else {
                    fill
                });
            }
        }
    }
    Ok(Input {
        pixels,
        width,
        height,
    })
}

/// The characters found in a crop.
#[derive(Debug, Default)]
pub(super) struct Characters {
    /// `[x0, y0, x1, y1]` in the input's pixels.
    pub(super) boxes: Vec<[f32; 4]>,
    /// Each box's centre and size in units of the median box.
    pub(super) geometry: Vec<[f32; 4]>,
}

fn sigmoid(value: f32) -> f32 {
    1.0 / (1.0 + (-value).exp())
}

/// The boxes of the cells above the heat threshold, after non-maximum
/// suppression and without ruby. `heat` and `ruby` are logits of
/// `rows * columns` cells; `boxes` is four such planes.
pub(super) fn detect(
    heat: &[f32],
    boxes: &[f32],
    ruby: &[f32],
    columns: usize,
    config: &Decode,
) -> Characters {
    let cells = heat.len();
    let scores: Vec<f32> = heat.iter().map(|&value| sigmoid(value)).collect();
    let mut found: Vec<usize> = (0..cells)
        .filter(|&cell| scores[cell] > config.heat_threshold)
        .collect();
    if found.len() > config.max_candidates {
        found.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
        found.truncate(config.max_candidates);
    }
    let stride = config.stride as f32;
    let candidates: Vec<[f32; 4]> = found
        .iter()
        .map(|&cell| {
            let (row, column) = ((cell / columns) as f32, (cell % columns) as f32);
            let at = |plane: usize| boxes[plane * cells + cell];
            let (cx, cy) = ((column + at(0)) * stride, (row + at(1)) * stride);
            let (w, h) = (at(2).exp() * stride, at(3).exp() * stride);
            [cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0]
        })
        .collect();
    let candidate_scores: Vec<f32> = found.iter().map(|&cell| scores[cell]).collect();
    let kept: Vec<[f32; 4]> = suppress(&candidates, &candidate_scores, config)
        .into_iter()
        .filter(|&index| sigmoid(ruby[found[index]]) < config.ruby_threshold)
        .map(|index| candidates[index])
        .collect();
    if kept.is_empty() {
        return Characters::default();
    }
    let mut sizes: Vec<f32> = kept
        .iter()
        .map(|b| (b[2] - b[0]).max(b[3] - b[1]))
        .collect();
    sizes.sort_by(f32::total_cmp);
    let unit = sizes[(sizes.len() - 1) / 2];
    let geometry = kept
        .iter()
        .map(|b| {
            [
                (b[0] + b[2]) / 2.0 / unit,
                (b[1] + b[3]) / 2.0 / unit,
                (b[2] - b[0]).max(1.0) / unit,
                (b[3] - b[1]).max(1.0) / unit,
            ]
        })
        .collect();
    Characters {
        boxes: kept,
        geometry,
    }
}

/// Non-maximum suppression by overlap and by one box's centre lying well
/// inside another; the kept indices, best first.
fn suppress(boxes: &[[f32; 4]], scores: &[f32], config: &Decode) -> Vec<usize> {
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
    let area = |b: [f32; 4]| (b[2] - b[0]).max(0.0) * (b[3] - b[1]).max(0.0);
    let half = config.nms_centre_inside / 2.0;
    let mut alive = vec![true; order.len()];
    let mut kept = Vec::new();
    for i in 0..order.len() {
        if !alive[i] {
            continue;
        }
        let a = boxes[order[i]];
        kept.push(order[i]);
        for j in i..order.len() {
            let b = boxes[order[j]];
            let overlap = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0)
                * (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
            let iou = overlap / (area(a) + area(b) - overlap + 1e-6);
            let inside = ((b[0] + b[2]) / 2.0 - (a[0] + a[2]) / 2.0).abs() <= (a[2] - a[0]) * half
                && ((b[1] + b[3]) / 2.0 - (a[1] + a[3]) / 2.0).abs() <= (a[3] - a[1]) * half;
            if iou >= config.nms_iou || inside {
                alive[j] = false;
            }
        }
    }
    kept
}

/// The likeliest reading order of `n` boxes: `pair` is `n * n` scores of a box
/// following another, `start` and `end` of reading it first and last. A greedy
/// chain is returned when it takes every maximum, and otherwise the better of
/// it and a beam search of `width`.
pub(super) fn best_chain(pair: &[f32], start: &[f32], end: &[f32], width: usize) -> Vec<usize> {
    let n = start.len();
    if n <= 1 {
        return (0..n).collect();
    }
    let greedy = greedy_chain(pair, start, end);

    // Each row's log-probability of the next box, the last column ending.
    let rows: Vec<Vec<f64>> = (0..n)
        .map(|i| {
            let mut row: Vec<f64> = pair[i * n..(i + 1) * n].iter().map(|&v| v.into()).collect();
            row[i] = -1e4;
            row.push(end[i].into());
            log_softmax(row)
        })
        .collect();
    let first = log_softmax(start.iter().map(|&v| v.into()).collect());
    let total = |order: &[usize]| {
        first[order[0]]
            + order.windows(2).map(|w| rows[w[0]][w[1]]).sum::<f64>()
            + rows[order[n - 1]][n]
    };
    let greedy_score = total(&greedy);
    let maximum = |row: &[f64]| row.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if greedy_score >= maximum(&first) + rows.iter().map(|row| maximum(row)).sum::<f64>() - 1e-6 {
        return greedy;
    }

    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| first[b].total_cmp(&first[a]));
    let mut beam: Vec<(f64, Vec<usize>, Vec<bool>)> = order
        .into_iter()
        .take(width)
        .map(|i| {
            let mut used = vec![false; n];
            used[i] = true;
            (first[i], vec![i], used)
        })
        .collect();
    for _ in 1..n {
        let mut next: Vec<(f64, usize, usize)> = beam
            .iter()
            .enumerate()
            .flat_map(|(parent, (score, path, used))| {
                let last = path[path.len() - 1];
                let rows = &rows;
                (0..n)
                    .filter(|&j| !used[j])
                    .map(move |j| (score + rows[last][j], parent, j))
            })
            .collect();
        next.sort_by(|a, b| b.0.total_cmp(&a.0));
        next.truncate(width);
        beam = next
            .into_iter()
            .map(|(score, parent, j)| {
                let (_, mut path, mut used) = beam[parent].clone();
                path.push(j);
                used[j] = true;
                (score, path, used)
            })
            .collect();
    }
    let best = beam
        .into_iter()
        .map(|(score, path, _)| (score + rows[path[n - 1]][n], path))
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, path)| path)
        .unwrap_or_default();
    if total(&best) > greedy_score + 1e-9 {
        best
    } else {
        greedy
    }
}

fn log_softmax(mut row: Vec<f64>) -> Vec<f64> {
    let maximum = row.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let sum = row.iter().map(|v| (v - maximum).exp()).sum::<f64>().ln();
    for value in &mut row {
        *value -= maximum + sum;
    }
    row
}

/// The chain that takes the best next box each time, restarting at the best
/// unread start when ending is likelier.
fn greedy_chain(pair: &[f32], start: &[f32], end: &[f32]) -> Vec<usize> {
    let n = start.len();
    let best = |values: &mut dyn Iterator<Item = (usize, f32)>| {
        values
            .reduce(|a, b| if b.1 > a.1 { b } else { a })
            .expect("a box is left to read")
    };
    let mut used = vec![false; n];
    let mut current = best(&mut start.iter().copied().enumerate()).0;
    let mut order = vec![current];
    used[current] = true;
    while order.len() < n {
        let (mut next, score) = best(
            &mut (0..n)
                .filter(|&j| !used[j])
                .map(|j| (j, pair[current * n + j])),
        );
        if end[current] > score {
            next = best(&mut (0..n).filter(|&j| !used[j]).map(|j| (j, start[j]))).0;
        }
        order.push(next);
        used[next] = true;
        current = next;
    }
    order
}

#[cfg(test)]
mod tests {
    use super::{best_chain, pad_grid};

    #[test]
    fn a_grid_keeps_the_aspect_within_the_budget() {
        let (_, rows, columns) = pad_grid(200, 100, 256);
        assert_eq!((rows, columns), (22, 11));
    }

    #[test]
    fn the_order_follows_the_likeliest_chain_from_the_likeliest_start() {
        // 2 is read first, then 0, then 1.
        #[rustfmt::skip]
        let pair = [
            0.0, 5.0, 0.0,
            0.0, 0.0, 0.0,
            5.0, 0.0, 0.0,
        ];
        let order = best_chain(&pair, &[0.0, 0.0, 9.0], &[0.0, 9.0, 0.0], 64);
        assert_eq!(order, [2, 0, 1]);
    }
}
