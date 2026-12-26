use mesh_core::{Aabb, DAffine3, DMat4, DQuat, DVec2, DVec3, DVec4, Ray};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Projection {
    /// Vertical field of view, radians.
    Perspective { fov_y: f64 },
    /// Visible world height, metres.
    Orthographic { height: f64 },
}

/// The standard views. Decides the grid plane as well.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewPreset {
    Perspective,
    /// Looking down -Y, X to the right, -Z up.
    Top,
    /// Looking down -Z, X to the right.
    Front,
    /// Looking down -X, -Z to the right.
    Side,
}

impl ViewPreset {
    pub const ALL: [ViewPreset; 4] = [ViewPreset::Perspective, ViewPreset::Top, ViewPreset::Front, ViewPreset::Side];

    pub const fn label(self) -> &'static str {
        match self {
            ViewPreset::Perspective => "Perspective",
            ViewPreset::Top => "Top",
            ViewPreset::Front => "Front",
            ViewPreset::Side => "Side",
        }
    }

    /// The two in-plane axes of the grid, U then V.
    pub const fn grid_axes(self) -> (DVec3, DVec3) {
        match self {
            ViewPreset::Perspective | ViewPreset::Top => (DVec3::X, DVec3::Z),
            ViewPreset::Front => (DVec3::X, DVec3::Y),
            ViewPreset::Side => (DVec3::Z, DVec3::Y),
        }
    }
}

/// A camera orbiting a focus point. Its local axes are X right, Y up, looking down -Z.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Camera {
    pub preset: ViewPreset,
    pub focus: DVec3,
    pub rotation: DQuat,
    /// Eye to focus, metres.
    pub distance: f64,
    pub projection: Projection,
    /// Tumbling does nothing. On by default for the orthographic presets.
    pub lock_rotation: bool,
}

const MIN_DISTANCE: f64 = 1e-5;
const MAX_DISTANCE: f64 = 1e6;

impl Camera {
    pub fn new(preset: ViewPreset) -> Self {
        let quarter = std::f64::consts::FRAC_PI_2;
        let rotation = match preset {
            ViewPreset::Perspective => DQuat::from_rotation_y(0.7) * DQuat::from_rotation_x(-0.5),
            ViewPreset::Top => DQuat::from_rotation_x(-quarter),
            ViewPreset::Front => DQuat::IDENTITY,
            ViewPreset::Side => DQuat::from_rotation_y(quarter),
        };
        let perspective = preset == ViewPreset::Perspective;
        Camera {
            preset,
            focus: DVec3::ZERO,
            rotation,
            distance: 0.3,
            projection: if perspective {
                Projection::Perspective { fov_y: 40f64.to_radians() }
            } else {
                Projection::Orthographic { height: 0.2 }
            },
            lock_rotation: !perspective,
        }
    }

    pub fn eye(&self) -> DVec3 {
        self.focus + self.rotation * DVec3::Z * self.distance
    }
    pub fn forward(&self) -> DVec3 {
        self.rotation * DVec3::NEG_Z
    }
    pub fn right(&self) -> DVec3 {
        self.rotation * DVec3::X
    }
    pub fn up(&self) -> DVec3 {
        self.rotation * DVec3::Y
    }

    /// World height visible at the focus point.
    pub fn height_at_focus(&self) -> f64 {
        match self.projection {
            Projection::Perspective { fov_y } => 2.0 * self.distance * (fov_y * 0.5).tan(),
            Projection::Orthographic { height } => height,
        }
    }

