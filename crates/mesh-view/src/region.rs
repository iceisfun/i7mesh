//! Selection by a screen rectangle.
//!
//! Which faces show inside the rectangle is found by drawing their triangles into a small depth and
//! id buffer on the CPU, one cell per point. That needs no GPU round trip, and the answer does not
//! depend on the driver. Vertices and edges are tested with rays, which stay exact at outlines.

use crate::View;
use crate::camera::{Projector, ScreenSegment};
use crate::pick::{Occurrence, PickFilter, Scene, leaves_out_cutters};
use mesh_core::{ComponentId, ComponentKind, DVec2, DVec3, EdgeId};
use mesh_scene::{Document, SelectionItem};

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum PickError {
    #[error("the selection rectangle is not valid")]
    BadRegion,
}

/// What a screen rectangle selects, in outliner and id order.
///
/// Objects, edges and faces count when the rectangle touches a part of them, or with
/// `filter.enclosed` when all of their vertices are inside; vertices count when they are inside.
/// Only what shows is taken, unless `filter.through` is set or the pane is a wireframe.
pub fn pick_rect(
    view: &View,
    doc: &Document,
    filter: &PickFilter<'_>,
    min: DVec2,
    max: DVec2,
) -> Result<Vec<SelectionItem>, PickError> {
    if !(min.is_finite() && max.is_finite()) {
        return Err(PickError::BadRegion);
    }
    // Nothing outside the pane is on screen.
    let (a, b) = (min.min(max).max(DVec2::ZERO), min.max(max).min(view.size));
    if a.cmpgt(b).any() {
        return Ok(Vec::new());
    }
    let found = pick_in(Scene::new(view, doc, filter), filter, a, b);
    if found.is_empty() && leaves_out_cutters(doc, filter) {
        return Ok(pick_in(Scene::with_cutters(view, doc, filter), filter, a, b));
    }
    Ok(found)
}

fn pick_in(mut scene: Scene<'_>, filter: &PickFilter<'_>, a: DVec2, b: DVec2) -> Vec<SelectionItem> {
    let touching = |o: &Occurrence| scene.may_touch(&o.world_bounds(), a, b, 1.0);
    let keep: Vec<bool> = scene.occurrences.iter().map(touching).collect();
    let mut keep = keep.into_iter();
    scene.occurrences.retain(|_| keep.next().unwrap_or(false));
    Region { scene: &scene, filter, min: a, max: b }.pick()
}

struct Region<'a> {
    scene: &'a Scene<'a>,
    filter: &'a PickFilter<'a>,
    min: DVec2,
    max: DVec2,
}

