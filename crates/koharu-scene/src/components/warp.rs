use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{Error, Result};

/// Typography extension holding a text layer's warp mesh, encoded by
/// [`TextWarp::encode`]. Absent means the text is not warped.
pub const TEXT_WARP_EXTENSION: &str = "dev.koharu.text.warp";

/// Fewest and most mesh points along one axis. Two is a plain frame; sixteen is
/// far more than a hand can drag and keeps one layer's mesh tiny.
pub const TEXT_WARP_MIN_POINTS: u8 = 2;
pub const TEXT_WARP_MAX_POINTS: u8 = 16;

/// How far a mesh point may sit outside the frame, in frame sizes. Bounds the
/// extent a layer can reach; a hand-dragged curve stays well inside it.
const MAX_OFFSET: f32 = 8.0;

/// A grid of points that bends one text layer's frame and the text inside it.
///
/// Points are row-major (`columns` per row, top row first) and live in the
/// frame's unit square: `(0, 0)` is the frame's top-left corner and `(1, 1)` the
/// bottom-right, before the frame's rotation. A mesh whose points sit on the even
/// grid is the identity. Normalizing to the frame keeps the shape when the frame
/// is resized or the text is refitted, and keeps the stored value independent of
/// the page.
///
/// The warp only reshapes the layer's own glyphs and border; the page image and
/// every other layer are never touched.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct TextWarp {
    pub columns: u8,
    pub rows: u8,
    pub points: Vec<[f32; 2]>,
}

impl TextWarp {
    /// The flat mesh of the given size.
    pub fn identity(columns: u8, rows: u8) -> Result<Self> {
        let warp = Self {
            columns,
            rows,
            points: Vec::new(),
        };
        warp.check_size()?;
        let points = (0..rows)
            .flat_map(|row| (0..columns).map(move |column| (column, row)))
            .map(|(column, row)| {
                [
                    f32::from(column) / f32::from(columns - 1),
                    f32::from(row) / f32::from(rows - 1),
                ]
            })
            .collect();
        Ok(Self { points, ..warp })
    }

    /// The mesh point at `column`, `row`.
    #[must_use]
    pub fn point(&self, column: u8, row: u8) -> Option<[f32; 2]> {
        (column < self.columns && row < self.rows)
            .then(|| {
                self.points
                    .get(usize::from(row) * usize::from(self.columns) + usize::from(column))
            })
            .flatten()
            .copied()
    }

    /// Whether every point sits on the even grid, so the mesh changes nothing.
    #[must_use]
    pub fn is_identity(&self) -> bool {
        Self::identity(self.columns, self.rows).is_ok_and(|flat| {
            flat.points.len() == self.points.len()
                && flat.points.iter().zip(&self.points).all(|(flat, point)| {
                    (flat[0] - point[0]).abs() < 1e-4 && (flat[1] - point[1]).abs() < 1e-4
                })
        })
    }

    pub fn validate(&self) -> Result<()> {
        self.check_size()?;
        if self.points.len() != usize::from(self.columns) * usize::from(self.rows) {
            return Err(Error::invalid(
                "warp mesh point count does not match its size",
            ));
        }
        if self.points.iter().any(|point| {
            point
                .iter()
                .any(|value| !value.is_finite() || value.abs() > MAX_OFFSET)
        }) {
            return Err(Error::invalid(
                "warp mesh points must be finite and near the frame",
            ));
        }
        Ok(())
    }

    fn check_size(&self) -> Result<()> {
        let range = TEXT_WARP_MIN_POINTS..=TEXT_WARP_MAX_POINTS;
        if range.contains(&self.columns) && range.contains(&self.rows) {
            Ok(())
        } else {
            Err(Error::invalid(
                "warp mesh must have 2 to 16 points per axis",
            ))
        }
    }

    /// The extension value: `<columns>x<rows>:<x>,<y>;<x>,<y>;…`.
    #[must_use]
    pub fn encode(&self) -> String {
        let points = self
            .points
            .iter()
            .map(|[x, y]| format!("{x},{y}"))
            .collect::<Vec<_>>()
            .join(";");
        format!("{}x{}:{points}", self.columns, self.rows)
    }

    /// Reads an extension value, or `None` when it is malformed or invalid, so a
    /// damaged value shows the text unwarped instead of failing the layer.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        let (size, points) = value.split_once(':')?;
        let (columns, rows) = size.split_once('x')?;
        let points = points
            .split(';')
            .map(|point| {
                let (x, y) = point.split_once(',')?;
                Some([x.parse().ok()?, y.parse().ok()?])
            })
            .collect::<Option<Vec<[f32; 2]>>>()?;
        let warp = Self {
            columns: columns.parse().ok()?,
            rows: rows.parse().ok()?,
            points,
        };
        warp.validate().ok()?;
        Some(warp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_mesh_is_flat_and_round_trips() {
        let flat = TextWarp::identity(4, 3).unwrap();
        assert_eq!(flat.points.len(), 12);
        assert_eq!(flat.point(0, 0), Some([0.0, 0.0]));
        assert_eq!(flat.point(3, 2), Some([1.0, 1.0]));
        assert_eq!(flat.point(4, 0), None);
        assert!(flat.is_identity());
        assert_eq!(TextWarp::parse(&flat.encode()), Some(flat));
    }

    #[test]
    fn a_dragged_point_is_no_longer_identity_and_round_trips() {
        let mut warp = TextWarp::identity(4, 4).unwrap();
        warp.points[5] = [0.31, 0.2];
        assert!(!warp.is_identity());
        assert_eq!(TextWarp::parse(&warp.encode()), Some(warp));
    }

    #[test]
    fn malformed_values_are_rejected() {
        for value in [
            "",
            "4x4",
            "4x4:",
            "1x4:0,0;1,0;0,1;1,1",
            "17x2:0,0",
            "2x2:0,0;1,0;0,1",
            "2x2:0,0;1,0;0,1;1,x",
            "2x2:0,0;1,0;0,1;1,NaN",
            "2x2:0,0;1,0;0,1;99,1",
        ] {
            assert_eq!(TextWarp::parse(value), None, "{value:?}");
        }
    }
}
