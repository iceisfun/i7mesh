//! CPU picking under the pointer. Never selects the diagonals of the display triangulation.

use crate::View;
use crate::camera::Projector;
use crate::index::{MeshIndex, Tri};
use mesh_core::{Aabb, ComponentId, ComponentKind, DAffine3, DVec2, DVec3, NodeId};
use mesh_scene::{Document, Payload, SelectMode, SelectionItem};
use mesh_topology::PolyMesh;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
pub struct PickFilter<'a> {
    pub mode: SelectMode,
    /// In a component mode, only these meshes; `None` allows every visible one.
    pub within: Option<&'a [NodeId]>,
    /// Also hit what is hidden behind a nearer surface.
    pub through: bool,
    /// Ignore surfaces that face away, and components that only such surfaces use.
    pub cull_backfaces: bool,
    /// The pane shows no surfaces: nothing hides anything, and objects are picked by their lines
    /// before their area.
    pub wireframe: bool,
    /// Reach for vertices, edges and outlines, points.
    pub tolerance: f64,
    /// Region selection takes only what lies completely inside, instead of everything it touches.
    pub enclosed: bool,
}

impl PickFilter<'_> {
    pub const fn new(mode: SelectMode) -> Self {
        PickFilter {
            mode,
            within: None,
            through: false,
            cull_backfaces: false,
            wireframe: false,
            tolerance: 8.0,
            enclosed: false,
        }
    }

    /// Nothing is hidden behind anything.
    pub(crate) fn sees_all(&self) -> bool {
        self.through || self.wireframe
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub item: SelectionItem,
    pub world: DVec3,
    /// Along the view direction, metres.
    pub depth: f64,
    /// Screen distance to the pointer; 0 on a surface.
    pub offset: f64,
}

/// One shown, unlocked mesh in the scene.
pub(crate) struct Occurrence {
    pub node: NodeId,
    pub mesh: Arc<PolyMesh>,
    pub index: Rc<MeshIndex>,
    pub world: DAffine3,
    /// `None` when the placement is flattened; such an object has lines but no surface to hit.
    inverse: Option<DAffine3>,
    mirrored: bool,
    /// Its parts may be picked. The others only hide what is behind them.
    pub open: bool,
}

impl Occurrence {
    pub fn position(&self, v: mesh_core::VertexId) -> DVec3 {
        self.world.transform_point3(self.mesh.position(v).unwrap_or(DVec3::ZERO))
    }

    pub fn triangle(&self, t: &Tri) -> [DVec3; 3] {
        t.p.map(|p| self.world.transform_point3(p))
    }

    pub fn world_bounds(&self) -> Aabb {
        self.index.bounds.transformed(&self.world)
    }

    /// Places in the mesh of the vertices, or of the edges, that may be within `reach` points of a screen point.
    pub fn near(&self, scene: &Scene<'_>, edges: bool, pos: DVec2, reach: f64) -> Vec<u32> {
        self.index.near(&self.mesh, edges, |b| scene.may_touch(&b.transformed(&self.world), pos, pos, reach))
    }

    /// Whether every face that uses the component is turned away from the viewer.
    fn turned_away(&self, scene: &Scene<'_>, c: ComponentId) -> bool {
        let adjacency = self.mesh.adjacency();
        let away = |f: mesh_core::FaceId| {
            let Some(face) = self.mesh.face(f) else { return false };
            let Some(corner) = face.outer().first() else { return false };
            // The inverse transpose keeps a normal outside, for mirrored placements as well.
            let m = self.world.matrix3;
            let normal = m.inverse().transpose() * self.mesh.face_area_vector(face);
            normal.dot(scene.view.toward_viewer(self.position(corner.vertex))) < 0.0
        };
        self.inverse.is_some()
            && match c {
                ComponentId::Face(f) => away(f),
                ComponentId::Edge(e) => {
                    let uses = adjacency.edge_uses(e);
                    !uses.is_empty() && uses.iter().all(|u| away(u.face))
                }
                ComponentId::Vertex(v) => {
                    let faces = adjacency.vertex_faces(v);
                    !faces.is_empty() && faces.iter().all(|f| away(*f))
                }
            }
    }
}

/// What can be seen and picked from one view.
pub(crate) struct Scene<'a> {
    pub view: &'a View,
    pub eye: Projector,
    pub occurrences: Vec<Occurrence>,
    /// Named frames, picked by their origin.
    pub datums: Vec<(NodeId, DVec3)>,
    cull: bool,
}