impl Region<'_> {
    fn pick(&self) -> Vec<SelectionItem> {
        let kind = self.filter.mode.component();
        let needs_faces = matches!(kind, None | Some(ComponentKind::Face));
        let buffer = (needs_faces && !self.filter.sees_all()).then(|| ItemBuffer::draw(self));
        let mut out = Vec::new();
        for (i, o) in self.scene.occurrences.iter().enumerate().filter(|(_, o)| o.open) {
            let mut add = |c: ComponentId| {
                if !self.scene.filtered(o, c) {
                    out.push(SelectionItem::component(o.node, c));
                }
            };
            match kind {
                Some(ComponentKind::Vertex) => {
                    for v in o.mesh.vertices().iter().filter(|v| self.vertex(o.position(v.id))) {
                        add(v.id.into());
                    }
                }
                Some(ComponentKind::Edge) => {
                    for e in o.mesh.edges().iter().filter(|e| self.edge(o, e.id, 32)) {
                        add(e.id.into());
                    }
                }
                Some(ComponentKind::Face) => {
                    for (f, _) in o.mesh.faces().iter().zip(self.faces(i, o, buffer.as_ref())).filter(|(_, hit)| *hit) {
                        add(f.id.into());
                    }
                }
                None => {
                    if self.object(i, o, buffer.as_ref()) {
                        out.push(SelectionItem::object(o.node));
                    }
                }
            }
        }
        if kind.is_none() {
            out.extend(self.scene.datums.iter().filter(|(_, p)| self.vertex(*p)).map(|(n, _)| SelectionItem::object(*n)));
        }
        out
    }

    fn contains(&self, p: DVec2) -> bool {
        p.cmpge(self.min).all() && p.cmple(self.max).all()
    }

    fn inside(&self, p: DVec3) -> bool {
        self.scene.eye.project(p).is_some_and(|s| self.contains(s.pos))
    }

    fn vertex(&self, p: DVec3) -> bool {
        self.inside(p) && (self.filter.sees_all() || self.scene.visible(p))
    }

    /// `samples` limits how many places along the edge are tested for visibility.
    fn edge(&self, o: &Occurrence, e: EdgeId, samples: usize) -> bool {
        let Some(e) = o.mesh.edge(e) else { return false };
        let [a, b] = e.v.map(|v| o.position(v));
        if self.filter.enclosed && !(self.inside(a) && self.inside(b)) {
            return false;
        }
        let Some(s) = self.scene.eye.segment(a, b) else { return false };
        let Some((from, to)) = clip_segment(&s, self.min, self.max) else { return false };
        if self.filter.sees_all() {
            return true;
        }
        let length = s.a.pos.distance(s.b.pos) * (to - from);
        let n = ((length / 4.0) as usize).clamp(1, samples);
        (0..n).any(|i| self.scene.visible(s.at(from + (to - from) * (i as f64 + 0.5) / n as f64).0))
    }

    /// For every face of the mesh, whether it is taken.
    fn faces(&self, index: usize, o: &Occurrence, buffer: Option<&ItemBuffer>) -> Vec<bool> {
        let mut out = vec![false; o.mesh.faces().len()];
        if let Some(b) = buffer {
            for c in b.cells.iter().filter(|c| c.object == index as u32) {
                out[c.face as usize] = true;
            }
        }
        for t in &o.index.tris {
            let face = t.face as usize;
            if out[face] {
                continue;
            }
            let p = o.triangle(t);
            if self.scene.culled(o, &p) {
                continue;
            }
            let shape = clip_polygon(screen_polygon(&self.scene.eye, p), self.min, self.max);
            if shape.is_empty() {
                continue;
            }
            out[face] = match buffer {
                None => true,
                Some(b) => {
                    // The buffer cannot miss a face that shows on many cells. A small one can fall
                    // between them; an edge-on one shows nothing at all.
                    let area = polygon_area(&shape) / (b.cell * b.cell);
                    let centre = shape.iter().sum::<DVec2>() / shape.len() as f64;
                    (1e-4..8.0).contains(&area) && self.scene.front_face(centre) == Some((index, t.face))
                }
            };
        }
        if self.filter.enclosed {
            for (hit, f) in out.iter_mut().zip(o.mesh.faces()).filter(|(hit, _)| **hit) {
                *hit = f.vertices().all(|v| self.inside(o.position(v)));
            }
        }
        out
    }

    fn object(&self, index: usize, o: &Occurrence, buffer: Option<&ItemBuffer>) -> bool {
        if self.filter.enclosed && !o.mesh.vertices().iter().all(|v| self.inside(o.position(v.id))) {
            return false;
        }
        buffer.is_some_and(|b| b.cells.iter().any(|c| c.object == index as u32))
            || o.mesh.edges().iter().any(|e| self.edge(o, e.id, 8))
            // The rectangle can lie within one face, or the object be a few points large.
            || self.faces(index, o, buffer).contains(&true)
    }
}

/// Part of a segment inside a rectangle, as fractions of its length on screen.
fn clip_segment(s: &ScreenSegment, min: DVec2, max: DVec2) -> Option<(f64, f64)> {
    let (a, d) = (s.a.pos, s.b.pos - s.a.pos);
    let (mut from, mut to) = (0.0f64, 1.0f64);
    for k in 0..2 {
        if d[k] == 0.0 {
            if a[k] < min[k] || a[k] > max[k] {
                return None;
            }
            continue;
        }
        let (x, y) = ((min[k] - a[k]) / d[k], (max[k] - a[k]) / d[k]);
        from = from.max(x.min(y));
        to = to.min(x.max(y));
    }
    (from <= to).then_some((from, to))
}