    /// Camera space to clip space with reversed depth (near is 1, far is 0). The perspective far
    /// plane is at infinity.
    pub fn projection_matrix(&self, aspect: f64) -> DMat4 {
        match self.projection {
            Projection::Perspective { fov_y } => {
                let f = 1.0 / (fov_y * 0.5).tan();
                let near = self.near();
                DMat4::from_cols(
                    DVec4::new(f / aspect, 0.0, 0.0, 0.0),
                    DVec4::new(0.0, f, 0.0, 0.0),
                    DVec4::new(0.0, 0.0, 0.0, -1.0),
                    DVec4::new(0.0, 0.0, near, 0.0),
                )
            }
            Projection::Orthographic { height } => {
                // Symmetric around the eye, so moving the eye never clips anything.
                let r = height * 1000.0;
                DMat4::from_cols(
                    DVec4::new(2.0 / (height * aspect), 0.0, 0.0, 0.0),
                    DVec4::new(0.0, 2.0 / height, 0.0, 0.0),
                    DVec4::new(0.0, 0.0, 0.5 / r, 0.0),
                    DVec4::new(0.0, 0.0, 0.5, 1.0),
                )
            }
        }
    }

    pub fn near(&self) -> f64 {
        self.distance * 1e-3
    }

    /// Camera-relative world (origin at the eye) to camera axes.
    pub fn rotation_to_view(&self) -> DMat4 {
        DMat4::from_quat(self.rotation.inverse())
    }

    /// Orbits: `delta` is the drag in points.
    pub fn tumble(&mut self, delta: DVec2) {
        if self.lock_rotation {
            return;
        }
        const RADIANS_PER_POINT: f64 = 0.008;
        let yaw = DQuat::from_rotation_y(-delta.x * RADIANS_PER_POINT);
        let pitch = DQuat::from_rotation_x(-delta.y * RADIANS_PER_POINT);
        self.rotation = (yaw * self.rotation * pitch).normalize();
    }

    /// Slides so that the focus plane follows the pointer.
    pub fn track(&mut self, delta: DVec2, view_height_points: f64) {
        let per_point = self.height_at_focus() / view_height_points.max(1.0);
        self.focus += (self.right() * -delta.x + self.up() * delta.y) * per_point;
    }

    /// `factor` below 1 moves closer.
    pub fn dolly(&mut self, factor: f64) {
        if !(factor.is_finite() && factor > 0.0) {
            return;
        }
        let old = self.distance;
        self.distance = (old * factor).clamp(MIN_DISTANCE, MAX_DISTANCE);
        if let Projection::Orthographic { height } = &mut self.projection {
            *height *= self.distance / old;
        }
    }