impl<'a> Scene<'a> {
    /// Without the locked ones. While components are picked, a cutter of a live boolean that is not being edited is
    /// not there either: it is drawn see-through, and what counts is what shows through it.
    pub fn new(view: &'a View, doc: &Document, filter: &PickFilter<'_>) -> Self {
        let glass = if filter.mode == SelectMode::Object { HashSet::new() } else { doc.cutters() };
        let edited = |n: NodeId| filter.within.is_some_and(|w| w.contains(&n));
        Self::with(view, doc, filter, |n| !doc.is_locked(n) && (!glass.contains(&n) || edited(n)))
    }

    /// With such cutters, for when there is nothing else to pick.
    pub fn with_cutters(view: &'a View, doc: &Document, filter: &PickFilter<'_>) -> Self {
        Self::with(view, doc, filter, |n| !doc.is_locked(n))
    }

    pub fn with(view: &'a View, doc: &Document, filter: &PickFilter<'_>, include: impl Fn(NodeId) -> bool) -> Self {
        let mut s = Scene {
            view,
            eye: view.projector(),
            occurrences: Vec::new(),
            datums: Vec::new(),
            cull: filter.cull_backfaces && !filter.wireframe,
        };
        // Outliner order: a region selects in this order, and the last object becomes the active one.
        for (_, node) in doc.walk().into_iter().filter(|(_, n)| doc.is_shown(n.id) && include(n.id)) {
            if node.payload == Payload::Datum {
                s.datums.push((node.id, doc.world_pivot(node.id)));
            }
            let Some(mesh) = doc.mesh_of(node.id) else { continue };
            let world = doc.world_matrix(node.id);
            let det = world.matrix3.determinant();
            s.occurrences.push(Occurrence {
                node: node.id,
                mesh: mesh.clone(),
                index: MeshIndex::of(mesh),
                inverse: (det != 0.0).then(|| world.inverse()),
                mirrored: det < 0.0,
                open: filter.mode == SelectMode::Object || filter.within.is_none_or(|w| w.contains(&node.id)),
                world,
            });
        }
        s
    }

    /// Whether a triangle of this occurrence is not drawn because it faces away.
    pub fn culled(&self, o: &Occurrence, [a, b, c]: &[DVec3; 3]) -> bool {
        self.cull && ((*b - *a).cross(*c - *a).dot(self.view.toward_viewer(*a)) < 0.0) != o.mirrored
    }

    /// Whether back-face filtering leaves this component out.
    pub fn filtered(&self, o: &Occurrence, c: ComponentId) -> bool {
        self.cull && o.turned_away(self, c)
    }

    /// Surface crossings of the line `origin + t * dir`; `hit` returns the new limit for `t`.
    fn cast(&self, o: &Occurrence, origin: DVec3, dir: DVec3, limit: f64, mut hit: impl FnMut(f64, &Tri) -> f64) {
        let Some(inverse) = &o.inverse else { return };
        // Surfaces before the near plane are not drawn.
        let first = self.eye.near.map_or(0.0, |near| near / dir.dot(self.eye.forward).max(f64::MIN_POSITIVE));
        let mut limit = limit;
        o.index.cast(inverse.transform_point3(origin), inverse.transform_vector3(dir), limit, |t, tri| {
            if t >= first && !(self.cull && self.culled(o, &o.triangle(tri))) {
                limit = hit(t, tri);
            }
            limit
        });
    }

    /// The nearest surface of one occurrence under a screen point: world point, depth, face index.
    fn surface(&self, o: &Occurrence, pos: DVec2) -> Option<(DVec3, f64, u32)> {
        let ray = self.view.ray(pos);
        let mut best = None;
        self.cast(o, ray.origin, ray.dir, f64::INFINITY, |t, tri| {
            best = Some((t, tri.face));
            t
        });
        best.map(|(t, face)| (ray.at(t), self.eye.depth(ray.at(t)), face))
    }

