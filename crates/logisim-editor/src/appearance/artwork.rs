//! Shape outlines and picking share the same sampled paths.
use crate::{RectF, Vec2F};
use logisim_core::{Artwork, Geometry, Point};
pub fn vector(p: Point) -> Vec2F {
    Vec2F::new(p.x as f32, p.y as f32)
}
pub fn outline(g: &Geometry) -> (Vec<Vec2F>, bool) {
    match g {
        Geometry::Poly { points, closed } => {
            (points.iter().copied().map(vector).collect(), *closed)
        }
        Geometry::Curve { a, control, b } => {
            let (a, c, b) = (vector(*a), vector(*control), vector(*b));
            (
                (0..=48)
                    .map(|i| {
                        let t = i as f32 / 48.0;
                        a * (1.0 - t).powi(2) + c * 2.0 * t * (1.0 - t) + b * t * t
                    })
                    .collect(),
                false,
            )
        }
        Geometry::Ellipse { a, b } => {
            let a = vector(*a);
            let b = vector(*b);
            let center = (a + b) * 0.5;
            let radii = (b - a).abs() * 0.5;
            (
                (0..64)
                    .map(|i| {
                        let t = i as f32 * std::f32::consts::TAU / 64.0;
                        center + Vec2F::new(t.cos(), t.sin()) * radii
                    })
                    .collect(),
                true,
            )
        }
        Geometry::Rect { a, b, radius } => {
            let a = vector(*a);
            let b = vector(*b);
            let min = a.min(b);
            let max = a.max(b);
            let r = (*radius as f32)
                .min((max.x - min.x) * 0.5)
                .min((max.y - min.y) * 0.5);
            let mut points = vec![];
            for (i, center) in [
                Vec2F::new(max.x - r, min.y + r),
                Vec2F::new(max.x - r, max.y - r),
                Vec2F::new(min.x + r, max.y - r),
                Vec2F::new(min.x + r, min.y + r),
            ]
            .into_iter()
            .enumerate()
            {
                for j in 0..=8 {
                    let t = (i as f32 - 1.0 + j as f32 / 8.0) * std::f32::consts::FRAC_PI_2;
                    points.push(center + Vec2F::new(t.cos(), t.sin()) * r);
                }
            }
            points.dedup();
            (points, true)
        }
        Geometry::Text { .. } => (vec![], false),
    }
}
pub fn hit(art: &Artwork, at: Vec2F, tolerance: f32) -> bool {
    if matches!(art.geometry, Geometry::Text { .. }) {
        let (a, b) = art.geometry.bounds();
        return RectF::from_points(vector(a).to_point(), vector(b).to_point())
            .expand(tolerance)
            .contains(at.to_point());
    }
    let (points, closed) = outline(&art.geometry);
    let mut inside = false;
    for i in 0..points.len() {
        let a = points[i];
        let b = points[(i + 1) % points.len()];
        if closed || i + 1 < points.len() {
            let t = ((at - a).dot(b - a) / (b - a).length_sq().max(0.0001)).clamp(0.0, 1.0);
            if (at - (a + (b - a) * t)).length() <= tolerance + f32::from(art.paint.width) * 0.5 {
                return true;
            }
        }
        if (a.y > at.y) != (b.y > at.y) && at.x < (b.x - a.x) * (at.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
    }
    art.paint.fill.is_some() && inside
}
