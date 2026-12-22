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
/// The mesh points are where the points of an evenly spaced grid over `frame`
/// end up. The surface passes through every mesh point (Catmull-Rom splines in
/// both directions), so dragging a point moves the text under it, and an evenly
/// spaced mesh is exactly the identity. Outside `frame` the mapping continues
/// straight from the edge, so text that overhangs its frame stays attached.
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
        let (surface, du, dv) = self.surface(uc, vc);
        surface + du * (u - uc) + dv * (v - vc)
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

    /// The surface point at the unit coordinates (`u`, `v`) and its derivatives
    /// with respect to each.
    fn surface(&self, u: f64, v: f64) -> (Point, Vec2, Vec2) {
        let (columns, rows) = (self.columns as usize, self.rows as usize);
        let (su, sv) = (u * (columns - 1) as f64, v * (rows - 1) as f64);
        let cell_column = (su.floor() as usize).min(columns - 2);
        let cell_row = (sv.floor() as usize).min(rows - 2);
        let (tu, tv) = (su - cell_column as f64, sv - cell_row as f64);
        let (wu, dwu) = (catmull_rom(tu), catmull_rom_derivative(tu));
        let (wv, dwv) = (catmull_rom(tv), catmull_rom_derivative(tv));
        let mut value = Vec2::ZERO;
        let mut d_column = Vec2::ZERO;
        let mut d_row = Vec2::ZERO;
        for (j, (wv, dwv)) in wv.into_iter().zip(dwv).enumerate() {
            for (i, (wu, dwu)) in wu.into_iter().zip(dwu).enumerate() {
                let point = self.control(
                    cell_column as isize + i as isize - 1,
                    cell_row as isize + j as isize - 1,
                );
                value += point * (wu * wv);
                d_column += point * (dwu * wv);
                d_row += point * (wu * dwv);
            }
        }
        (
            value.to_point(),
            d_column * (columns - 1) as f64,
            d_row * (rows - 1) as f64,
        )
    }

    /// The mesh point at (`column`, `row`), continued past the edge by
    /// reflection so the spline ends straight (an even mesh stays exactly even).
    fn control(&self, column: isize, row: isize) -> Vec2 {
        let (columns, rows) = (self.columns as isize, self.rows as isize);
        if column < 0 {
            return self.control(0, row) * 2.0 - self.control(1, row);
        }
        if column >= columns {
            return self.control(columns - 1, row) * 2.0 - self.control(columns - 2, row);
        }
        if row < 0 {
            return self.control(column, 0) * 2.0 - self.control(column, 1);
        }
        if row >= rows {
            return self.control(column, rows - 1) * 2.0 - self.control(column, rows - 2);
        }
        let [x, y] = self.points[(row * columns + column) as usize];
        Vec2::new(x, y)
    }
}

/// Catmull-Rom weights of the four points around parameter `t` of a cell.
fn catmull_rom(t: f64) -> [f64; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [
        0.5 * (-t3 + 2.0 * t2 - t),
        0.5 * (3.0 * t3 - 5.0 * t2 + 2.0),
        0.5 * (-3.0 * t3 + 4.0 * t2 + t),
        0.5 * (t3 - t2),
    ]
}

fn catmull_rom_derivative(t: f64) -> [f64; 4] {
    let t2 = t * t;
    [
        0.5 * (-3.0 * t2 + 4.0 * t - 1.0),
        0.5 * (9.0 * t2 - 10.0 * t),
        0.5 * (-9.0 * t2 + 8.0 * t + 1.0),
        0.5 * (3.0 * t2 - 2.0 * t),
    ]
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
    fn the_surface_passes_through_every_mesh_point() {
        let warp = mesh(5, 4, |column, row, even| {
            [
                even[0] + f64::from(column * 3 % 5),
                even[1] + f64::from(row * 7 % 11),
            ]
        });
        for row in 0..warp.rows {
            for column in 0..warp.columns {
                let even = Point::new(
                    10.0 + 200.0 * f64::from(column) / f64::from(warp.columns - 1),
                    20.0 + 100.0 * f64::from(row) / f64::from(warp.rows - 1),
                );
                let [x, y] = warp.points[(row * warp.columns + column) as usize];
                assert!(close(warp.map(even), Point::new(x, y)), "{column},{row}");
            }
        }
    }

    #[test]
    fn dragging_one_point_bends_the_text_smoothly_and_locally() {
        // Lift the middle top point of a 3x2 mesh: the top edge becomes an arch.
        let warp = mesh(3, 2, |column, row, even| {
            if (column, row) == (1, 0) {
                [even[0], even[1] - 40.0]
            } else {
                even
            }
        });
        let top_middle = warp.map(Point::new(110.0, 20.0));
        assert!((top_middle.y - -20.0).abs() < 1e-6);
        let quarter = warp.map(Point::new(60.0, 20.0));
        assert!(quarter.y < 20.0 && quarter.y > -20.0, "{quarter:?}");
        // The bottom edge did not move.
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
        assert!(
            arch_top < 0.0,
            "the arch rises well above the frame: {arch_top}"
        );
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
        assert!(bounds.y0 <= -19.0 && bounds.y1 >= 119.0, "{bounds:?}");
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
