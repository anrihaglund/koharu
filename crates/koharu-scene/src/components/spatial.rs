use revision::revisioned;
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{
    Error, Result,
    component::{Component, ValidationContext},
};

use super::Origin;

#[revisioned(revision = 1)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Serialize, Deserialize, Type)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[revisioned(revision = 1)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct Geometry {
    pub origin: Origin,
    pub points: Vec<Point>,
}

impl Geometry {
    /// The rectangle this box covers along axes turned by `angle_degrees`, set
    /// upright around the same center. `None` when there is no area to measure.
    #[must_use]
    pub fn upright(&self, angle_degrees: f64) -> Option<Self> {
        let (sin, cos) = angle_degrees.to_radians().sin_cos();
        let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
        let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for point in &self.points {
            let x = point.x * cos + point.y * sin;
            let y = point.y * cos - point.x * sin;
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
        let (width, height) = (max_x - min_x, max_y - min_y);
        let (x, y) = ((min_x + max_x) * 0.5, (min_y + max_y) * 0.5);
        let (center_x, center_y) = (x * cos - y * sin, x * sin + y * cos);
        (width > 0.0 && height > 0.0 && center_x.is_finite() && center_y.is_finite()).then(|| {
            Self::rectangle(
                center_x - width * 0.5,
                center_y - height * 0.5,
                width,
                height,
            )
        })
    }

    #[must_use]
    pub fn rectangle(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            origin: Origin::User,
            points: vec![
                Point { x, y },
                Point { x: x + width, y },
                Point {
                    x: x + width,
                    y: y + height,
                },
                Point { x, y: y + height },
            ],
        }
    }
}

impl Component for Geometry {
    const KIND: &'static str = "dev.koharu.geometry";

    fn validate(&self, _context: &ValidationContext<'_>) -> Result<()> {
        self.origin.validate()?;
        if (3..=1_000_000).contains(&self.points.len())
            && self
                .points
                .iter()
                .all(|point| point.x.is_finite() && point.y.is_finite())
        {
            Ok(())
        } else {
            Err(Error::invalid(
                "geometry must contain finite polygon points",
            ))
        }
    }

    fn origin(&self) -> Option<&Origin> {
        Some(&self.origin)
    }

    fn set_origin(&mut self, origin: Origin) -> bool {
        self.origin = origin;
        true
    }
}

#[revisioned(revision = 1)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct Visibility {
    pub origin: Origin,
    pub visible: bool,
    pub opacity: f32,
}

impl Component for Visibility {
    const KIND: &'static str = "dev.koharu.visibility";

    fn validate(&self, _context: &ValidationContext<'_>) -> Result<()> {
        self.origin.validate()?;
        if self.opacity.is_finite() && (0.0..=1.0).contains(&self.opacity) {
            Ok(())
        } else {
            Err(Error::invalid(
                "opacity must be finite and between zero and one",
            ))
        }
    }

    fn origin(&self) -> Option<&Origin> {
        Some(&self.origin)
    }

    fn set_origin(&mut self, origin: Origin) -> bool {
        self.origin = origin;
        true
    }
}

#[cfg(test)]
mod upright_tests {
    use super::*;

    #[test]
    fn a_turned_box_stands_up_around_its_own_center() {
        // A 40 by 20 box centered on (100, 50), turned a quarter.
        let turned = Geometry {
            origin: Origin::User,
            points: [(110.0, 30.0), (110.0, 70.0), (90.0, 70.0), (90.0, 30.0)]
                .map(|(x, y)| Point { x, y })
                .to_vec(),
        };
        let upright = turned.upright(90.0).unwrap();
        let expected = Geometry::rectangle(80.0, 40.0, 40.0, 20.0);
        for (actual, expected) in upright.points.iter().zip(&expected.points) {
            assert!((actual.x - expected.x).abs() < 1e-9, "{upright:?}");
            assert!((actual.y - expected.y).abs() < 1e-9, "{upright:?}");
        }
    }
}