/// A triangle on screen: position, and a closeness that is linear across the screen and larger
/// nearer to the viewer. Cut at the near plane, so it can have four corners or none.
fn screen_triangle(eye: &Projector, p: [DVec3; 3]) -> Vec<DVec3> {
    let show = |p: DVec3| {
        let s = eye.project(p)?;
        Some(s.pos.extend(if eye.near.is_some() { 1.0 / s.depth } else { -s.depth }))
    };
    let Some(near) = eye.near.map(|n| n * (1.0 + 1e-9)) else { return p.into_iter().filter_map(show).collect() };
    let mut out = Vec::with_capacity(4);
    for i in 0..3 {
        let (a, b) = (p[i], p[(i + 1) % 3]);
        let (da, db) = (eye.depth(a) - near, eye.depth(b) - near);
        if da >= 0.0 {
            out.extend(show(a));
        }
        if (da >= 0.0) != (db >= 0.0) {
            out.extend(show(a.lerp(b, da / (da - db))));
        }
    }
    out
}

fn screen_polygon(eye: &Projector, p: [DVec3; 3]) -> Vec<DVec2> {
    screen_triangle(eye, p).into_iter().map(|p| p.truncate()).collect()
}

/// Sutherland-Hodgman. Edge-on polygons survive as lines, so an empty result means no contact.
fn clip_polygon(mut shape: Vec<DVec2>, min: DVec2, max: DVec2) -> Vec<DVec2> {
    for (k, limit, sign) in [(0, min.x, 1.0), (0, max.x, -1.0), (1, min.y, 1.0), (1, max.y, -1.0)] {
        let side = |p: DVec2| (p[k] - limit) * sign;
        let mut out = Vec::with_capacity(shape.len() + 1);
        for i in 0..shape.len() {
            let (a, b) = (shape[i], shape[(i + 1) % shape.len()]);
            let (da, db) = (side(a), side(b));
            if da >= 0.0 {
                out.push(a);
            }
            if (da > 0.0 && db < 0.0) || (da < 0.0 && db > 0.0) {
                out.push(a.lerp(b, da / (da - db)));
            }
        }
        shape = out;
    }
    shape
}

fn polygon_area(p: &[DVec2]) -> f64 {
    (1..p.len().saturating_sub(1)).map(|i| (p[i] - p[0]).perp_dot(p[i + 1] - p[0])).sum::<f64>().abs() * 0.5
}

#[derive(Clone, Copy)]
struct Cell {
    closeness: f64,
    object: u32,
    face: u32,
}

/// Which face shows in each cell of the rectangle.
struct ItemBuffer {
    cells: Vec<Cell>,
    /// Size of a cell in points.
    cell: f64,
}

impl ItemBuffer {
    const MAX_CELLS: f64 = 1e6;

    fn draw(r: &Region<'_>) -> Self {
        let size = r.max - r.min;
        let cell = (size.x * size.y / Self::MAX_CELLS).sqrt().max(1.0);
        let [w, h] = [size.x, size.y].map(|s| ((s / cell).ceil() as usize).max(1));
        // The cells cover the rectangle exactly, so that their centres are inside it.
        let step = size / DVec2::new(w as f64, h as f64);
        let empty = Cell { closeness: f64::NEG_INFINITY, object: u32::MAX, face: 0 };
        let mut cells = vec![empty; w * h];
        for (object, o) in r.scene.occurrences.iter().enumerate() {
            for t in &o.index.tris {
                let p = o.triangle(t);
                if r.scene.culled(o, &p) {
                    continue;
                }
                let shape = screen_triangle(&r.scene.eye, p);
                for i in 1..shape.len().saturating_sub(1) {
                    let corners = [shape[0], shape[i], shape[i + 1]]
                        .map(|p| ((p.truncate() - r.min) / step.max(DVec2::splat(f64::MIN_POSITIVE))).extend(p.z));
                    fill(corners, w, h, |at, closeness| {
                        if closeness > cells[at].closeness {
                            cells[at] = Cell { closeness, object: object as u32, face: t.face };
                        }
                    });
                }
            }
        }
        ItemBuffer { cells, cell }
    }
}