    /// The face that shows at a screen point: index of the occurrence and of the face.
    pub fn front_face(&self, pos: DVec2) -> Option<(usize, u32)> {
        let hits = self.occurrences.iter().enumerate().filter_map(|(i, o)| self.surface(o, pos).map(|(_, d, f)| (d, (i, f))));
        hits.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, hit)| hit)
    }

    /// Whether no surface lies in front of a world point. Surfaces through the point itself, or
    /// within a quarter of a screen point of it, do not hide it.
    pub fn visible(&self, p: DVec3) -> bool {
        let origin = self.eye.sight_origin(p);
        let dir = p - origin;
        let limit = 1.0 - 0.25 * self.view.units_per_point(p) / dir.length();
        self.occurrences.iter().all(|o| {
            let mut clear = true;
            self.cast(o, origin, dir, limit, |_, _| {
                clear = false;
                -1.0
            });
            clear
        })
    }

    /// Whether anything of a box can lie within `reach` points of a screen rectangle.
    pub fn may_touch(&self, bounds: &Aabb, min: DVec2, max: DVec2, reach: f64) -> bool {
        if bounds.is_empty() {
            return false;
        }
        let (mut low, mut high) = (DVec2::INFINITY, DVec2::NEG_INFINITY);
        for c in bounds.corners() {
            // A box around the eye can cover anything.
            let Some(p) = self.eye.project(c) else { return true };
            (low, high) = (low.min(p.pos), high.max(p.pos));
        }
        (low - reach).cmple(max).all() && (high + reach).cmpge(min).all()
    }
}

/// Nearer on screen first, in classes of 2 points, then nearer to the viewer.
pub(crate) fn rank(a: &Hit, b: &Hit) -> std::cmp::Ordering {
    let class = |h: &Hit| (h.offset / 2.0).floor();
    class(a).total_cmp(&class(b)).then(a.depth.total_cmp(&b.depth)).then(a.offset.total_cmp(&b.offset))
}

/// More candidates than this under one pointer are of no use to anyone.
const ENOUGH: usize = 32;

/// Hits under `pos`, best first: by screen distance class, then depth. Hidden and locked nodes are
/// skipped; locked ones do not cover what is behind them either, nor do the cutters of live booleans while components of
/// something else are picked. In object mode everything under
/// the pointer is listed in depth order, so repeated clicks can cycle through it.
pub fn pick_at(view: &View, doc: &Document, filter: &PickFilter<'_>, pos: DVec2) -> Vec<Hit> {
    let hits = pick_in(&Scene::new(view, doc, filter), filter, pos);
    if hits.is_empty() && leaves_out_cutters(doc, filter) {
        return pick_in(&Scene::with_cutters(view, doc, filter), filter, pos);
    }
    hits
}

/// Whether [`Scene::new`] has left out cutters that may be picked.
pub(crate) fn leaves_out_cutters(doc: &Document, filter: &PickFilter<'_>) -> bool {
    filter.mode != SelectMode::Object && filter.within.is_none() && !doc.cutters().is_empty()
}

fn pick_in(scene: &Scene<'_>, filter: &PickFilter<'_>, pos: DVec2) -> Vec<Hit> {
    match filter.mode.component() {
        None => objects_at(scene, filter, pos),
        Some(ComponentKind::Face) => faces_at(scene, filter, pos),
        Some(kind) => {
            let mut hits = Vec::new();
            for o in scene.occurrences.iter().filter(|o| o.open) {
                near_components(scene, o, kind, filter.tolerance, pos, &mut hits);
            }
            hits.sort_by(rank);
            hits.into_iter().filter(|h| filter.sees_all() || scene.visible(h.world)).take(ENOUGH).collect()
        }
    }
}

/// Vertices or edges of one mesh within reach of the pointer, whether hidden or not.
fn near_components(scene: &Scene<'_>, o: &Occurrence, kind: ComponentKind, tolerance: f64, pos: DVec2, out: &mut Vec<Hit>) {
    if !scene.may_touch(&o.world_bounds(), pos, pos, tolerance) {
        return;
    }
    let mut add = |c: ComponentId, world, depth, offset| {
        if offset <= tolerance && !scene.filtered(o, c) {
            out.push(Hit { item: SelectionItem::component(o.node, c), world, depth, offset });
        }
    };
    if kind == ComponentKind::Vertex {
        for v in o.near(scene, false, pos, tolerance).into_iter().map(|i| &o.mesh.vertices()[i as usize]) {
            let p = o.world.transform_point3(v.position);
            if let Some(s) = scene.eye.project(p) {
                add(v.id.into(), p, s.depth, s.pos.distance(pos));
            }
        }
    } else {
        for e in o.near(scene, true, pos, tolerance).into_iter().map(|i| &o.mesh.edges()[i as usize]) {
            if let Some(s) = scene.eye.segment(o.position(e.v[0]), o.position(e.v[1])) {
                let (at, offset) = s.nearest(pos);
                if offset <= tolerance {
                    let (p, depth) = s.at(at);
                    add(e.id.into(), p, depth, offset);
                }
            }
        }
    }
}

