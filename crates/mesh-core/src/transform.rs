use glam::{DAffine3, DMat3, DQuat, DVec3, EulerRot};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    pub const ALL: [Axis; 3] = [Axis::X, Axis::Y, Axis::Z];

    pub const fn vec(self) -> DVec3 {
        match self {
            Axis::X => DVec3::X,
            Axis::Y => DVec3::Y,
            Axis::Z => DVec3::Z,
        }
    }

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn label(self) -> &'static str {
        match self {
            Axis::X => "X",
            Axis::Y => "Y",
            Axis::Z => "Z",
        }
    }
}

/// The local placement of a node as editable channels.
///
/// `matrix = T(translation) * T(pivot) * R * H * S * T(-pivot)`, where `R = Rz * Ry * Rx` (the X
/// angle is applied first) and `H` is the unit upper-triangular shear. Shear is kept because
/// reparenting under a rotated, non-uniformly scaled parent produces it; dropping it would move the
/// object.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    pub translation: DVec3,
    /// Radians about X, Y and Z.
    pub rotation: DVec3,
    pub scale: DVec3,
    /// xy, xz, yz.
    #[serde(default)]
    pub shear: DVec3,
    /// In local space.
    #[serde(default)]
    pub pivot: DVec3,
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Transform =
        Transform { translation: DVec3::ZERO, rotation: DVec3::ZERO, scale: DVec3::ONE, shear: DVec3::ZERO, pivot: DVec3::ZERO };

    pub fn from_translation(t: DVec3) -> Self {
        Transform { translation: t, ..Self::IDENTITY }
    }

    pub fn rotation_quat(&self) -> DQuat {
        DQuat::from_euler(EulerRot::ZYX, self.rotation.z, self.rotation.y, self.rotation.x)
    }

    pub fn linear(&self) -> DMat3 {
        let h = DMat3::from_cols(DVec3::X, DVec3::new(self.shear.x, 1.0, 0.0), DVec3::new(self.shear.y, self.shear.z, 1.0));
        // An exact identity when there is no rotation, so untouched placements stay bit-exact.
        let r = if self.rotation == DVec3::ZERO { DMat3::IDENTITY } else { DMat3::from_quat(self.rotation_quat()) };
        r * h * DMat3::from_diagonal(self.scale)
    }

    pub fn to_affine(&self) -> DAffine3 {
        let linear = self.linear();
        let mut translation = self.translation;
        if self.pivot != DVec3::ZERO {
            translation += self.pivot - linear * self.pivot;
        }
        DAffine3 { matrix3: linear, translation }
    }

    /// Channels that reproduce `m` with the given pivot. Works for reflections (one negative scale)
    /// and shear. `None` when `m` is singular or not finite.
    pub fn from_affine(m: &DAffine3, pivot: DVec3) -> Option<Self> {
        let (linear, translation) = (m.matrix3, m.translation);
        let det = linear.determinant();
        if !m.is_finite() || det == 0.0 {
            return None;
        }
        // Gram-Schmidt: linear = Q * (upper triangular), the triangular part being H * S.
        let (a, b, c) = (linear.x_axis, linear.y_axis, linear.z_axis);
        let mut sx = a.length();
        let mut q0 = a / sx;
        let r01 = q0.dot(b);
        let b1 = b - q0 * r01;
        let sy = b1.length();
        let q1 = b1 / sy;
        let r02 = q0.dot(c);
        let r12 = q1.dot(c);
        let c1 = c - q0 * r02 - q1 * r12;
        let sz = c1.length();
        let q2 = c1 / sz;
        if !(sx > 0.0 && sy > 0.0 && sz > 0.0) {
            return None;
        }
        let (mut r01, mut r02) = (r01, r02);
        if det < 0.0 {
            // Reflections are carried by a negative X scale.
            q0 = -q0;
            sx = -sx;
            r01 = -r01;
            r02 = -r02;
        }
        let q = DMat3::from_cols(q0, q1, q2);
        let (z, y, x) = q.to_euler(EulerRot::ZYX);
        let clean = |v: f64, scale: f64| if v.abs() < 1e-12 * scale.abs() { 0.0 } else { v };
        let mut out = Transform {
            translation: DVec3::ZERO,
            rotation: DVec3::new(clean(x, 1.0), clean(y, 1.0), clean(z, 1.0)),
            scale: DVec3::new(sx, sy, sz),
            shear: DVec3::new(clean(r01 / sy, 1.0), clean(r02 / sz, 1.0), clean(r12 / sz, 1.0)),
            pivot,
        };
        out.translation = if pivot == DVec3::ZERO { translation } else { translation - pivot + out.linear() * pivot };
        Some(out)
    }

    /// The same placement expressed about another local pivot.
    #[must_use]
    pub fn with_pivot(self, pivot: DVec3) -> Self {
        let linear = self.linear();
        let offset = |p: DVec3| p - linear * p;
        Transform { translation: self.translation + offset(self.pivot) - offset(pivot), pivot, ..self }
    }

    pub fn is_finite(&self) -> bool {
        self.translation.is_finite()
            && self.rotation.is_finite()
            && self.scale.is_finite()
            && self.shear.is_finite()
            && self.pivot.is_finite()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: &DAffine3, b: &DAffine3) -> bool {
        a.abs_diff_eq(*b, 1e-9)
    }

    #[test]
    fn channels_round_trip_with_pivot_shear_and_reflection() {
        for scale in [DVec3::new(1.0, 2.0, 0.5), DVec3::new(-1.0, 2.0, 3.0), DVec3::new(-1.0, -2.0, -3.0)] {
            let t = Transform {
                translation: DVec3::new(0.1, -2.0, 30.0),
                rotation: DVec3::new(0.3, -0.7, 1.9),
                scale,
                shear: DVec3::new(0.2, -0.4, 0.1),
                pivot: DVec3::new(0.5, 0.25, -1.0),
            };
            let m = t.to_affine();
            let back = Transform::from_affine(&m, t.pivot).unwrap();
            assert!(close(&back.to_affine(), &m), "{scale}");
            assert_eq!(back.pivot, t.pivot);
        }
    }

    #[test]
    fn rotated_nonuniform_parents_keep_their_shear() {
        let parent = Transform { rotation: DVec3::new(0.0, 0.0, 0.6), scale: DVec3::new(3.0, 1.0, 1.0), ..Transform::IDENTITY };
        let child = Transform { rotation: DVec3::new(0.4, 0.2, 0.9), ..Transform::from_translation(DVec3::ONE) };
        let world = parent.to_affine() * child.to_affine();
        let t = Transform::from_affine(&world, DVec3::ZERO).unwrap();
        assert!(t.shear.length() > 0.1);
        assert!(close(&t.to_affine(), &world));
    }

    #[test]
    fn moving_the_pivot_does_not_move_the_object() {
        let t = Transform {
            rotation: DVec3::new(0.1, 0.2, 0.3),
            scale: DVec3::new(2.0, 1.0, 1.0),
            ..Transform::from_translation(DVec3::X)
        };
        let moved = t.with_pivot(DVec3::new(4.0, 5.0, 6.0));
        assert!(close(&moved.to_affine(), &t.to_affine()));
        // The pivot is the fixed point of rotation and scale.
        let p = moved.to_affine().transform_point3(moved.pivot);
        assert!((p - (moved.translation + moved.pivot)).length() < 1e-12);
    }

    #[test]
    fn plain_translation_is_bit_exact_and_singular_is_rejected() {
        let m = DAffine3::from_translation(DVec3::new(-0.06, 0.0, 0.0));
        assert_eq!(Transform::from_affine(&m, DVec3::ZERO).unwrap().to_affine(), m);
        assert!(Transform::from_affine(&DAffine3::from_scale(DVec3::new(1.0, 0.0, 1.0)), DVec3::ZERO).is_none());
    }

    #[test]
    fn x_angle_is_applied_first() {
        let t = Transform {
            rotation: DVec3::new(std::f64::consts::FRAC_PI_2, 0.0, std::f64::consts::FRAC_PI_2),
            ..Transform::IDENTITY
        };
        let v = t.linear() * DVec3::Y; // X turns Y into Z, and Z leaves it alone.
        assert!((v - DVec3::Z).length() < 1e-12);
    }
}