    /// Fits a world box, keeping the direction. A single point is centred without zooming, an empty
    /// or infinite box does nothing.
    pub fn frame(&mut self, bounds: &Aabb, aspect: f64) {
        if bounds.is_empty() || !(bounds.min.is_finite() && bounds.max.is_finite()) {
            return;
        }
        self.focus = bounds.center();
        if bounds.radius() < 1e-9 {
            return;
        }
        let radius = (bounds.radius() * 1.15).max(1e-4);
        let narrow = aspect.min(1.0);
        match &mut self.projection {
            Projection::Perspective { fov_y } => {
                let half = ((*fov_y * 0.5).tan() * narrow).atan();
                self.distance = (radius / half.sin()).clamp(MIN_DISTANCE, MAX_DISTANCE);
            }
            Projection::Orthographic { height } => {
                *height = 2.0 * radius / narrow;
                self.distance = (radius * 3.0).clamp(MIN_DISTANCE, MAX_DISTANCE);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Projected {
    /// Points from the top-left corner of the pane.
    pub pos: DVec2,
    /// Distance in front of the eye along the view direction.
    pub depth: f64,
}

/// A camera looking into a pane of a given size. All conversions between screen and world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub camera: Camera,
    /// Logical points.
    pub size: DVec2,
    pub pixels_per_point: f64,
}

impl View {
    pub fn new(camera: Camera, size: DVec2, pixels_per_point: f64) -> Self {
        View { camera, size: size.max(DVec2::ONE), pixels_per_point }
    }

    pub fn aspect(&self) -> f64 {
        self.size.x / self.size.y
    }

    /// Camera-relative world to clip space.
    pub fn clip_from_relative(&self) -> DMat4 {
        self.camera.projection_matrix(self.aspect()) * self.camera.rotation_to_view()
    }

    /// Local space of `world` to clip space, with the eye subtracted in `f64`.
    pub fn clip_from_local(&self, world: &DAffine3) -> DMat4 {
        let mut m = *world;
        m.translation -= self.camera.eye();
        self.clip_from_relative() * DMat4::from(m)
    }

    /// `None` for points behind the eye of a perspective camera.
    pub fn project(&self, world: DVec3) -> Option<Projected> {
        self.projector().project(world)
    }

    /// The same as [`View::project`] for many points: the camera is evaluated once.
    pub(crate) fn projector(&self) -> Projector {
        let c = &self.camera;
        let (scale, near) = match c.projection {
            Projection::Perspective { fov_y } => (self.size.y * 0.5 / (fov_y * 0.5).tan(), Some(c.near())),
            Projection::Orthographic { height } => (self.size.y / height, None),
        };
        Projector { eye: c.eye(), right: c.right(), up: c.up(), forward: c.forward(), centre: self.size * 0.5, scale, near }
    }

    /// Unit direction from a world point to the viewer.
    pub(crate) fn toward_viewer(&self, world: DVec3) -> DVec3 {
        match self.camera.projection {
            Projection::Perspective { .. } => (self.camera.eye() - world).normalize_or(-self.camera.forward()),
            Projection::Orthographic { .. } => -self.camera.forward(),
        }
    }

    /// The ray under a screen point. For an orthographic camera it starts far behind the eye.
    pub fn ray(&self, pos: DVec2) -> Ray {
        let ndc = DVec2::new(pos.x / self.size.x * 2.0 - 1.0, 1.0 - pos.y / self.size.y * 2.0);
        let c = &self.camera;
        match c.projection {
            Projection::Perspective { fov_y } => {
                let t = (fov_y * 0.5).tan();
                let dir = c.forward() + c.right() * (ndc.x * t * self.aspect()) + c.up() * (ndc.y * t);
                Ray::new(c.eye(), dir)
            }
            Projection::Orthographic { height } => {
                let offset = c.right() * (ndc.x * height * 0.5 * self.aspect()) + c.up() * (ndc.y * height * 0.5);
                Ray::new(c.eye() + offset - c.forward() * (height * 1000.0), c.forward())
            }
        }
    }

    /// World length covered by one point at the depth of `world`. Manipulators use it to keep a
    /// constant size on screen.
    pub fn units_per_point(&self, world: DVec3) -> f64 {
        let height = match self.camera.projection {
            Projection::Perspective { fov_y } => {
                let depth = (world - self.camera.eye()).dot(self.camera.forward()).max(self.camera.near());
                2.0 * depth * (fov_y * 0.5).tan()
            }
            Projection::Orthographic { height } => height,
        };
        height / self.size.y
    }

    /// The camera after dollying by `factor` while the focus-plane point under `cursor` stays under
    /// it.
    #[must_use]
    pub fn zoomed_at(&self, factor: f64, cursor: DVec2) -> Camera {
        let on_plane = |v: &View| {
            let r = v.ray(cursor);
            r.plane(v.camera.focus, v.camera.forward()).map(|t| r.at(t))
        };
        let mut next = *self;
        next.camera.dolly(factor);
        if let (Some(before), Some(after)) = (on_plane(self), on_plane(&next)) {
            next.camera.focus += before - after;
        }
        next.camera
    }
}

/// A view with its camera axes evaluated.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Projector {
    pub eye: DVec3,
    right: DVec3,
    up: DVec3,
    pub forward: DVec3,
    centre: DVec2,
    /// Points per metre: at depth 1 in perspective, everywhere in a parallel view.
    scale: f64,
    /// Near distance of a perspective camera, `None` for a parallel view.
    pub near: Option<f64>,
}

/// A segment on screen, cut at the near plane.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ScreenSegment {
    pub a: Projected,
    pub b: Projected,
    world: [DVec3; 2],
    perspective: bool,
}

impl ScreenSegment {
    /// The world point and depth that show at the fraction `s` of the way on screen. Halfway on
    /// screen is not halfway along the edge in perspective.
    pub fn at(&self, s: f64) -> (DVec3, f64) {
        let (za, zb) = (self.a.depth, self.b.depth);
        let t = if self.perspective { s * za / (zb + s * (za - zb)) } else { s };
        (self.world[0].lerp(self.world[1], t), za + (zb - za) * t)
    }