fn objects_at(scene: &Scene<'_>, filter: &PickFilter<'_>, pos: DVec2) -> Vec<Hit> {
    let mut out: Vec<Hit> = Vec::new();
    // The origin mark of a datum is small, so it wins where it shows.
    for (node, p) in &scene.datums {
        let Some(s) = scene.eye.project(*p) else { continue };
        let offset = s.pos.distance(pos);
        if offset <= filter.tolerance && (filter.sees_all() || scene.visible(*p)) {
            out.push(Hit { item: SelectionItem::object(*node), world: *p, depth: s.depth, offset });
        }
    }
    out.sort_by(rank);
    let mut surfaces: Vec<Hit> = scene
        .occurrences
        .iter()
        .filter_map(|o| {
            scene.surface(o, pos).map(|(world, depth, _)| Hit { item: SelectionItem::object(o.node), world, depth, offset: 0.0 })
        })
        .collect();
    surfaces.sort_by(|a, b| a.depth.total_cmp(&b.depth));
    // A surface wins over the outline of something else; the outline makes thin and wireframe
    // objects reachable.
    if surfaces.is_empty() || filter.wireframe {
        let mut lines = Vec::new();
        for o in &scene.occurrences {
            let mut near = Vec::new();
            near_components(scene, o, ComponentKind::Edge, filter.tolerance, pos, &mut near);
            near.sort_by(rank);
            let best = near.into_iter().take(ENOUGH).find(|h| filter.sees_all() || scene.visible(h.world));
            lines.extend(best.map(|h| Hit { item: SelectionItem::object(o.node), ..h }));
        }
        lines.sort_by(rank);
        out.extend(lines);
    }
    out.extend(surfaces);
    let mut seen = HashSet::new();
    out.retain(|h| seen.insert(h.item));
    out
}

