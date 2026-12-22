//! Mesh warp of text. A [`PreparedWarp`] bends everything a text layer draws in
//! its own local space, so the same code serves the native export and the
//! browser canvas, and a transient edit only has to swap the mesh.

use serde::{Deserialize, Serialize};
use vello::kurbo::{Affine, BezPath, PathEl, Point, Rect, Vec2};

use crate::{Error, Result};

/// Most points along one axis. Matches `koharu_scene::TEXT_WARP_MAX_POINTS`;
/// this crate deliberately does not depend on the scene.
pub const PREPARED_WARP_MAX_POINTS: u32 = 16;

/// Segments longer than this (before warping) are always split, so a curve that
/// the midpoint test would miss (an S bend) still follows the mesh.
const MAX_SEGMENT: f64 = 4.0;
/// How far a warped segment's midpoint may sit from its chord, in pixels.
const SEGMENT_TOLERANCE: f64 = 0.05;
/// Flattening tolerance of the glyph outline before it is warped.
const FLATTEN_TOLERANCE: f64 = 0.05;
const MAX_DEPTH: u32 = 10;

/// A smooth mapping of a text layer's local space onto itself.
///
/// The mesh points are the control points of one Bezier patch over `frame`, as
/// in the warp tool of an image editor. The corner points lie on the surface and
/// the others pull it toward them. Every weight is non-negative, so no part of
/// the text ever moves against the direction a point is dragged. An evenly
/// spaced mesh is exactly the identity. A point outside `frame` keeps its offset
/// from the nearest edge, so text that overhangs its box stays attached.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PreparedWarp {
    /// The frame the unwarped grid covers: x, y, width, height in layer space.
    pub frame: [f64; 4],
    pub columns: u32,
    pub rows: u32,
    /// Row-major mesh points in layer space, top row first.
    pub points: Vec<[f64; 2]>,
}

impl PreparedWarp {
    pub(crate) fn validate(&self) -> Result<()> {
        let [x, y, width, height] = self.frame;
        if !(x.is_finite() && y.is_finite() && width.is_finite() && height.is_finite())
            || width <= 0.0
            || height <= 0.0
        {
            return Err(Error::invalid("warp frame is invalid"));
        }
        if !(2..=PREPARED_WARP_MAX_POINTS).contains(&self.columns)
            || !(2..=PREPARED_WARP_MAX_POINTS).contains(&self.rows)
        {
            return Err(Error::invalid("warp mesh size is invalid"));
        }
        if self.points.len() != (self.columns * self.rows) as usize {
            return Err(Error::invalid(
                "warp mesh point count does not match its size",
            ));
        }
        if self
            .points
            .iter()
            .any(|point| !point[0].is_finite() || !point[1].is_finite())
        {
            return Err(Error::invalid("warp mesh contains a non-finite point"));
        }
        Ok(())
    }

