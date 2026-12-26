//! Manipulator math, without drawing calls or widgets.
//!
//! One drag: [`Gizmo::hit_test`] on hover, [`Gizmo::begin_drag`] at mouse-down, [`Drag::update`]
//! for every move with the pointer position (never deltas), then the returned total
//! [`GizmoDelta`] goes into the running `Engine` session. Nothing accumulates between updates.

use crate::{OverlayPrim, Palette, Projection, View};
use mesh_core::{Axis, DMat3, DQuat, DVec2, DVec3, Ray};
use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GizmoKind {
    Move,
    Rotate,
    Scale,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Handle {
    Axis(Axis),
    /// The plane square, named by its normal.
    Plane(Axis),
    /// Screen-plane move, or uniform scale.
    Center,
    /// Rotation about the view direction.
    ViewRing,
}

impl Handle {
    /// Used in widget ids: `axis_x`, `plane_y`, `center`, `view_ring`.
    pub fn id(self) -> &'static str {
        match self {
            Handle::Axis(Axis::X) => "axis_x",
            Handle::Axis(Axis::Y) => "axis_y",
            Handle::Axis(Axis::Z) => "axis_z",
            Handle::Plane(Axis::X) => "plane_x",
            Handle::Plane(Axis::Y) => "plane_y",
            Handle::Plane(Axis::Z) => "plane_z",
            Handle::Center => "center",
            Handle::ViewRing => "view_ring",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SnapSettings {
    /// Metres. Applies inside the degrees of freedom of the handle.
    pub move_step: Option<f64>,
    /// Snap to absolute multiples of `move_step` in world space (grid) instead of relative steps.
    pub to_grid: bool,
    /// Radians.
    pub rotate_step: Option<f64>,
    pub scale_step: Option<f64>,
    /// A world point to land on, usually from [`snap_at`](crate::snap_at) for the current pointer.
    /// Wins over grid and steps. A single-axis or plane move goes level with it; a free move reaches
    /// it. Moves only.
    pub to_point: Option<DVec3>,
}

/// Total change since mouse-down, ready for the `transform.*` commands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GizmoDelta {
    /// World metres: `transform.move { delta, space: "world" }`.
    Move { delta: DVec3 },
    /// World axis, unit; radians, accumulated beyond a full turn.
    Rotate { axis: DVec3, angle: f64 },
    /// Along the gizmo axes, never zero.
    Scale { factor: DVec3 },
}

#[derive(Clone, Debug, PartialEq, Error)]
pub enum GizmoError {
    /// The handle points at the viewer; the drag cannot be solved.
    #[error("this handle is seen end-on")]
    EndOn,
    #[error("the manipulator is behind the camera")]
    OutOfView,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gizmo {
    pub kind: GizmoKind,
    /// World position.
    pub origin: DVec3,
    /// World directions of the handle axes, orthonormal and right-handed.
    pub basis: DMat3,
    /// Length of an axis handle in points.
    pub size: f64,
}

// Proportions of the handles, in units of the axis length.
const SHAFT_START: f64 = 0.12;
const HEAD_START: f64 = 0.82;
const HEAD_RADIUS: f64 = 0.055;
const PLANE: [f64; 2] = [0.30, 0.48];
const CENTER: f64 = 0.07;
const VIEW_RING: f64 = 1.18;
/// An axis closer than this to the line of sight (sine of the angle) is not offered.
const END_ON: f64 = 0.12;
/// Rings flatter than this (sine) are dragged along their tangent instead of around their centre.
const FLAT_RING: f64 = 0.25;
const RING_SEGMENTS: usize = 64;
/// A solution farther away than this many times the distance to the manipulator is past the horizon.
const HORIZON: f64 = 100.0;
/// Dragging a scale handle through zero stops here; mirroring is a separate command.
const MIN_SCALE: f64 = 0.01;

/// A gizmo in a view: how large and from where it is seen.
#[derive(Clone, Copy)]
struct Placed {
    /// World length of one axis handle.
    length: f64,
    /// Unit vector to the viewer.
    toward: DVec3,
}

impl Gizmo {
    pub const DEFAULT_SIZE: f64 = 90.0;

    /// The handles of this kind, in picking priority order.
    pub fn handles(&self) -> &'static [Handle] {
        const MOVE: &[Handle] = &[
            Handle::Center,
            Handle::Axis(Axis::X),
            Handle::Axis(Axis::Y),
            Handle::Axis(Axis::Z),
            Handle::Plane(Axis::X),
            Handle::Plane(Axis::Y),
            Handle::Plane(Axis::Z),
        ];
        const ROTATE: &[Handle] = &[Handle::Axis(Axis::X), Handle::Axis(Axis::Y), Handle::Axis(Axis::Z), Handle::ViewRing];
        match self.kind {
            GizmoKind::Move | GizmoKind::Scale => MOVE,
            GizmoKind::Rotate => ROTATE,
        }
    }

    fn dir(&self, a: Axis) -> DVec3 {
        self.basis.col(a.index())
    }

    /// The other two axes of the plane with normal `a`.
    fn in_plane(&self, a: Axis) -> (DVec3, DVec3) {
        let i = a.index();
        (self.basis.col((i + 1) % 3), self.basis.col((i + 2) % 3))
    }

    fn placed(&self, view: &View) -> Option<Placed> {
        view.project(self.origin)?;
        Some(Placed { length: view.units_per_point(self.origin) * self.size, toward: view.toward_viewer(self.origin) })
    }

    /// Whether the handle can be seen and dragged from here.
    fn offered(&self, at: &Placed, handle: Handle) -> bool {
        let along = |d: DVec3| d.dot(at.toward).abs();
        match (self.kind, handle) {
            (GizmoKind::Rotate, Handle::Axis(_)) | (_, Handle::Center | Handle::ViewRing) => true,
            (_, Handle::Axis(a)) => along(self.dir(a)) < (1.0 - END_ON * END_ON).sqrt(),
            (_, Handle::Plane(a)) => along(self.dir(a)) > END_ON,
        }
    }

    /// Points around a rotation ring, closed. The flag tells the half facing the viewer.
    fn ring(&self, at: &Placed, handle: Handle) -> Vec<(DVec3, bool)> {
        let (n, radius) = match handle {
            Handle::Axis(a) => (self.dir(a), at.length),
            _ => (at.toward, at.length * VIEW_RING),
        };
        let u = n.any_orthonormal_vector();
        let v = n.cross(u);
        (0..=RING_SEGMENTS)
            .map(|i| {
                let (s, c) = (i as f64 / RING_SEGMENTS as f64 * TAU).sin_cos();
                let d = u * c + v * s;
                (self.origin + d * radius, handle == Handle::ViewRing || d.dot(at.toward) > -0.02)
            })
            .collect()
    }

    fn plane_corners(&self, at: &Placed, a: Axis) -> [DVec3; 4] {
        let (u, v) = self.in_plane(a);
        let [lo, hi] = PLANE.map(|p| p * at.length);
        [(lo, lo), (hi, lo), (hi, hi), (lo, hi)].map(|(x, y)| self.origin + u * x + v * y)
    }

    /// Distance from the pointer to a handle in points, 0 inside an area; `None` out of reach.
    fn reach(&self, view: &View, at: &Placed, handle: Handle, pos: DVec2, tolerance: f64) -> Option<f64> {
        if !self.offered(at, handle) {
            return None;
        }
        let eye = view.projector();
        let to_segment = |a: DVec3, b: DVec3| eye.segment(a, b).map(|s| s.nearest(pos).1);
        let distance = match (self.kind, handle) {
            (GizmoKind::Rotate, _) => {
                let ring = self.ring(at, handle);
                let front = ring.windows(2).filter(|w| w[0].1 && w[1].1);
                front.filter_map(|w| to_segment(w[0].0, w[1].0)).min_by(f64::total_cmp)?
            }
            (_, Handle::Axis(a)) => {
                let d = self.dir(a) * at.length;
                to_segment(self.origin + d * SHAFT_START, self.origin + d)?
            }
            (_, Handle::Plane(a)) => {
                let c = self.plane_corners(at, a).map(|p| eye.project(p).map(|s| s.pos));
                let [Some(a), Some(b), Some(c), Some(d)] = c else { return None };
                let q = [a, b, c, d];
                let side = |i: usize| (q[(i + 1) % 4] - q[i]).perp_dot(pos - q[i]);
                let inside = (0..4).all(|i| side(i) >= 0.0) || (0..4).all(|i| side(i) <= 0.0);
                return inside.then_some(0.0);
            }
            _ => {
                let d = (pos - eye.project(self.origin)?.pos).abs().max_element();
                let half = self.size * CENTER;
                // A small margin only: the shafts begin right beside it.
                return (d <= half + tolerance.min(3.0)).then_some(0.0);
            }
        };
        (distance <= tolerance).then_some(distance)
    }

    /// The handle under `pos` within `tolerance` points.
    pub fn hit_test(&self, view: &View, pos: DVec2, tolerance: f64) -> Option<Handle> {
        let at = self.placed(view)?;
        // Areas under the pointer count as if they were 2 points away, so that a line right under
        // it still wins; the centre wins over everything.
        let score = |h: &Handle| {
            let d = self.reach(view, &at, *h, pos, tolerance)?;
            Some((
                *h,
                match h {
                    Handle::Center => -1.0,
                    Handle::Plane(_) => 2.0,
                    _ => d,
                },
            ))
        };
        self.handles().iter().filter_map(score).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(h, _)| h)
    }

    /// A screen position that grabs the handle, for labels and for scripted input. `None` when it
    /// is end-on, or covered by other handles, or outside the pane.
    pub fn handle_anchor(&self, view: &View, handle: Handle) -> Option<DVec2> {
        const REACH: f64 = 7.0;
        let at = self.placed(view)?;
        if !self.offered(&at, handle) {
            return None;
        }
        let places: Vec<DVec3> = match (self.kind, handle) {
            (GizmoKind::Rotate, _) => {
                self.ring(&at, handle).into_iter().step_by(3).filter(|(_, front)| *front).map(|(p, _)| p).collect()
            }
            (_, Handle::Axis(a)) => [0.9, 0.7, 0.55, 0.25].map(|t| self.origin + self.dir(a) * at.length * t).to_vec(),
            (_, Handle::Plane(a)) => vec![self.plane_corners(&at, a).iter().sum::<DVec3>() * 0.25],
            _ => vec![self.origin],
        };
        let mut best: Option<(f64, DVec2)> = None;
        for p in places {
            let Some(pos) = view.project(p).map(|s| s.pos) else { continue };
            let in_pane = pos.cmpge(DVec2::ZERO).all() && pos.cmple(view.size).all();
            if !in_pane || self.hit_test(view, pos, REACH) != Some(handle) {
                continue;
            }
            if self.kind != GizmoKind::Rotate {
                return Some(pos);
            }
            // Rings cross each other: stay as far from the others as possible.
            let others = self.handles().iter().filter(|h| **h != handle);
            let clear = others.filter_map(|h| self.reach(view, &at, *h, pos, 40.0)).fold(40.0, f64::min);
            if best.is_none_or(|(c, _)| clear > c) {
                best = Some((clear, pos));
            }
        }
        best.map(|(_, pos)| pos)
    }

    /// Lines and triangles at constant screen size. `hot` is hovered, `active` is being dragged.
    /// Farther handles come first, so nearer ones cover them.
    pub fn geometry(&self, view: &View, hot: Option<Handle>, active: Option<Handle>) -> Vec<OverlayPrim> {
        let Some(at) = self.placed(view) else { return Vec::new() };
        let palette = Palette::default();
        let mut out = Vec::new();
        let color = |h: Handle| {
            let [r, g, b] = match h {
                _ if active == Some(h) || (active.is_none() && hot == Some(h)) => [1.0, 0.92, 0.35],
                Handle::Axis(a) | Handle::Plane(a) => {
                    let c = [palette.axis_x, palette.axis_y, palette.axis_z][a.index()];
                    [c[0] * 1.15, c[1] * 1.15, c[2] * 1.15].map(|v| v.min(1.0))
                }
                _ => [0.86, 0.88, 0.90],
            };
            [r, g, b, if active.is_some_and(|a| a != h) { 0.3 } else { 1.0 }]
        };
        let is_lit = |h: Handle| active == Some(h) || (active.is_none() && hot == Some(h));
        let width = |h: Handle| if is_lit(h) { 3.5 } else { 2.2 };
        if let Some(h) = active.filter(|_| self.kind != GizmoKind::Rotate) {
            self.constraint(&at, h, &mut out);
        }
        let mut handles: Vec<(f64, Handle)> = self
            .handles()
            .iter()
            .filter(|h| self.offered(&at, **h))
            .map(|h| (if let Handle::Axis(a) = h { self.dir(*a).dot(at.toward) } else { 0.0 }, *h))
            .collect();
        handles.sort_by(|a, b| a.0.total_cmp(&b.0));
        if self.kind == GizmoKind::Rotate {
            for front in [false, true] {
                for (_, h) in &handles {
                    let ring = self.ring(&at, *h);
                    for w in ring.windows(2).filter(|w| (w[0].1 && w[1].1) == front) {
                        let [r, g, b, a] = color(*h);
                        // The far half is only a hint and cannot be grabbed.
                        let (width, a) = if front { (width(*h), a) } else { (1.0, a * 0.3) };
                        out.push(OverlayPrim::Line { a: w[0].0, b: w[1].0, width, color: [r, g, b, a] });
                    }
                }
            }
            return out;
        }
        for (_, h) in handles.iter().filter(|(_, h)| matches!(h, Handle::Plane(_))) {
            let Handle::Plane(a) = *h else { continue };
            let c = self.plane_corners(&at, a);
            let [r, g, b, alpha] = color(*h);
            let fill = [r, g, b, alpha * if is_lit(*h) { 0.6 } else { 0.3 }];
            out.extend([[c[0], c[1], c[2]], [c[0], c[2], c[3]]].map(|p| OverlayPrim::Triangle { p, color: fill }));
            out.extend((0..4).map(|i| OverlayPrim::Line { a: c[i], b: c[(i + 1) % 4], width: 1.4, color: color(*h) }));
        }
        for (_, h) in &handles {
            let Handle::Axis(a) = *h else { continue };
            let d = self.dir(a);
            let point = |t: f64| self.origin + d * (at.length * t);
            let (_, side) = d.any_orthonormal_pair();
            let shaft =
                OverlayPrim::Line { a: point(SHAFT_START), b: point(HEAD_START + 0.02), width: width(*h), color: color(*h) };
            let mut head = Vec::new();
            if self.kind == GizmoKind::Move {
                cone(point(HEAD_START), point(1.0), side * (HEAD_RADIUS * at.length), &mut head);
            } else {
                let half = HEAD_RADIUS * at.length;
                cube(point(1.0 - HEAD_RADIUS), [d * half, side * half, d.cross(side) * half], &mut head);
            }
            shade(&head, at.toward, color(*h), &mut out, |out| out.push(shaft));
        }
        let half = CENTER * at.length;
        if self.kind == GizmoKind::Scale {
            let mut c = Vec::new();
            cube(self.origin, [self.basis.x_axis * half, self.basis.y_axis * half, self.basis.z_axis * half], &mut c);
            shade(&c, at.toward, color(Handle::Center), &mut out, |_| {});
        } else {
            let (x, y) = (view.camera.right() * half, view.camera.up() * half);
            let c = [-x - y, x - y, x + y, y - x].map(|d| self.origin + d);
            let color = color(Handle::Center);
            let w = if is_lit(Handle::Center) { 3.0 } else { 1.8 };
            out.extend((0..4).map(|i| OverlayPrim::Line { a: c[i], b: c[(i + 1) % 4], width: w, color }));
        }
        out
    }

    /// Long thin lines along what a captured handle allows.
    fn constraint(&self, at: &Placed, handle: Handle, out: &mut Vec<OverlayPrim>) {
        let mut line = |a: Axis| {
            let c = [Palette::default().axis_x, Palette::default().axis_y, Palette::default().axis_z][a.index()];
            let d = self.dir(a) * at.length * 6.0;
            // Dashes tell it from geometry.
            const DASHES: i32 = 48;
            for i in (-DASHES..DASHES).step_by(2) {
                let p = |i: i32| self.origin + d * (f64::from(i) / f64::from(DASHES));
                out.push(OverlayPrim::Line { a: p(i), b: p(i + 1), width: 1.0, color: [c[0], c[1], c[2], 0.7] });
            }
        };
        match handle {
            Handle::Axis(a) => line(a),
            Handle::Plane(a) => Axis::ALL.into_iter().filter(|b| *b != a).for_each(line),
            _ => {}
        }
    }

    /// Captures a handle. `pos` need not be on it, so a drag that starts elsewhere can reuse the last
    /// constraint.
    pub fn begin_drag(&self, view: &View, handle: Handle, pos: DVec2) -> Result<Drag, GizmoError> {
        let at = self.placed(view).ok_or(GizmoError::OutOfView)?;
        if !self.offered(&at, handle) {
            return Err(GizmoError::EndOn);
        }
        let solver = match (self.kind, handle) {
            (GizmoKind::Rotate, h) => {
                let axis = if let Handle::Axis(a) = h { self.dir(a) } else { at.toward };
                let grabbed = view.ray(pos);
                let hit = grabbed.plane(self.origin, axis).filter(|t| *t > 0.0).map(|t| grabbed.at(t) - self.origin);
                match hit.filter(|r| axis.dot(at.toward).abs() > FLAT_RING && r.length() > at.length * 0.02) {
                    Some(r) => Solver::Turn { axis, zero: r.normalize() },
                    None => {
                        let front = self.ring(&at, h).into_iter().filter(|(_, front)| *front);
                        let grip = front
                            .filter_map(|(p, _)| Some((view.project(p)?.pos.distance_squared(pos), p)))
                            .min_by(|a, b| a.0.total_cmp(&b.0))
                            .ok_or(GizmoError::OutOfView)?
                            .1;
                        let r = grip - self.origin;
                        // The way the grabbed place moves on screen for a small turn.
                        let ahead = |s: f64| view.project(grip + axis.cross(r) * (s * 0.01)).map(|p| p.pos);
                        let (Some(a), Some(b)) = (ahead(-1.0), ahead(1.0)) else { return Err(GizmoError::OutOfView) };
                        let direction = (b - a).normalize_or(DVec2::X);
                        Solver::Tangent { axis, zero: r.normalize(), direction, radius: r.length() / at.length * self.size }
                    }
                }
            }
            (_, Handle::Axis(a)) => Solver::Line { axis: self.dir(a) },
            (_, Handle::Plane(a)) => Solver::Plane { normal: self.dir(a) },
            (GizmoKind::Scale, _) => Solver::Uniform,
            _ => Solver::Plane { normal: view.camera.forward() },
        };
        let mut drag = Drag {
            start: *self,
            handle,
            solver,
            from: DVec3::ZERO,
            pressed: pos,
            length: at.length,
            raw: 0.0,
            free: DVec3::ZERO,
            last: None,
        };
        match solver {
            Solver::Line { .. } | Solver::Plane { .. } => {
                drag.from = drag.solve(view, pos).ok_or(GizmoError::EndOn)?;
            }
            _ => {}
        }
        Ok(drag)
    }
}

/// Triangles of a cone, outside counter-clockwise. `side` is perpendicular to the axis, as long as
/// the radius.
fn cone(base: DVec3, tip: DVec3, side: DVec3, out: &mut Vec<[DVec3; 3]>) {
    const SIDES: usize = 16;
    let other = (tip - base).normalize_or_zero().cross(side);
    let at = |i: usize| {
        let (s, c) = (i as f64 / SIDES as f64 * TAU).sin_cos();
        base + side * c + other * s
    };
    for i in 0..SIDES {
        out.push([at(i), at(i + 1), tip]);
        out.push([at(i + 1), at(i), base]);
    }
}

/// `half` holds the right-handed half edges.
fn cube(centre: DVec3, half: [DVec3; 3], out: &mut Vec<[DVec3; 3]>) {
    for i in 0..3 {
        for s in [1.0, -1.0] {
            let (n, u, v) = (half[i] * s, half[(i + 1) % 3] * s, half[(i + 2) % 3]);
            let c = [-u - v, u - v, u + v, v - u].map(|d| centre + n + d);
            out.extend([[c[0], c[1], c[2]], [c[0], c[2], c[3]]]);
        }
    }
}

/// Adds the front of a convex body with a simple light, after `behind`.
fn shade(
    body: &[[DVec3; 3]],
    toward: DVec3,
    color: [f32; 4],
    out: &mut Vec<OverlayPrim>,
    behind: impl FnOnce(&mut Vec<OverlayPrim>),
) {
    behind(out);
    for p in body {
        let facing = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero().dot(toward);
        if facing > 0.0 {
            let l = 0.62 + 0.38 * facing as f32;
            out.push(OverlayPrim::Triangle { p: *p, color: [color[0] * l, color[1] * l, color[2] * l, color[3]] });
        }
    }
}

/// How the pointer turns into a change.
#[derive(Clone, Copy, Debug)]
enum Solver {
    /// Closest approach of the line of sight to an axis.
    Line { axis: DVec3 },
    /// Intersection of the line of sight with a plane.
    Plane { normal: DVec3 },
    /// Pointer travel, for uniform scale.
    Uniform,
    /// The angle around the centre, in the plane of the ring.
    Turn { axis: DVec3, zero: DVec3 },
    /// Pointer travel along a ring that is seen from the side. `radius` in points.
    Tangent { axis: DVec3, zero: DVec3, direction: DVec2, radius: f64 },
}

/// A captured handle. Holds the state at mouse-down.
#[derive(Clone, Debug)]
pub struct Drag {
    /// As it was at mouse-down.
    pub start: Gizmo,
    pub handle: Handle,
    solver: Solver,
    /// Where the pointer held the axis or plane, from the origin.
    from: DVec3,
    pressed: DVec2,
    /// World length of the axis handle at mouse-down.
    length: f64,
    /// Accumulated angle before snapping. The only thing carried between updates, to count turns.
    raw: f64,
    /// Offset before snapping, for the guide.
    free: DVec3,
    last: Option<GizmoDelta>,
}

impl Drag {
    /// Place on the axis or plane under the pointer, from the origin. `None` past the horizon.
    fn solve(&self, view: &View, pos: DVec2) -> Option<DVec3> {
        let o = self.start.origin;
        let near = view.camera.near();
        let here = view.project(o)?.depth;
        let sane = |p: DVec3| match view.camera.projection {
            Projection::Perspective { .. } => {
                let depth = (p - view.camera.eye()).dot(view.camera.forward());
                depth > near && depth < here * HORIZON
            }
            Projection::Orthographic { height } => p.distance(o) < height * HORIZON,
        };
        let offset = match self.solver {
            Solver::Line { axis } => {
                // Only the pointer travel along the axis on screen counts. Solving for the pointer
                // itself would bend the motion near the vanishing point.
                let a = view.project(o)?.pos;
                let b = [1.0, -1.0].into_iter().find_map(|s| view.project(o + axis * (self.length * s)))?.pos;
                let d = (b - a).try_normalize()?;
                let on_line = a + d * (pos - a).dot(d);
                axis * view.ray(on_line).closest_on_axis(o, axis)?
            }
            Solver::Plane { normal } => {
                let ray = view.ray(pos);
                ray.at(ray.plane(o, normal).filter(|t| *t > 0.0)?) - o
            }
            _ => return None,
        };
        sane(o + offset).then_some(offset)
    }

    /// The total change for the pointer at `pos`. The view must be the one of the pane where the
    /// drag began. Where the pointer has no solution, beyond the horizon for instance, the last
    /// change stands.
    pub fn update(&mut self, view: &View, pos: DVec2, snap: &SnapSettings) -> Result<GizmoDelta, GizmoError> {
        let delta = match self.start.kind {
            GizmoKind::Move => self.solve(view, pos).map(|at| {
                self.free = at - self.from;
                GizmoDelta::Move { delta: self.snap_move(view, self.free, snap) }
            }),
            GizmoKind::Rotate => self.turn(view, pos).map(|(axis, raw)| {
                self.raw = raw;
                GizmoDelta::Rotate { axis, angle: stepped(raw, snap.rotate_step) }
            }),
            GizmoKind::Scale => self.stretch(view, pos).map(|f| {
                let f = stepped(f, snap.scale_step).max(snap.scale_step.unwrap_or(0.0)).max(MIN_SCALE);
                let mut factor = DVec3::ONE;
                match self.handle {
                    Handle::Axis(a) => factor[a.index()] = f,
                    Handle::Plane(a) => {
                        factor = DVec3::splat(f);
                        factor[a.index()] = 1.0;
                    }
                    _ => factor = DVec3::splat(f),
                }
                GizmoDelta::Scale { factor }
            }),
        };
        let delta = delta.or(self.last).unwrap_or(match (self.start.kind, self.solver) {
            (GizmoKind::Rotate, Solver::Turn { axis, .. } | Solver::Tangent { axis, .. }) => {
                GizmoDelta::Rotate { axis, angle: 0.0 }
            }
            (GizmoKind::Scale, _) => GizmoDelta::Scale { factor: DVec3::ONE },
            _ => GizmoDelta::Move { delta: DVec3::ZERO },
        });
        self.last = Some(delta);
        Ok(delta)
    }

    fn turn(&self, view: &View, pos: DVec2) -> Option<(DVec3, f64)> {
        match self.solver {
            Solver::Turn { axis, zero } => {
                let ray = view.ray(pos);
                let r = ray.at(ray.plane(self.start.origin, axis).filter(|t| *t > 0.0)?) - self.start.origin;
                // The angle means nothing right at the centre.
                if r.length() < self.length * 0.03 {
                    return None;
                }
                let angle = axis.cross(zero).dot(r).atan2(zero.dot(r));
                let turns = ((self.raw - angle) / TAU).round();
                Some((axis, angle + turns * TAU))
            }
            Solver::Tangent { axis, direction, radius, .. } => Some((axis, (pos - self.pressed).dot(direction) / radius)),
            _ => None,
        }
    }

    fn stretch(&self, view: &View, pos: DVec2) -> Option<f64> {
        Some(match self.solver {
            // Right and up make it larger, one handle length per unit.
            Solver::Uniform => 1.0 + (pos.x - self.pressed.x - (pos.y - self.pressed.y)) / self.start.size,
            Solver::Line { axis } => 1.0 + (self.solve(view, pos)? - self.from).dot(axis) / self.length,
            Solver::Plane { .. } => {
                let Handle::Plane(a) = self.handle else { return None };
                let (u, v) = self.start.in_plane(a);
                1.0 + (self.solve(view, pos)? - self.from).dot((u + v) * std::f64::consts::FRAC_1_SQRT_2) / self.length
            }
            _ => return None,
        })
    }

    /// Snaps inside the degrees of freedom of the handle.
    fn snap_move(&self, view: &View, free: DVec3, snap: &SnapSettings) -> DVec3 {
        let o = self.start.origin;
        let step = snap.move_step.filter(|s| *s > 0.0);
        let round = |v: f64, step: f64| (v / step).round() * step;
        match self.solver {
            Solver::Line { axis } => {
                let s = free.dot(axis);
                if let Some(p) = snap.to_point {
                    return axis * (p - o).dot(axis);
                }
                let Some(step) = step else { return free };
                if !snap.to_grid {
                    return axis * round(s, step);
                }
                // The grid lines that the axis crosses most directly.
                let i = axis.abs().max_position();
                axis * ((round(o[i] + free[i], step) - o[i]) / axis[i])
            }
            Solver::Plane { normal } => {
                let screen = self.handle == Handle::Center;
                if let Some(p) = snap.to_point {
                    let d = p - o;
                    return if screen { d } else { d - normal * d.dot(normal) };
                }
                let Some(step) = step else { return free };
                if !snap.to_grid {
                    let (u, v) = match self.handle {
                        Handle::Plane(a) => self.start.in_plane(a),
                        _ => (view.camera.right(), view.camera.up()),
                    };
                    return u * round(free.dot(u), step) + v * round(free.dot(v), step);
                }
                let mut target = o + free;
                let mut normal = normal;
                let mut on = o;
                if screen && let Projection::Perspective { .. } = view.camera.projection {
                    // A free drag in perspective lands on the visible grid, where it points.
                    let (u, v) = view.camera.preset.grid_axes();
                    let ray = Ray::new(view.camera.eye(), target - view.camera.eye());
                    let hit = ray.plane(DVec3::ZERO, u.cross(v)).filter(|t| *t > 0.0).map(|t| ray.at(t));
                    let far = view.project(o).map_or(0.0, |p| p.depth) * HORIZON;
                    if let Some(p) = hit.filter(|p| p.distance(view.camera.eye()) < far) {
                        (target, normal, on) = (p, u.cross(v), DVec3::ZERO);
                    }
                }
                // Two coordinates go to the grid, the one closest to the normal follows the plane.
                let k = normal.abs().max_position();
                let (i, j) = ((k + 1) % 3, (k + 2) % 3);
                let mut d = DVec3::ZERO;
                d[i] = round(target[i], step) - o[i];
                d[j] = round(target[j], step) - o[j];
                let rest = on - o;
                d[k] = rest[k] - (normal[i] * (d[i] - rest[i]) + normal[j] * (d[j] - rest[j])) / normal[k];
                d
            }
            _ => free,
        }
    }

    /// The gizmo to draw while dragging: moved along for a move, fixed otherwise.
    pub fn gizmo(&self, delta: &GizmoDelta) -> Gizmo {
        match delta {
            GizmoDelta::Move { delta } => Gizmo { origin: self.start.origin + *delta, ..self.start },
            _ => self.start,
        }
    }

    /// Marks that explain the drag so far, to draw under the gizmo: where a move began, its solved
    /// position and the free one when snapping keeps them apart; the swept angle of a turn.
    pub fn guide(&self, view: &View) -> Vec<OverlayPrim> {
        let o = self.start.origin;
        let faint = [0.9, 0.92, 0.95, 0.6];
        let bright = [1.0, 0.92, 0.35, 1.0];
        match (self.last, self.solver) {
            (Some(GizmoDelta::Move { delta }), _) if delta != DVec3::ZERO || self.free != DVec3::ZERO => {
                let mut out = vec![
                    OverlayPrim::Line { a: o, b: o + delta, width: 1.2, color: faint },
                    OverlayPrim::Point { at: o, size: 5.0, color: faint },
                ];
                if (self.free - delta).length() > view.units_per_point(o) {
                    out.push(OverlayPrim::Line { a: o + delta, b: o + self.free, width: 1.0, color: faint });
                    out.push(OverlayPrim::Point { at: o + self.free, size: 4.0, color: faint });
                }
                out
            }
            (Some(GizmoDelta::Rotate { axis, angle }), Solver::Turn { zero, .. } | Solver::Tangent { zero, .. })
                if angle != 0.0 =>
            {
                let r = self.length * 0.97;
                let at = |a: f64| o + DQuat::from_axis_angle(axis, a) * zero * r;
                // Full turns are drawn as one disc; the number is in the status line.
                let sweep = angle.clamp(-TAU, TAU);
                let n = (sweep.abs() / TAU * 72.0).ceil().max(1.0) as usize;
                let step = sweep / n as f64;
                let fill = [1.0, 0.92, 0.35, 0.18];
                let mut out: Vec<_> = (0..n)
                    .map(|i| OverlayPrim::Triangle { p: [o, at(step * i as f64), at(step * (i + 1) as f64)], color: fill })
                    .collect();
                out.push(OverlayPrim::Line { a: o, b: at(0.0), width: 1.2, color: faint });
                out.push(OverlayPrim::Line { a: o, b: at(angle), width: 1.6, color: bright });
                out
            }
            _ => Vec::new(),
        }
    }
}

fn stepped(v: f64, step: Option<f64>) -> f64 {
    step.filter(|s| *s > 0.0).map_or(v, |s| (v / s).round() * s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Camera, ViewPreset};

    const HUGE: DVec2 = DVec2::splat(800.0);

    fn gizmo(kind: GizmoKind, origin: DVec3) -> Gizmo {
        Gizmo { kind, origin, basis: DMat3::IDENTITY, size: Gizmo::DEFAULT_SIZE }
    }
    fn view(preset: ViewPreset) -> View {
        View::new(Camera::new(preset), HUGE, 1.0)
    }
    const KINDS: [GizmoKind; 3] = [GizmoKind::Move, GizmoKind::Rotate, GizmoKind::Scale];
    const NONE: SnapSettings =
        SnapSettings { move_step: None, to_grid: false, rotate_step: None, scale_step: None, to_point: None };

    fn moved(d: GizmoDelta) -> DVec3 {
        let GizmoDelta::Move { delta } = d else { panic!("{d:?}") };
        delta
    }
    fn turned(d: GizmoDelta) -> (DVec3, f64) {
        let GizmoDelta::Rotate { axis, angle } = d else { panic!("{d:?}") };
        (axis, angle)
    }
    fn scaled(d: GizmoDelta) -> DVec3 {
        let GizmoDelta::Scale { factor } = d else { panic!("{d:?}") };
        factor
    }

    #[test]
    fn every_offered_handle_can_be_grabbed_at_its_anchor() {
        for kind in KINDS {
            let g = gizmo(kind, DVec3::new(0.01, 0.02, -0.01));
            let v = view(ViewPreset::Perspective);
            for h in g.handles() {
                let at = g.handle_anchor(&v, *h).unwrap_or_else(|| panic!("{kind:?} {h:?}"));
                assert_eq!(g.hit_test(&v, at, 7.0), Some(*h));
                assert!(g.begin_drag(&v, *h, at).is_ok());
            }
            assert_eq!(g.hit_test(&v, DVec2::new(20.0, 20.0), 7.0), None);
        }
    }

    #[test]
    fn end_on_handles_are_withheld() {
        let v = view(ViewPreset::Front);
        let g = gizmo(GizmoKind::Move, DVec3::ZERO);
        let missing: Vec<_> = g.handles().iter().filter(|h| g.handle_anchor(&v, **h).is_none()).copied().collect();
        assert_eq!(missing, [Handle::Axis(Axis::Z), Handle::Plane(Axis::X), Handle::Plane(Axis::Y)]);
        assert_eq!(g.begin_drag(&v, Handle::Axis(Axis::Z), DVec2::splat(400.0)).unwrap_err(), GizmoError::EndOn);
        let behind = gizmo(GizmoKind::Move, DVec3::new(0.0, 0.0, 9.0));
        let mut v = view(ViewPreset::Perspective);
        v.camera.rotation = DQuat::IDENTITY;
        assert!(behind.geometry(&v, None, None).is_empty() && behind.hit_test(&v, DVec2::splat(400.0), 7.0).is_none());
    }

    #[test]
    fn the_size_on_screen_does_not_depend_on_the_distance() {
        let mut v = view(ViewPreset::Perspective);
        let tip = |v: &View| {
            let g = gizmo(GizmoKind::Move, DVec3::ZERO);
            let extent = g.geometry(v, None, None).iter().fold(0.0f64, |m, p| match p {
                OverlayPrim::Triangle { p, .. } => {
                    p.iter().fold(m, |m, p| m.max(v.project(*p).unwrap().pos.distance(HUGE * 0.5)))
                }
                _ => m,
            });
            assert!((70.0..110.0).contains(&extent), "{extent}");
            extent
        };
        let near = tip(&v);
        v.camera.dolly(300.0);
        assert!((tip(&v) - near).abs() < 1e-6);
    }

    #[test]
    fn an_axis_drag_follows_the_pointer_exactly() {
        for preset in [ViewPreset::Perspective, ViewPreset::Front] {
            let v = view(preset);
            let g = gizmo(GizmoKind::Move, DVec3::new(0.004, 0.0, 0.0));
            let start = g.handle_anchor(&v, Handle::Axis(Axis::X)).unwrap();
            let mut d = g.begin_drag(&v, Handle::Axis(Axis::X), start).unwrap();
            assert!(moved(d.update(&v, start, &NONE).unwrap()).length() < 1e-15);
            // Take the point of the axis under the pointer and move it 30 mm.
            let s = v.ray(start).closest_on_axis(g.origin, DVec3::X).unwrap();
            let end = v.project(g.origin + DVec3::X * (s + 0.03)).unwrap().pos;
            let delta = moved(d.update(&v, end, &NONE).unwrap());
            assert!((delta - DVec3::X * 0.03).length() < 1e-9, "{preset:?} {delta}");
            assert_eq!((delta.y, delta.z), (0.0, 0.0));
            assert_eq!(d.gizmo(&GizmoDelta::Move { delta }).origin, g.origin + delta);
        }
    }

    #[test]
    fn past_the_vanishing_point_the_last_position_stands() {
        let mut v = view(ViewPreset::Perspective);
        v.camera.rotation = DQuat::from_rotation_x(-0.4);
        let g = gizmo(GizmoKind::Move, DVec3::ZERO);
        let h = Handle::Axis(Axis::Z);
        let start = g.handle_anchor(&v, h).unwrap();
        let mut d = g.begin_drag(&v, h, start).unwrap();
        let mut last = 0.0;
        for y in 0..80 {
            let z = moved(d.update(&v, DVec2::new(start.x, start.y - f64::from(y) * 10.0), &NONE).unwrap()).z;
            assert!(z <= last && z > -100.0, "never comes back or jumps: {z} after {last}");
            last = z;
        }
        assert!(last < -0.3);
    }

    #[test]
    fn plane_and_free_drags() {
        let v = view(ViewPreset::Perspective);
        let g = gizmo(GizmoKind::Move, DVec3::new(0.0, 0.01, 0.0));
        let start = g.handle_anchor(&v, Handle::Plane(Axis::Y)).unwrap();
        let mut d = g.begin_drag(&v, Handle::Plane(Axis::Y), start).unwrap();
        let ray = v.ray(start);
        let held = ray.at(ray.plane(g.origin, DVec3::Y).unwrap());
        let want = DVec3::new(0.02, 0.0, -0.03);
        let end = v.project(held + want).unwrap().pos;
        let delta = moved(d.update(&v, end, &NONE).unwrap());
        assert!((delta - want).length() < 1e-9);

        let centre = v.project(g.origin).unwrap().pos;
        let mut d = g.begin_drag(&v, Handle::Center, centre).unwrap();
        let to = centre + DVec2::new(37.0, -12.0);
        let delta = moved(d.update(&v, to, &NONE).unwrap());
        assert!((v.project(g.origin + delta).unwrap().pos - to).length() < 1e-9);
        assert!(delta.dot(v.camera.forward()).abs() < 1e-12);
    }

    #[test]
    fn move_snapping_stays_inside_the_handle() {
        let v = view(ViewPreset::Front);
        let origin = DVec3::new(0.0034, 0.0012, 0.0007);
        let g = gizmo(GizmoKind::Move, origin);
        let centre = v.project(origin).unwrap().pos;
        // 4 points per mm.
        let to = |h, by: DVec2, snap: SnapSettings| {
            moved(g.begin_drag(&v, h, centre).unwrap().update(&v, centre + by, &snap).unwrap())
        };
        let x = Handle::Axis(Axis::X);
        let by = DVec2::new(47.0, -29.0);
        let step = SnapSettings { move_step: Some(0.005), ..NONE };
        let grid = SnapSettings { to_grid: true, ..step };
        assert!((to(x, by, step) - DVec3::X * 0.01).length() < 1e-12, "relative steps");
        assert!((origin + to(x, by, grid) - DVec3::new(0.015, origin.y, origin.z)).length() < 1e-12, "grid lines");
        let free = origin + to(Handle::Center, by, grid);
        assert!((free - DVec3::new(0.015, 0.01, origin.z)).length() < 1e-12, "depth is kept in a parallel view: {free}");
        let point = DVec3::new(-0.02, 0.03, 0.04);
        let snap = SnapSettings { to_point: Some(point), ..grid };
        assert!((origin + to(x, by, snap) - DVec3::new(point.x, origin.y, origin.z)).length() < 1e-12, "level with it");
        assert!((origin + to(Handle::Plane(Axis::Z), by, snap) - DVec3::new(point.x, point.y, origin.z)).length() < 1e-12);
        assert!((origin + to(Handle::Center, by, snap) - point).length() < 1e-12, "exactly on it");
    }

    #[test]
    fn a_free_grid_snap_in_perspective_lands_on_the_grid() {
        let v = view(ViewPreset::Perspective);
        let g = gizmo(GizmoKind::Move, DVec3::new(0.0, 0.013, 0.0));
        let centre = v.project(g.origin).unwrap().pos;
        let mut d = g.begin_drag(&v, Handle::Center, centre).unwrap();
        let target = DVec3::new(0.03, 0.0, -0.02);
        let at = v.project(target).unwrap().pos + DVec2::new(3.0, -2.0);
        let snap = SnapSettings { move_step: Some(0.01), to_grid: true, ..NONE };
        let p = g.origin + moved(d.update(&v, at, &snap).unwrap());
        assert!((p - target).length() < 1e-12, "{p}");
        assert!(d.guide(&v).len() > 2, "the free position is shown as well");
    }

    #[test]
    fn a_tilted_axis_reaches_grid_lines_along_itself() {
        let v = view(ViewPreset::Perspective);
        let basis = DMat3::from_rotation_y(0.3);
        let g = Gizmo { basis, ..gizmo(GizmoKind::Move, DVec3::new(0.001, 0.0, 0.0)) };
        let h = Handle::Axis(Axis::X);
        let start = g.handle_anchor(&v, h).unwrap();
        let mut d = g.begin_drag(&v, h, start).unwrap();
        let snap = SnapSettings { move_step: Some(0.01), to_grid: true, ..NONE };
        let delta = moved(d.update(&v, start + DVec2::new(60.0, 20.0), &snap).unwrap());
        let x = (g.origin + delta).x / 0.01;
        assert!((x - x.round()).abs() < 1e-9 && delta.length() > 0.001);
        assert!(delta.cross(basis.x_axis).length() < 1e-12);
    }

    #[test]
    fn turns_accumulate_and_start_without_a_jump() {
        let v = view(ViewPreset::Front);
        let g = gizmo(GizmoKind::Rotate, DVec3::ZERO);
        let c = DVec2::splat(400.0);
        let at = |deg: f64| c + DVec2::new(deg.to_radians().cos(), -deg.to_radians().sin()) * 90.0;
        assert_eq!(g.hit_test(&v, at(30.0), 7.0), Some(Handle::Axis(Axis::Z)));
        let mut d = g.begin_drag(&v, Handle::Axis(Axis::Z), at(30.0)).unwrap();
        assert!(turned(d.update(&v, at(30.0), &NONE).unwrap()).1.abs() < 1e-12);
        for i in 1..=50 {
            let (axis, a) = turned(d.update(&v, at(30.0 + f64::from(i) * 15.0), &NONE).unwrap());
            assert_eq!(axis, DVec3::Z);
            assert!((a.to_degrees() - f64::from(i) * 15.0).abs() < 1e-9, "counter-clockwise is positive");
        }
        // The pointer over the centre has no angle.
        assert!((turned(d.update(&v, c, &NONE).unwrap()).1.to_degrees() - 750.0).abs() < 1e-9);
        let snap = SnapSettings { rotate_step: Some(15f64.to_radians()), ..NONE };
        assert!((turned(d.update(&v, at(30.0 + 757.0), &snap).unwrap()).1.to_degrees() - 750.0).abs() < 1e-9);
        assert!(!d.guide(&v).is_empty());
    }

    #[test]
    fn a_ring_seen_from_the_side_turns_with_the_pointer() {
        let v = view(ViewPreset::Front);
        let g = gizmo(GizmoKind::Rotate, DVec3::ZERO);
        let h = Handle::Axis(Axis::Y);
        let start = g.handle_anchor(&v, h).unwrap();
        let mut d = g.begin_drag(&v, h, start).unwrap();
        // The near side of the ring moves right for a positive turn about +Y.
        let (axis, a) = turned(d.update(&v, start + DVec2::new(45.0, 0.0), &NONE).unwrap());
        assert_eq!(axis, DVec3::Y);
        assert!((a - 0.5).abs() < 0.02, "{a}");
        let (_, view_turn) = {
            let ring = g.handle_anchor(&v, Handle::ViewRing).unwrap();
            let mut d = g.begin_drag(&v, Handle::ViewRing, ring).unwrap();
            let c = DVec2::splat(400.0);
            let r = ring - c;
            turned(d.update(&v, c + DVec2::new(r.y, -r.x), &NONE).unwrap())
        };
        assert!((view_turn.to_degrees() - 90.0).abs() < 1e-9, "{view_turn}");
    }

    #[test]
    fn scaling_is_proportional_and_never_mirrors() {
        let v = view(ViewPreset::Front);
        let g = gizmo(GizmoKind::Scale, DVec3::ZERO);
        let c = DVec2::splat(400.0);
        let to = |h, by: DVec2, snap: &SnapSettings| {
            let start = g.handle_anchor(&v, h).unwrap();
            scaled(g.begin_drag(&v, h, start).unwrap().update(&v, start + by, snap).unwrap())
        };
        let x = to(Handle::Axis(Axis::X), DVec2::new(45.0, 20.0), &NONE);
        assert!((x - DVec3::new(1.5, 1.0, 1.0)).length() < 1e-9, "{x}");
        assert_eq!(to(Handle::Axis(Axis::X), DVec2::new(-500.0, 0.0), &NONE), DVec3::new(MIN_SCALE, 1.0, 1.0));
        assert!((to(Handle::Center, DVec2::new(90.0, 0.0), &NONE) - DVec3::splat(2.0)).length() < 1e-12);
        let p = to(Handle::Plane(Axis::Z), DVec2::new(30.0, -30.0), &NONE);
        assert!(p.x == p.y && p.x > 1.4 && p.z == 1.0, "{p}");
        let snap = SnapSettings { scale_step: Some(0.25), ..NONE };
        assert_eq!(to(Handle::Axis(Axis::X), DVec2::new(40.0, 0.0), &snap), DVec3::new(1.5, 1.0, 1.0));
        assert_eq!(g.hit_test(&v, c, 7.0), Some(Handle::Center));
    }
}