fn faces_at(scene: &Scene<'_>, filter: &PickFilter<'_>, pos: DVec2) -> Vec<Hit> {
    let hit = |o: &Occurrence, face: u32, world, depth| Hit {
        item: SelectionItem::component(o.node, o.mesh.faces()[face as usize].id.into()),
        world,
        depth,
        offset: 0.0,
    };
    if !filter.sees_all() {
        let hits = scene.occurrences.iter().filter_map(|o| scene.surface(o, pos).map(|(p, d, f)| (o, hit(o, f, p, d))));
        let front = hits.min_by(|a, b| a.1.depth.total_cmp(&b.1.depth));
        return front.filter(|(o, _)| o.open).map(|(_, h)| h).into_iter().collect();
    }
    let ray = scene.view.ray(pos);
    let mut out = Vec::new();
    for o in scene.occurrences.iter().filter(|o| o.open) {
        scene.cast(o, ray.origin, ray.dir, f64::INFINITY, |t, tri| {
            out.push(hit(o, tri.face, ray.at(t), scene.eye.depth(ray.at(t))));
            f64::INFINITY
        });
    }
    out.sort_by(|a, b| a.depth.total_cmp(&b.depth));
    let mut seen = HashSet::new();
    out.retain(|h| seen.insert(h.item));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Camera, ViewPreset};
    use mesh_scene::{CommandCall, Engine};
    use serde_json::json;

    fn scene() -> (Engine, NodeId, NodeId, View) {
        let mut e = Engine::default();
        let mut make = |z: f64| e.run(&CommandCall::new("create.box").with("position", json!([0, 0, z]))).unwrap().created[0];
        let (far, near) = (make(-0.05), make(0.05));
        (e, far, near, View::new(Camera::new(ViewPreset::Front), DVec2::new(400.0, 400.0), 1.0))
    }

    #[test]
    fn nearest_object_first_and_the_rest_behind_it() {
        let (e, far, near, v) = scene();
        let nodes = |p| {
            pick_at(&v, e.document(), &PickFilter::new(SelectMode::Object), p).iter().map(|h| h.item.node).collect::<Vec<_>>()
        };
        assert_eq!(nodes(DVec2::new(200.0, 200.0)), [near, far]);
        assert!(nodes(DVec2::new(20.0, 20.0)).is_empty());
    }

    #[test]
    fn components_respect_occlusion() {
        let (e, far, near, v) = scene();
        // The boxes are 20 mm in a 200 mm view: corners at 200 +- 20 points.
        let corner = DVec2::new(221.0, 179.0);
        let pick = |mode, through, within: Option<&[NodeId]>| {
            let f = PickFilter { through, within, ..PickFilter::new(mode) };
            pick_at(&v, e.document(), &f, corner - DVec2::new(3.0, -3.0))
        };
        let hits = pick(SelectMode::Vertex, false, None);
        assert_eq!((hits.len(), hits[0].item.node), (1, near));
        assert!((hits[0].world - DVec3::new(0.01, 0.01, 0.06)).length() < 1e-12);
        assert_eq!(pick(SelectMode::Vertex, true, None).len(), 4);
        assert!(pick(SelectMode::Vertex, false, Some(&[far])).is_empty());
        assert!(matches!(pick(SelectMode::Edge, false, None)[0].item.component, Some(ComponentId::Edge(_))));
        assert_eq!(pick(SelectMode::Face, false, None).len(), 1);
    }

    #[test]
    fn the_index_leaves_out_nothing_that_is_near() {
        let (mut e, ..) = scene();
        e.run(&CommandCall::new("create.torus").with("position", json!([0.03, 0.01, 0]))).unwrap();
        let mut c = Camera::new(ViewPreset::Perspective);
        c.frame(&e.document().scene_bounds(), 1.0);
        let v = View::new(c, DVec2::new(400.0, 400.0), 1.0);
        let scene = Scene::new(&v, e.document(), &PickFilter::new(SelectMode::Vertex));
        let mut found = 0;
        for i in 0..400 {
            let pos = DVec2::new(f64::from(i % 20), f64::from(i / 20)) * 20.0;
            for o in &scene.occurrences {
                let near = |p| scene.eye.project(p).is_some_and(|s| s.pos.distance(pos) <= 8.0);
                let vertices = (0u32..).zip(o.mesh.vertices()).filter(|(_, v)| near(o.position(v.id))).map(|(i, _)| i);
                let quick = o.near(&scene, false, pos, 8.0);
                assert!(vertices.inspect(|_| found += 1).all(|i| quick.contains(&i)));
                let segment = |e: &mesh_topology::Edge| scene.eye.segment(o.position(e.v[0]), o.position(e.v[1])).unwrap();
                let edges = (0u32..).zip(o.mesh.edges()).filter(|(_, e)| segment(e).nearest(pos).1 <= 8.0).map(|(i, _)| i);
                let quick = o.near(&scene, true, pos, 8.0);
                assert!(edges.inspect(|_| found += 1).all(|i| quick.contains(&i)));
            }
        }
        assert!(found > 500, "{found}");
    }

    #[test]
    fn datums_are_picked_at_their_origin_unless_covered() {
        let (mut e, _, near, v) = scene();
        let mut make =
            |z: f64, x: f64| e.run(&CommandCall::new("create.datum").with("position", json!([x, 0, z]))).unwrap().created[0];
        let (open, _hidden, front) = (make(0.0, 0.05), make(0.0, 0.0), make(0.08, 0.0));
        let first = |p| pick_at(&v, e.document(), &PickFilter::new(SelectMode::Object), p).first().map(|h| h.item.node);
        assert_eq!(first(DVec2::new(303.0, 200.0)), Some(open));
        assert_eq!(first(DVec2::new(202.0, 200.0)), Some(front));
        assert_eq!(first(DVec2::new(212.0, 200.0)), Some(near));
    }

    #[test]
    fn a_wireframe_pane_picks_by_lines_first() {
        let (e, far, near, _) = scene();
        let mut c = Camera::new(ViewPreset::Perspective);
        c.rotation = mesh_core::DQuat::IDENTITY;
        let v = View::new(c, DVec2::new(400.0, 400.0), 1.0);
        let corner = e.document().world_matrix(far).transform_point3(DVec3::new(0.01, 0.0, 0.01));
        let at = v.project(corner).unwrap().pos;
        let first = |wireframe| {
            let f = PickFilter { wireframe, ..PickFilter::new(SelectMode::Object) };
            pick_at(&v, e.document(), &f, at)[0].item.node
        };
        assert_eq!((first(false), first(true)), (near, far));
    }

    #[test]
    fn edges_in_perspective_are_hit_where_they_show() {
        let (mut e, ..) = scene();
        e.run(&CommandCall::new("create.box").with("depth", json!(2.0)).with("position", json!([0.05, 0, -1.0]))).unwrap();
        let node = *e.selection().objects().last().unwrap();
        let mut c = Camera::new(ViewPreset::Perspective);
        c.rotation = mesh_core::DQuat::from_rotation_x(-0.3);
        let v = View::new(c, DVec2::new(400.0, 400.0), 1.0);
        let on_edge = DVec3::new(0.04, 0.01, -0.7);
        let at = v.project(on_edge).unwrap().pos;
        let f = PickFilter { within: Some(&[node]), ..PickFilter::new(SelectMode::Edge) };
        let hit = pick_at(&v, e.document(), &f, at)[0];
        assert!((hit.world - on_edge).length() < 1e-9 && hit.offset < 1e-6, "{hit:?}");
    }

    #[test]
    fn backface_filter_skips_what_faces_away() {
        let (mut e, _, near, v) = scene();
        e.run(&CommandCall::new("mesh.reverse")).unwrap();
        let centre = DVec2::splat(200.0);
        let depth = |cull| {
            let f = PickFilter { cull_backfaces: cull, within: Some(&[near]), ..PickFilter::new(SelectMode::Face) };
            pick_at(&v, e.document(), &f, centre)[0].world.z
        };
        assert!((depth(false) - 0.06).abs() < 1e-12 && (depth(true) - 0.04).abs() < 1e-12);
    }
    #[test]
    fn what_is_edited_is_picked_through_the_cutters_of_a_live_boolean() {
        let mut e = Engine::default();
        let mut make = |size: f64, depth: f64, x: f64| {
            let call = CommandCall::new("create.box").with("width", size).with("height", size).with("depth", depth);
            e.run(&call.with("position", json!([x, 0, 0]))).unwrap().created[0]
        };
        // Seen from the front, the pin sticks out of the plate towards the viewer.
        let (plate, pin) = (make(0.06, 0.01, 0.0), make(0.02, 0.05, 0.0));
        let targets = mesh_scene::Targets::nodes([plate, pin]);
        e.run(&CommandCall::new("mesh.boolean_difference").with("live", true).on(targets)).unwrap();
        let v = View::new(Camera::new(ViewPreset::Front), DVec2::splat(400.0), 1.0);
        let pick = |mode, within: Option<&[NodeId]>, x: f64| {
            let f = PickFilter { within, ..PickFilter::new(mode) };
            pick_at(&v, e.document(), &f, DVec2::new(200.0 + x, 200.0)).first().map(|h| h.item.node)
        };
        // 2 points are a millimeter: the edge of the hole is at 20 points.
        assert_eq!(pick(SelectMode::Object, None, 10.0), Some(pin));
        assert_eq!(pick(SelectMode::Edge, Some(&[plate]), 17.0), Some(plate));
        assert_eq!(pick(SelectMode::Edge, None, 17.0), Some(plate));
        assert_eq!(pick(SelectMode::Edge, Some(&[pin]), 17.0), Some(pin));
        // In the hole there is nothing of the plate. Without an edited mesh the cutter can be meant.
        assert_eq!(pick(SelectMode::Face, Some(&[plate]), 5.0), None);
        assert_eq!(pick(SelectMode::Face, None, 5.0), Some(pin));
        let all = |within: Option<&[NodeId]>, half: f64| {
            let f = PickFilter { within, ..PickFilter::new(SelectMode::Face) };
            let (a, b) = (DVec2::splat(200.0 - half), DVec2::splat(200.0 + half));
            let items = crate::pick_rect(&v, e.document(), &f, a, b).unwrap();
            items.into_iter().map(|i| i.node).collect::<HashSet<_>>()
        };
        assert_eq!((all(None, 40.0), all(None, 10.0)), ([plate].into(), [pin].into()));
        assert_eq!((all(Some(&[plate]), 40.0), all(Some(&[plate]), 10.0)), ([plate].into(), HashSet::new()));
    }
}