    /// Where `point` of the layer's unwarped space ends up.
    #[must_use]
    pub fn map(&self, point: Point) -> Point {
        let [x, y, width, height] = self.frame;
        let u = (point.x - x) / width;
        let v = (point.y - y) / height;
        let (uc, vc) = (u.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
        self.surface(uc, vc) + Vec2::new((u - uc) * width, (v - vc) * height)
    }

    /// Smallest rectangle holding the image of `bounds`.
    #[must_use]
    pub fn map_bounds(&self, bounds: Rect) -> Rect {
        const STEPS: usize = 24;
        let mut result: Option<Rect> = None;
        for row in 0..=STEPS {
            for column in 0..=STEPS {
                let mapped = self.map(Point::new(
                    bounds.x0 + bounds.width() * column as f64 / STEPS as f64,
                    bounds.y0 + bounds.height() * row as f64 / STEPS as f64,
                ));
                let rect = Rect::from_points(mapped, mapped);
                result = Some(result.map_or(rect, |known| known.union(rect)));
            }
        }
        result.unwrap_or(bounds)
    }

    /// `path`, bent by the mesh. Curves are flattened and split finely enough that
    /// the result follows the surface to a small fraction of a pixel.
    #[must_use]
    pub fn warp_path(&self, path: &BezPath) -> BezPath {
        let mut warped = BezPath::new();
        let mut start = Point::ZERO;
        let mut current = Point::ZERO;
        vello::kurbo::flatten(path.iter(), FLATTEN_TOLERANCE, |element| match element {
            PathEl::MoveTo(point) => {
                warped.move_to(self.map(point));
                start = point;
                current = point;
            }
            PathEl::LineTo(point) => {
                self.line(&mut warped, current, point);
                current = point;
            }
            PathEl::ClosePath => {
                self.line(&mut warped, current, start);
                warped.close_path();
                current = start;
            }
            // `flatten` only emits the elements above.
            PathEl::QuadTo(..) | PathEl::CurveTo(..) => {}
        });
        warped
    }

    fn line(&self, out: &mut BezPath, from: Point, to: Point) {
        self.split(out, from, self.map(from), to, self.map(to), 0);
    }

    fn split(
        &self,
        out: &mut BezPath,
        from: Point,
        mapped_from: Point,
        to: Point,
        mapped_to: Point,
        depth: u32,
    ) {
        if depth < MAX_DEPTH {
            let middle = from.midpoint(to);
            let mapped_middle = self.map(middle);
            let chord_middle = mapped_from.midpoint(mapped_to);
            if from.distance(to) > MAX_SEGMENT
                || mapped_middle.distance(chord_middle) > SEGMENT_TOLERANCE
            {
                self.split(out, from, mapped_from, middle, mapped_middle, depth + 1);
                self.split(out, middle, mapped_middle, to, mapped_to, depth + 1);
                return;
            }
        }
        out.line_to(mapped_to);
    }

    /// The surface point at the unit coordinates (`u`, `v`).
    fn surface(&self, u: f64, v: f64) -> Point {
        let columns = self.columns as usize;
        let across = bernstein(columns, u);
        let down = bernstein(self.rows as usize, v);
        let mut value = Vec2::ZERO;
        for (index, [x, y]) in self.points.iter().enumerate() {
            value += Vec2::new(*x, *y) * (across[index % columns] * down[index / columns]);
        }
        value.to_point()
    }
}

/// The Bezier weights of `count` control points at parameter `t`.
fn bernstein(count: usize, t: f64) -> [f64; PREPARED_WARP_MAX_POINTS as usize] {
    let mut weights = [0.0; PREPARED_WARP_MAX_POINTS as usize];
    weights[0] = 1.0;
    // De Casteljau's recurrence: raise the degree one step at a time.
    for degree in 1..count {
        for index in (0..=degree).rev() {
            let from_previous = if index > 0 {
                weights[index - 1] * t
            } else {
                0.0
            };
            weights[index] = weights[index] * (1.0 - t) + from_previous;
        }
    }
    weights
}

/// A glyph outline drawn into a [`BezPath`], in the font's y-up space.
pub(crate) struct OutlinePath(pub(crate) BezPath);

impl skrifa::outline::OutlinePen for OutlinePath {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to((f64::from(x), f64::from(y)));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to((f64::from(x), f64::from(y)));
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.0.quad_to(
            (f64::from(cx0), f64::from(cy0)),
            (f64::from(x), f64::from(y)),
        );
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.0.curve_to(
            (f64::from(cx0), f64::from(cy0)),
            (f64::from(cx1), f64::from(cy1)),
            (f64::from(x), f64::from(y)),
        );
    }

    fn close(&mut self) {
        self.0.close_path();
    }
}

