use glam::{DAffine3, DVec3};

/// A ray with a unit direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ray {
    pub origin: DVec3,
    pub dir: DVec3,
}

impl Ray {
    pub fn new(origin: DVec3, dir: DVec3) -> Self {
        Ray { origin, dir: dir.normalize_or(DVec3::NEG_Z) }
    }

    pub fn at(&self, t: f64) -> DVec3 {
        self.origin + self.dir * t
    }

    /// Distance along the ray to the plane, `None` when parallel. May be negative.
    pub fn plane(&self, point: DVec3, normal: DVec3) -> Option<f64> {
        let d = self.dir.dot(normal);
        (d.abs() > 1e-12 * normal.length()).then(|| (point - self.origin).dot(normal) / d)
    }

    /// Parameter along the infinite line `point + s * axis` closest to this ray (`axis` need not be
    /// unit; `s` is in units of `axis`). `None` when the ray and the line are nearly parallel, where
    /// the answer is numerically meaningless and the caller has to use another constraint.
    pub fn closest_on_axis(&self, point: DVec3, axis: DVec3) -> Option<f64> {
        let len = axis.length();
        if len == 0.0 {
            return None;
        }
        let a = axis / len;
        let w = self.origin - point;
        let b = self.dir.dot(a);
        let denom = 1.0 - b * b;
        if denom < 1e-6 {
            return None;
        }
        Some((a.dot(w) - b * self.dir.dot(w)) / denom / len)
    }

    /// Two-sided ray/triangle test: distance along the ray and barycentric (u, v) of corners b, c.
    pub fn triangle(&self, a: DVec3, b: DVec3, c: DVec3) -> Option<(f64, f64, f64)> {
        let (e1, e2) = (b - a, c - a);
        let p = self.dir.cross(e2);
        let det = e1.dot(p);
        if det.abs() < 1e-14 * e1.length() * e2.length() {
            return None;
        }
        let t = self.origin - a;
        let u = t.dot(p) / det;
        let q = t.cross(e1);
        let v = self.dir.dot(q) / det;
        const EPS: f64 = 1e-12;
        if u < -EPS || v < -EPS || u + v > 1.0 + EPS {
            return None;
        }
        let dist = e2.dot(q) / det;
        (dist >= 0.0).then_some((dist, u, v))
    }

    /// The same line in another space. The direction is renormalised, so distances must be measured
    /// again in the original space.
    #[must_use]
    pub fn transformed(&self, m: &DAffine3) -> Ray {
        Ray::new(m.transform_point3(self.origin), m.transform_vector3(self.dir))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axis_closest_approach() {
        let r = Ray::new(DVec3::new(3.0, 5.0, 10.0), DVec3::NEG_Z);
        assert!((r.closest_on_axis(DVec3::ZERO, DVec3::X).unwrap() - 3.0).abs() < 1e-12);
        assert!((r.closest_on_axis(DVec3::ZERO, DVec3::X * 2.0).unwrap() - 1.5).abs() < 1e-12);
        assert_eq!(r.closest_on_axis(DVec3::ZERO, DVec3::Z), None);
    }

    #[test]
    fn small_triangles_are_hit() {
        let s = 1e-4;
        let r = Ray::new(DVec3::new(0.2 * s, 0.2 * s, 1.0), DVec3::NEG_Z);
        let (d, u, v) = r.triangle(DVec3::ZERO, DVec3::X * s, DVec3::Y * s).unwrap();
        assert!((d - 1.0).abs() < 1e-12 && (u - 0.2).abs() < 1e-9 && (v - 0.2).abs() < 1e-9);
        assert!(r.triangle(DVec3::X * s, DVec3::X * 2.0 * s, DVec3::ONE * s).is_none());
    }
}
