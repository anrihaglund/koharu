use crate::{Error, Result};

/// Typography extension holding the brush strokes erased from one text layer,
/// encoded by [`TextErasure::encode`]. Absent means nothing is erased.
pub const TEXT_ERASE_EXTENSION: &str = "dev.koharu.text.erase";

/// The longest value a typography extension may hold.
const MAX_ENCODED_BYTES: usize = 64 * 1024;

/// How far, in page pixels, a stored stroke may stray from the painted one.
const TOLERANCE: f32 = 0.5;

/// One round-capped eraser stroke.
#[derive(Clone, Debug, PartialEq)]
pub struct EraseStroke {
    /// Brings erased text back instead of erasing it.
    pub restore: bool,
    /// Brush diameter in page pixels.
    pub diameter: f32,
    /// Page pixels from the center of the text frame, along the frame's own
    /// (unrotated) axes, so the holes move and turn with the text box.
    pub points: Vec<[f32; 2]>,
}

/// What the eraser has removed from a text layer's glyphs and border, and the
/// brush has put back. Strokes apply in order. The page image and every other
/// layer are never touched.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextErasure {
    pub strokes: Vec<EraseStroke>,
}

impl TextErasure {
    /// Adds a stroke, dropping the points that do not change its shape. Returns
    /// whether it was kept: restoring where nothing was ever erased is not.
    pub fn push(&mut self, stroke: EraseStroke) -> Result<bool> {
        if !stroke.is_valid() {
            return Err(Error::invalid("eraser stroke is invalid"));
        }
        if stroke.restore && self.strokes.is_empty() {
            return Ok(false);
        }
        self.strokes.push(EraseStroke {
            restore: stroke.restore,
            diameter: stroke.diameter,
            points: simplify(&stroke.points),
        });
        if self.encode().len() > MAX_ENCODED_BYTES {
            self.strokes.pop();
            return Err(Error::invalid(
                "this text box holds too many eraser strokes; reset it to start over",
            ));
        }
        Ok(true)
    }

    /// The extension value: `<diameter>:<x>,<y>;<x>,<y>|<diameter>:…`, with a
    /// `+` before the diameter of a restoring stroke.
    #[must_use]
    pub fn encode(&self) -> String {
        self.strokes
            .iter()
            .map(|stroke| {
                let points = stroke
                    .points
                    .iter()
                    .map(|&[x, y]| format!("{},{}", tenth(x), tenth(y)))
                    .collect::<Vec<_>>()
                    .join(";");
                let sign = if stroke.restore { "+" } else { "" };
                format!("{sign}{}:{points}", tenth(stroke.diameter))
            })
            .collect::<Vec<_>>()
            .join("|")
    }

    /// Reads an extension value, or `None` when it is malformed, so a damaged
    /// value shows the whole text instead of failing the layer.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        let strokes = value
            .split('|')
            .map(|stroke| {
                let (diameter, points) = stroke.split_once(':')?;
                let restore = diameter.starts_with('+');
                let points = points
                    .split(';')
                    .map(|point| {
                        let (x, y) = point.split_once(',')?;
                        Some([x.parse().ok()?, y.parse().ok()?])
                    })
                    .collect::<Option<Vec<[f32; 2]>>>()?;
                let stroke = EraseStroke {
                    restore,
                    diameter: diameter.parse().ok()?,
                    points,
                };
                stroke.is_valid().then_some(stroke)
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self { strokes })
    }
}

impl EraseStroke {
    fn is_valid(&self) -> bool {
        self.diameter.is_finite()
            && self.diameter >= 0.1
            && !self.points.is_empty()
            && self.points.iter().flatten().all(|value| value.is_finite())
    }
}

fn tenth(value: f32) -> f32 {
    (value * 10.0).round() / 10.0
}

/// Ramer-Douglas-Peucker: keeps the points farther than [`TOLERANCE`] from the
/// line joining the kept points around them.
fn simplify(points: &[[f32; 2]]) -> Vec<[f32; 2]> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut spans = vec![(0, points.len() - 1)];
    while let Some((first, last)) = spans.pop() {
        let farthest = (first + 1..last)
            .map(|index| (index, distance(points[index], points[first], points[last])))
            .max_by(|left, right| left.1.total_cmp(&right.1));
        if let Some((index, distance)) = farthest
            && distance > TOLERANCE
        {
            keep[index] = true;
            spans.extend([(first, index), (index, last)]);
        }
    }
    points
        .iter()
        .zip(keep)
        .filter_map(|(point, keep)| keep.then_some(*point))
        .collect()
}

/// The distance from `point` to the segment from `start` to `end`.
fn distance(point: [f32; 2], start: [f32; 2], end: [f32; 2]) -> f32 {
    let (dx, dy) = (end[0] - start[0], end[1] - start[1]);
    let length = dx * dx + dy * dy;
    let along = if length > 0.0 {
        (((point[0] - start[0]) * dx + (point[1] - start[1]) * dy) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (point[0] - start[0] - along * dx).hypot(point[1] - start[1] - along * dy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strokes_round_trip_without_redundant_points() {
        let mut erasure = TextErasure::default();
        erasure
            .push(EraseStroke {
                restore: false,
                diameter: 12.0,
                points: vec![[-10.0, 0.0], [0.0, 0.0], [10.0, 0.0], [10.0, 5.25]],
            })
            .unwrap();
        erasure
            .push(EraseStroke {
                restore: true,
                diameter: 4.0,
                points: vec![[1.0, 2.0]],
            })
            .unwrap();
        assert_eq!(erasure.encode(), "12:-10,0;10,0;10,5.3|+4:1,2");
        assert_eq!(TextErasure::parse(&erasure.encode()).unwrap(), {
            let mut rounded = erasure.clone();
            rounded.strokes[0].points[2][1] = 5.3;
            rounded
        });
    }

    #[test]
    fn restoring_untouched_text_stores_nothing() {
        let mut erasure = TextErasure::default();
        let restore = EraseStroke {
            restore: true,
            diameter: 4.0,
            points: vec![[1.0, 2.0]],
        };
        assert!(!erasure.push(restore).unwrap());
        assert!(erasure.strokes.is_empty());
    }

    #[test]
    fn a_stroke_that_returns_on_itself_keeps_its_far_end() {
        assert_eq!(
            simplify(&[[0.0, 0.0], [20.0, 0.0], [0.0, 0.0]]),
            [[0.0, 0.0], [20.0, 0.0], [0.0, 0.0]]
        );
    }

    #[test]
    fn malformed_values_are_rejected() {
        for value in ["", "4", "4:", "0:1,1", "4:1", "4:1,x", "4:1,NaN", "4:1,1|"] {
            assert_eq!(TextErasure::parse(value), None, "{value:?}");
        }
    }
}