    /// Fraction and distance of the point nearest to `pos`.
    pub fn nearest(&self, pos: DVec2) -> (f64, f64) {
        let d = self.b.pos - self.a.pos;
        let l = d.length_squared();
        let s = if l > 0.0 { ((pos - self.a.pos).dot(d) / l).clamp(0.0, 1.0) } else { 0.0 };
        (s, (self.a.pos + d * s).distance(pos))
    }
}

impl Projector {
    pub fn depth(&self, world: DVec3) -> f64 {
        (world - self.eye).dot(self.forward)
    }

    pub fn project(&self, world: DVec3) -> Option<Projected> {
        let rel = world - self.eye;
        let depth = rel.dot(self.forward);
        let scale = match self.near {
            Some(near) if depth < near => return None,
            Some(_) => self.scale / depth,
            None => self.scale,
        };
        Some(Projected { pos: self.centre + DVec2::new(rel.dot(self.right), -rel.dot(self.up)) * scale, depth })
    }

    /// `None` when all of it is behind the eye.
    pub fn segment(&self, a: DVec3, b: DVec3) -> Option<ScreenSegment> {
        let mut world = [a, b];
        if let Some(near) = self.near {
            let (da, db) = (self.depth(a), self.depth(b));
            // A hair beyond the plane, so that rounding does not put the cut behind it.
            let near = near * (1.0 + 1e-9);
            if da < near && db < near {
                return None;
            }
            if da < near {
                world[0] = a.lerp(b, (near - da) / (db - da));
            } else if db < near {
                world[1] = b.lerp(a, (near - db) / (da - db));
            }
        }
        let [a, b] = world.map(|p| self.project(p));
        Some(ScreenSegment { a: a?, b: b?, world, perspective: self.near.is_some() })
    }