/// Visits the cells whose centre is in the triangle, with the interpolated third coordinate.
fn fill([a, b, c]: [DVec3; 3], w: usize, h: usize, mut put: impl FnMut(usize, f64)) {
    let (ab, ac) = (b - a, c - a);
    let area = ab.truncate().perp_dot(ac.truncate());
    if area == 0.0 || !area.is_finite() {
        return;
    }
    // Barycentric weights and depth as linear functions of the cell centre.
    let du = DVec2::new(ac.y, -ac.x) / area;
    let dv = DVec2::new(-ab.y, ab.x) / area;
    let slope = du * ab.z + dv * ac.z;
    let range = |lo: f64, hi: f64, n: usize| {
        let first = (lo - 0.5).ceil().clamp(0.0, n as f64) as usize;
        let last = ((hi - 0.5).floor() + 1.0).clamp(0.0, n as f64) as usize;
        first..last
    };
    let (low, high) = (a.min(b).min(c), a.max(b).max(c));
    for y in range(low.y, high.y, h) {
        for x in range(low.x, high.x, w) {
            let p = DVec2::new(x as f64 + 0.5, y as f64 + 0.5) - a.truncate();
            let (u, v) = (p.dot(du), p.dot(dv));
            if u >= -1e-9 && v >= -1e-9 && u + v <= 1.0 + 1e-9 {
                put(y * w + x, a.z + p.dot(slope));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Camera, ViewPreset};
    use mesh_core::NodeId;
    use mesh_scene::{CommandCall, Engine, SelectMode};
    use serde_json::json;

    /// Two 20 mm boxes, the far one shifted 10 mm to the right, 1 point per 0.5 mm.
    fn scene() -> (Engine, NodeId, NodeId, View) {
        let mut e = Engine::default();
        let mut make =
            |x: f64, z: f64| e.run(&CommandCall::new("create.box").with("position", json!([x, 0, z]))).unwrap().created[0];
        let (far, near) = (make(0.01, -0.05), make(0.0, 0.05));
        (e, far, near, View::new(Camera::new(ViewPreset::Front), DVec2::splat(400.0), 1.0))
    }

    fn rect(v: &View, e: &Engine, f: &PickFilter<'_>, min: [f64; 2], max: [f64; 2]) -> Vec<SelectionItem> {
        pick_rect(v, e.document(), f, min.into(), max.into()).unwrap()
    }

    #[test]
    fn objects_that_show_inside_or_touch() {
        let (e, far, near, v) = scene();
        let nodes = |f: &PickFilter<'_>, min, max| rect(&v, &e, f, min, max).iter().map(|i| i.node).collect::<Vec<_>>();
        let f = PickFilter::new(SelectMode::Object);
        // near covers x 180..220, far 200..240, both y 180..220.
        assert_eq!(nodes(&f, [100., 100.], [300., 300.]), [far, near]);
        assert_eq!(nodes(&f, [190., 190.], [210., 210.]), [near], "inside one face, the far one is covered");
        assert_eq!(nodes(&PickFilter { through: true, ..f }, [205., 190.], [210., 210.]), [far, near]);
        assert_eq!(nodes(&f, [210., 170.], [230., 185.]), [far, near], "a corner is enough");
        assert_eq!(nodes(&PickFilter { enclosed: true, ..f }, [170., 170.], [230., 230.]), [near]);
        assert!(nodes(&f, [10., 10.], [100., 100.]).is_empty());
        assert_eq!(nodes(&f, [300., 300.], [100., 100.]), [far, near], "corners in any order");
        assert!(nodes(&f, [-50., -50.], [-10., -10.]).is_empty());
        let bad = pick_rect(&v, e.document(), &f, DVec2::NAN, DVec2::ONE);
        assert_eq!(bad, Err(PickError::BadRegion));
    }

    #[test]
    fn components_that_show() {
        let (e, far, near, v) = scene();
        let count = |mode, through, within: &[NodeId]| {
            let f = PickFilter { through, within: Some(within), ..PickFilter::new(mode) };
            rect(&v, &e, &f, [100., 100.], [300., 300.]).len()
        };
        // Seen from the front, the back corners lie exactly behind the front ones.
        assert_eq!((count(SelectMode::Vertex, false, &[near]), count(SelectMode::Vertex, true, &[near])), (4, 8));
        assert_eq!(count(SelectMode::Vertex, false, &[far]), 2);
        assert_eq!((count(SelectMode::Edge, false, &[near]), count(SelectMode::Edge, true, &[near])), (4, 12));
        assert_eq!(count(SelectMode::Edge, false, &[far]), 3, "the hidden side of the far box is left out");
        assert_eq!((count(SelectMode::Face, false, &[near]), count(SelectMode::Face, true, &[near])), (1, 6));
        assert_eq!(count(SelectMode::Face, false, &[near, far]), 2);
        let f = PickFilter { wireframe: true, ..PickFilter::new(SelectMode::Vertex) };
        assert_eq!(rect(&v, &e, &f, [100., 100.], [300., 300.]).len(), 16);
    }

    #[test]
    fn enclosing_is_stricter_than_touching() {
        let (e, _, near, v) = scene();
        let count = |mode, enclosed| {
            let f = PickFilter { enclosed, within: Some(&[near]), ..PickFilter::new(mode) };
            rect(&v, &e, &f, [170., 170.], [200., 230.]).len()
        };
        assert_eq!((count(SelectMode::Edge, false), count(SelectMode::Edge, true)), (3, 1));
        assert_eq!((count(SelectMode::Face, false), count(SelectMode::Face, true)), (1, 0));
    }

    #[test]
    fn faces_smaller_than_a_cell_are_found() {
        let (mut e, _, near, v) = scene();
        for p in ["sub_width", "sub_height"] {
            e.run(&CommandCall::new("select.set").with("items", json!([{"nodes": [near]}]))).unwrap();
            e.run(&CommandCall::new("shape.set_param").with("param", p).with("value", 60)).unwrap();
        }
        let f = PickFilter { within: Some(&[near]), ..PickFilter::new(SelectMode::Face) };
        assert_eq!(rect(&v, &e, &f, [100., 100.], [300., 300.]).len(), 3600);
    }

    #[test]
    fn perspective_from_inside_the_scene() {
        let (mut e, ..) = scene();
        let big = e.run(&CommandCall::new("create.box").with("width", 4).with("height", 4).with("depth", 4)).unwrap().created[0];
        let v = View::new(Camera::new(ViewPreset::Perspective), DVec2::splat(400.0), 1.0);
        let f = PickFilter { within: Some(&[big]), ..PickFilter::new(SelectMode::Face) };
        let seen = rect(&v, &e, &f, [0., 0.], [400., 400.]);
        assert!((1..6).contains(&seen.len()), "some walls show, never the one behind: {seen:?}");
    }

    #[test]
    fn locked_and_hidden_objects_are_left_alone() {
        let (mut e, far, near, v) = scene();
        e.run(&CommandCall::new("edit.set_locked").with("locked", true)).unwrap();
        let f = PickFilter::new(SelectMode::Object);
        let nodes: Vec<_> = rect(&v, &e, &f, [100., 100.], [300., 300.]).iter().map(|i| i.node).collect();
        assert_eq!(nodes, [far], "{near} is locked");
    }
}
