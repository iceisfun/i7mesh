//! Finding the point a drag should land on.

use crate::camera::Projected;
use crate::pick::{Hit, PickFilter, Scene, rank};
use crate::{OverlayPrim, View};
use mesh_core::{ComponentId, DVec2, DVec3, NodeId, VertexId};
use mesh_scene::{Document, SelectMode, Selection, SelectionItem};
use mesh_topology::vertices_of;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SnapKind {
    /// Vertices, object pivots and datums.
    Vertex,
    /// The nearest place along an edge.
    Edge,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapHit {
    /// The vertex or edge, or the object whose pivot it is.
    pub item: SelectionItem,
    /// Goes into [`SnapSettings::to_point`](crate::SnapSettings::to_point).
    pub world: DVec3,
    /// Screen distance to the pointer, points.
    pub offset: f64,
}

/// The snap target under the pointer, or `None` when nothing is within `tolerance` points.
///
/// `moving` is the selection being dragged: neither its geometry nor what hangs below it is a target,
/// because it would chase itself. Locked objects are targets, since reference geometry is what
/// one snaps to. Pass the document as it was at mouse-down, `Engine::committed`, so that nothing is
/// recomputed during the drag.
pub fn snap_at(view: &View, doc: &Document, kind: SnapKind, moving: &Selection, pos: DVec2, tolerance: f64) -> Option<SnapHit> {
    let whole: HashSet<NodeId> = match moving.mode {
        SelectMode::Object => moving.objects().iter().flat_map(|n| doc.subtree(*n)).collect(),
        _ => HashSet::new(),
    };
    let parts: HashSet<(NodeId, VertexId)> = moving
        .by_node()
        .into_iter()
        .filter(|_| moving.mode != SelectMode::Object)
        .filter_map(|(n, set)| Some((n, vertices_of(doc.mesh_of(n)?, set))))
        .flat_map(|(n, set)| set.into_iter().map(move |v| (n, v)))
        .collect();
    // The dragged object is under the pointer; it must not hide the target either.
    let scene = Scene::with(view, doc, &PickFilter::new(SelectMode::Object), |n| !whole.contains(&n));
    let mut hits: Vec<Hit> = Vec::new();
    let mut add = |item, world, s: Projected| {
        let offset = s.pos.distance(pos);
        if offset <= tolerance {
            hits.push(Hit { item, world, depth: s.depth, offset });
        }
    };
    if kind == SnapKind::Vertex {
        let pivots = scene.occurrences.iter().map(|o| (o.node, doc.world_pivot(o.node)));
        for (n, p) in pivots.chain(scene.datums.iter().copied()) {
            if let Some(s) = scene.eye.project(p) {
                add(SelectionItem::object(n), p, s);
            }
        }
    }
    for o in scene.occurrences.iter().filter(|o| scene.may_touch(&o.world_bounds(), pos, pos, tolerance)) {
        let moves = |v: &VertexId| !parts.is_empty() && parts.contains(&(o.node, *v));
        let item = |c: ComponentId| SelectionItem::component(o.node, c);
        match kind {
            SnapKind::Vertex => {
                let near = o.near(&scene, false, pos, tolerance);
                for v in near.into_iter().map(|i| &o.mesh.vertices()[i as usize]).filter(|v| !moves(&v.id)) {
                    let p = o.position(v.id);
                    if let Some(s) = scene.eye.project(p) {
                        add(item(v.id.into()), p, s);
                    }
                }
            }
            SnapKind::Edge => {
                let near = o.near(&scene, true, pos, tolerance);
                for e in near.into_iter().map(|i| &o.mesh.edges()[i as usize]).filter(|e| !e.v.iter().any(moves)) {
                    let Some(s) = scene.eye.segment(o.position(e.v[0]), o.position(e.v[1])) else { continue };
                    let (at, _) = s.nearest(pos);
                    let (world, depth) = s.at(at);
                    add(item(e.id.into()), world, Projected { pos: s.a.pos.lerp(s.b.pos, at), depth });
                }
            }
        }
    }
    // What shows is preferred. A pivot usually lies inside its object, and must stay reachable.
    hits.sort_by(rank);
    let best = hits.iter().find(|h| scene.visible(h.world)).or_else(|| hits.iter().find(|h| h.item.component.is_none()));
    best.map(|h| SnapHit { item: h.item, world: h.world, offset: h.offset })
}

impl SnapHit {
    /// A ring around the winning point.
    pub fn marker(&self, view: &View) -> Vec<OverlayPrim> {
        const SEGMENTS: usize = 20;
        let r = view.units_per_point(self.world) * 7.0;
        let (x, y) = (view.camera.right() * r, view.camera.up() * r);
        let at = |i: usize| {
            let (s, c) = (i as f64 / SEGMENTS as f64 * std::f64::consts::TAU).sin_cos();
            self.world + x * c + y * s
        };
        let color = [1.0, 0.45, 0.85, 1.0];
        let ring = (0..SEGMENTS).map(|i| OverlayPrim::Line { a: at(i), b: at(i + 1), width: 2.0, color });
        ring.chain([OverlayPrim::Point { at: self.world, size: 4.0, color }]).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Camera, ViewPreset};
    use mesh_core::ComponentKind;
    use mesh_scene::{CommandCall, Engine};
    use serde_json::json;

    #[test]
    fn targets_are_what_does_not_move() {
        let mut e = Engine::default();
        let mut make = |x: f64| e.run(&CommandCall::new("create.box").with("position", json!([x, 0, 0]))).unwrap().created[0];
        let (still, moving) = (make(-0.02), make(0.02));
        let v = View::new(Camera::new(ViewPreset::Front), DVec2::splat(400.0), 1.0);
        let objects = Selection::of_objects([moving]);
        let snap = |kind, sel: &Selection, x, y| snap_at(&v, e.document(), kind, sel, DVec2::new(x, y), 10.0);
        // 2 points per mm. The still box covers x 140..180, the moving one 220..260, y 180..220.
        let hit = snap(SnapKind::Vertex, &objects, 184.0, 177.0).unwrap();
        assert_eq!((hit.item.node, hit.world), (still, DVec3::new(-0.01, 0.01, 0.01)));
        assert!((hit.offset - 5.0).abs() < 1e-9);
        assert_eq!(snap(SnapKind::Vertex, &objects, 221.0, 181.0), None);
        let hit = snap(SnapKind::Edge, &objects, 184.0, 200.0).unwrap();
        assert!((hit.world - DVec3::new(-0.01, 0.0, 0.01)).length() < 1e-12);
        let pivot = snap(SnapKind::Vertex, &objects, 161.0, 200.0).unwrap();
        assert_eq!((pivot.item, pivot.world), (SelectionItem::object(still), DVec3::new(-0.02, 0.0, 0.0)));

        // Moving some vertices leaves the rest of the same mesh as targets.
        let mesh = e.document().mesh_of(moving).unwrap();
        let left: Vec<ComponentId> =
            mesh.vertices().iter().filter(|v| v.position.x < 0.0).map(|v| ComponentId::Vertex(v.id)).collect();
        let part = Selection::of_components(ComponentKind::Vertex, moving, left);
        assert_eq!(snap(SnapKind::Vertex, &part, 220.0, 180.0), None);
        assert_eq!(snap(SnapKind::Vertex, &part, 260.0, 180.0).unwrap().world, DVec3::new(0.03, 0.01, 0.01));
    }
}