    /// Where the line of sight to `world` starts.
    pub fn sight_origin(&self, world: DVec3) -> DVec3 {
        match self.near {
            Some(_) => self.eye,
            // As far back as the renderer shows anything.
            None => world - self.forward * (self.depth(world) + 1000.0 * 2.0 * self.centre.y / self.scale),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing_something_infinite_does_nothing() {
        for preset in ViewPreset::ALL {
            let mut c = Camera::new(preset);
            c.frame(&Aabb { min: DVec3::ZERO, max: DVec3::new(f64::INFINITY, 1.0, 1.0) }, 1.0);
            assert_eq!(c, Camera::new(preset));
        }
    }

    fn view(preset: ViewPreset) -> View {
        View::new(Camera::new(preset), DVec2::new(800.0, 600.0), 1.0)
    }

    #[test]
    fn project_and_ray_agree() {
        for preset in ViewPreset::ALL {
            let v = view(preset);
            assert!((v.project(DVec3::ZERO).unwrap().pos - DVec2::new(400.0, 300.0)).length() < 1e-9);
            let p = DVec3::new(0.013, 0.021, -0.034);
            let s = v.project(p).unwrap();
            let r = v.ray(s.pos);
            assert!((p - r.origin).cross(r.dir).length() < 1e-9, "{preset:?}");
        }
    }

    #[test]
    fn preset_directions() {
        let at = |preset, p: DVec3| view(preset).project(p * 0.05).unwrap().pos - DVec2::new(400.0, 300.0);
        assert!(at(ViewPreset::Top, DVec3::X).x > 1.0 && at(ViewPreset::Top, DVec3::Z).y > 1.0);
        assert!(at(ViewPreset::Front, DVec3::X).x > 1.0 && at(ViewPreset::Front, DVec3::Y).y < -1.0);
        assert!(at(ViewPreset::Side, DVec3::NEG_Z).x > 1.0 && at(ViewPreset::Side, DVec3::Y).y < -1.0);
        assert!(at(ViewPreset::Perspective, DVec3::Y).y < -1.0);
    }

    #[test]
    fn zoom_keeps_the_point_under_the_cursor() {
        for preset in [ViewPreset::Perspective, ViewPreset::Top] {
            let mut v = view(preset);
            let cursor = DVec2::new(650.0, 120.0);
            let r = v.ray(cursor);
            let p = r.at(r.plane(v.camera.focus, v.camera.forward()).unwrap());
            v.camera = v.zoomed_at(0.5, cursor);
            assert!((v.project(p).unwrap().pos - cursor).length() < 1e-6);
        }
    }

    #[test]
    fn framing_fits_and_track_follows_the_pointer() {
        let b = Aabb::from_points([DVec3::splat(1.0), DVec3::new(3.0, 2.0, 5.0)]);
        for preset in ViewPreset::ALL {
            let mut v = view(preset);
            v.camera.frame(&b, v.aspect());
            for c in b.corners() {
                let s = v.project(c).unwrap().pos;
                assert!(s.x > 0.0 && s.y > 0.0 && s.x < 800.0 && s.y < 600.0, "{preset:?} {s}");
            }
            v.camera.track(DVec2::new(30.0, -20.0), v.size.y);
            let s = v.project(b.center()).unwrap().pos;
            assert!((s - DVec2::new(430.0, 280.0)).length() < 1e-6);
        }
    }

    #[test]
    fn framing_a_point_centres_it_at_the_same_scale() {
        let mut c = Camera::new(ViewPreset::Perspective);
        let height = c.height_at_focus();
        c.frame(&Aabb::from_points([DVec3::ONE]), 1.0);
        assert_eq!((c.focus, c.height_at_focus()), (DVec3::ONE, height));
    }

    #[test]
    fn projector_matches_the_clip_matrix() {
        for preset in ViewPreset::ALL {
            let v = view(preset);
            for p in [DVec3::new(0.05, -0.02, 0.03), DVec3::new(-0.2, 0.1, -0.4)] {
                let c = v.clip_from_relative() * (p - v.camera.eye()).extend(1.0);
                let ndc = DVec2::new(c.x, c.y) / c.w;
                let expected = DVec2::new(ndc.x + 1.0, 1.0 - ndc.y) * 0.5 * v.size;
                assert!((v.project(p).unwrap().pos - expected).length() < 1e-9, "{preset:?}");
            }
        }
    }

    #[test]
    fn segments_are_cut_at_the_eye_and_interpolate_in_world_space() {
        let v = view(ViewPreset::Perspective);
        let (eye, f) = (v.camera.eye(), v.camera.forward());
        let (a, b) = (eye + f * 0.1 + v.camera.right() * 0.02, eye - f * 0.3);
        let s = v.projector().segment(b, a).unwrap();
        assert!(s.a.depth > 0.0 && (s.b.depth - 0.1).abs() < 1e-12);
        assert!(v.projector().segment(b, b - f).is_none());
        let s = v.projector().segment(a, a + f).unwrap();
        let (mid, depth) = s.at(0.5);
        let shown = v.project(mid).unwrap();
        assert!((shown.pos - (s.a.pos + s.b.pos) * 0.5).length() < 1e-9 && (shown.depth - depth).abs() < 1e-12);
    }

    #[test]
    fn locked_cameras_do_not_tumble() {
        let mut c = Camera::new(ViewPreset::Top);
        c.tumble(DVec2::splat(50.0));
        assert_eq!(c, Camera::new(ViewPreset::Top));
    }

    #[test]
    fn units_per_point_matches_projection() {
        let v = view(ViewPreset::Perspective);
        let p = DVec3::new(0.01, 0.02, 0.03);
        let q = p + v.camera.right() * v.units_per_point(p) * 40.0;
        assert!((v.project(q).unwrap().pos.x - v.project(p).unwrap().pos.x - 40.0).abs() < 1e-6);
    }
}