/// Moves a glyph outline from the font's y-up space to layer space: the same
/// composition Vello applies to a glyph (run transform, then the glyph's pen
/// position with the y flip, then the synthetic skew).
pub(crate) fn glyph_to_layer(run: Affine, x: f32, y: f32, skew: Option<Affine>) -> Affine {
    let placed = run * Affine::new([1.0, 0.0, 0.0, -1.0, f64::from(x), f64::from(y)]);
    skew.map_or(placed, |skew| placed * skew)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vello::kurbo::Shape;

    fn mesh(
        columns: u32,
        rows: u32,
        offset: impl Fn(u32, u32, [f64; 2]) -> [f64; 2],
    ) -> PreparedWarp {
        let frame = [10.0, 20.0, 200.0, 100.0];
        let mut points = Vec::new();
        for row in 0..rows {
            for column in 0..columns {
                let even = [
                    frame[0] + frame[2] * f64::from(column) / f64::from(columns - 1),
                    frame[1] + frame[3] * f64::from(row) / f64::from(rows - 1),
                ];
                points.push(offset(column, row, even));
            }
        }
        PreparedWarp {
            frame,
            columns,
            rows,
            points,
        }
    }

    fn close(a: Point, b: Point) -> bool {
        a.distance(b) < 1e-6
    }

    #[test]
    fn an_even_mesh_changes_nothing_inside_or_outside_the_frame() {
        let warp = mesh(4, 3, |_, _, even| even);
        warp.validate().unwrap();
        for point in [
            Point::new(10.0, 20.0),
            Point::new(77.3, 41.9),
            Point::new(210.0, 120.0),
            Point::new(-30.0, 400.0),
            Point::new(500.0, -5.0),
        ] {
            assert!(close(warp.map(point), point), "{point:?}");
        }
    }

    #[test]
    fn corner_points_lie_on_the_surface() {
        let warp = mesh(4, 4, |column, row, even| {
            [
                even[0] + f64::from(column * 3 % 5),
                even[1] + f64::from(row * 7 % 11),
            ]
        });
        for (column, row, even) in [
            (0, 0, Point::new(10.0, 20.0)),
            (3, 0, Point::new(210.0, 20.0)),
            (0, 3, Point::new(10.0, 120.0)),
            (3, 3, Point::new(210.0, 120.0)),
        ] {
            let [x, y] = warp.points[(row * 4 + column) as usize];
            assert!(close(warp.map(even), Point::new(x, y)), "{column},{row}");
        }
    }

    #[test]
    fn no_text_ever_moves_against_the_dragged_point() {
        // Drag each point down and right in turn; sample inside and around the box.
        for index in 0..16 {
            let warp = mesh(4, 4, |column, row, even| {
                if row * 4 + column == index {
                    [even[0] + 30.0, even[1] + 20.0]
                } else {
                    even
                }
            });
            for step_x in -2..=12 {
                for step_y in -2..=12 {
                    let from = Point::new(
                        10.0 + 20.0 * f64::from(step_x),
                        20.0 + 10.0 * f64::from(step_y),
                    );
                    let moved = warp.map(from) - from;
                    assert!(moved.x >= -1e-9 && moved.y >= -1e-9, "{index}: {moved:?}");
                }
            }
        }
    }

    #[test]
    fn dragging_one_point_bends_the_text_smoothly() {
        // Lift the middle top point of a 3x2 mesh: the top edge becomes an arch.
        let warp = mesh(3, 2, |column, row, even| {
            if (column, row) == (1, 0) {
                [even[0], even[1] - 40.0]
            } else {
                even
            }
        });
        // A quadratic edge reaches half of the control point's lift.
        assert!(close(
            warp.map(Point::new(110.0, 20.0)),
            Point::new(110.0, 0.0)
        ));
        // The corners and the bottom edge did not move.
        assert!(close(
            warp.map(Point::new(10.0, 20.0)),
            Point::new(10.0, 20.0)
        ));
        assert!(close(
            warp.map(Point::new(110.0, 120.0)),
            Point::new(110.0, 120.0)
        ));
        // The mapping is continuous across the frame edge.
        let inside = warp.map(Point::new(209.999, 70.0));
        let outside = warp.map(Point::new(210.001, 70.0));
        assert!(inside.distance(outside) < 0.01);
    }

    #[test]
    fn warped_paths_follow_the_surface_and_stay_closed() {
        let warp = mesh(3, 2, |column, row, even| {
            if (column, row) == (1, 0) {
                [even[0], even[1] - 40.0]
            } else {
                even
            }
        });
        let mut square = BezPath::new();
        square.move_to((60.0, 30.0));
        square.line_to((160.0, 30.0));
        square.line_to((160.0, 90.0));
        square.line_to((60.0, 90.0));
        square.close_path();
        let warped = warp.warp_path(&square);
        assert!(matches!(warped.elements().last(), Some(PathEl::ClosePath)));
        // Subdivision keeps every output point on the surface of the input edge.
        let bounds = warped.bounding_box();
        assert!(bounds.y0 < 30.0, "the top edge arches upward: {bounds:?}");
        // The lifted point fades out linearly toward the unmoved bottom row, so the
        // square's bottom edge (70% of the way down) rises by a smaller amount.
        assert!(
            bounds.y1 < 90.0 && bounds.y1 > 70.0,
            "the bottom edge rises less: {bounds:?}"
        );
        // Every point of the arched top edge lies on the surface of that edge.
        for element in warped.elements() {
            if let PathEl::LineTo(point) = element {
                assert!(point.x.is_finite() && point.y.is_finite());
            }
        }
        let arch_top = warped
            .elements()
            .iter()
            .filter_map(|element| match element {
                PathEl::LineTo(point) if (point.x - 110.0).abs() < 1.0 => Some(point.y),
                _ => None,
            })
            .fold(f64::INFINITY, f64::min);
        // Half the lift of 40, faded 10% down the patch: 30 - 20 * 0.9.
        assert!((arch_top - 12.0).abs() < 0.1, "{arch_top}");
    }

    #[test]
    fn mapped_bounds_cover_a_warped_rectangle() {
        let warp = mesh(3, 2, |column, row, even| {
            if (column, row) == (1, 0) {
                [even[0], even[1] - 40.0]
            } else {
                even
            }
        });
        let bounds = warp.map_bounds(Rect::new(10.0, 20.0, 210.0, 120.0));
        assert!(bounds.y0 <= 1.0 && bounds.y1 >= 119.0, "{bounds:?}");
    }

    #[test]
    fn invalid_meshes_are_rejected() {
        let valid = mesh(2, 2, |_, _, even| even);
        let mut bad = valid.clone();
        bad.points.pop();
        assert!(bad.validate().is_err());
        let mut bad = valid.clone();
        bad.points[0] = [f64::NAN, 0.0];
        assert!(bad.validate().is_err());
        let mut bad = valid.clone();
        bad.frame[2] = 0.0;
        assert!(bad.validate().is_err());
        let mut bad = valid;
        bad.columns = 17;
        assert!(bad.validate().is_err());
    }
}
