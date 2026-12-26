//! Ray queries against one mesh: a bounding-volume tree over the display triangles, in shape space
//! and shared by every occurrence of the shape.

use mesh_core::{Aabb, DVec3, EdgeId, VertexId};
use mesh_topology::{PolyMesh, triangulate_face};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Weak};

const LEAF: usize = 4;
/// Barycentric slack, so that a ray along a shared edge or through a corner does not slip through.
const EDGE_SLACK: f64 = 1e-9;

pub(crate) struct Tri {
    pub p: [DVec3; 3],
    /// Index into `mesh.faces()`.
    pub face: u32,
}

struct Node {
    min: DVec3,
    max: DVec3,
    /// Triangles of a leaf, or empty.
    start: u32,
    count: u32,
    /// The left child follows its parent.
    right: u32,
}

pub(crate) struct MeshIndex {
    pub tris: Vec<Tri>,
    nodes: Vec<Node>,
    /// Of the vertices, so it covers loose edges as well.
    pub bounds: Aabb,
    /// Places in the mesh of what no triangle leads to: components without a face, and those of faces that
    /// have no triangles or have holes.
    loose_vertices: Vec<u32>,
    loose_edges: Vec<u32>,
}

impl MeshIndex {
    fn build(mesh: &PolyMesh) -> Self {
        let mut tris = Vec::with_capacity(mesh.faces().len() * 2);
        for (i, f) in mesh.faces().iter().enumerate() {
            let ring = mesh.face_positions(f);
            tris.extend(triangulate_face(mesh, f).into_iter().map(|t| Tri { p: t.map(|k| ring[k]), face: i as u32 }));
        }
        let bounds = mesh.bounds();
        let mut nodes = Vec::with_capacity(tris.len() / 2 + 1);
        if !tris.is_empty() {
            let pad = bounds.radius() * 1e-9 + f64::MIN_POSITIVE;
            split(&mut tris, 0, &mut nodes, pad);
        }
        let (mut vertices, mut edges) = (vec![false; mesh.vertices().len()], vec![false; mesh.edges().len()]);
        let mut last = u32::MAX;
        for face in tris.iter().map(|t| t.face) {
            // Often two of one face in a row.
            if std::mem::replace(&mut last, face) != face {
                for c in mesh.faces()[face as usize].outer() {
                    vertex_place(mesh, c.vertex).into_iter().for_each(|i| vertices[i as usize] = true);
                    edge_place(mesh, c.edge).into_iter().for_each(|i| edges[i as usize] = true);
                }
            }
        }
        let loose = |met: Vec<bool>| (0u32..).zip(met).filter(|(_, met)| !met).map(|(i, _)| i).collect();
        MeshIndex { tris, nodes, bounds, loose_vertices: loose(vertices), loose_edges: loose(edges) }
    }

    /// The index of a mesh, from a per-thread cache. Meshes are immutable while shared and the cache
    /// holds a weak reference, so an address cannot come to mean another mesh.
    pub fn of(mesh: &Arc<PolyMesh>) -> Rc<MeshIndex> {
        type Cache = HashMap<usize, (Weak<PolyMesh>, Rc<MeshIndex>)>;
        thread_local!(static CACHE: RefCell<Cache> = RefCell::default());
        CACHE.with_borrow_mut(|cache| {
            let key = Arc::as_ptr(mesh) as usize;
            if let Some((_, index)) = cache.get(&key).filter(|(m, _)| m.strong_count() > 0) {
                return index.clone();
            }
            cache.retain(|_, (m, _)| m.strong_count() > 0);
            let index = Rc::new(MeshIndex::build(mesh));
            cache.insert(key, (Arc::downgrade(mesh), index.clone()));
            index
        })
    }

    /// Places of the vertices, or of the edges, that may lie where `wanted` holds for the box around them; in the
    /// order of the mesh.
    pub fn near(&self, mesh: &PolyMesh, edges: bool, wanted: impl Fn(&Aabb) -> bool) -> Vec<u32> {
        let mut out = if edges { self.loose_edges.clone() } else { self.loose_vertices.clone() };
        let mut stack = if self.nodes.is_empty() { Vec::new() } else { vec![0usize] };
        while let Some(i) = stack.pop() {
            let n = &self.nodes[i];
            if !wanted(&Aabb { min: n.min, max: n.max }) {
                continue;
            }
            if n.count == 0 {
                stack.push(n.right as usize);
                stack.push(i + 1);
                continue;
            }
            for t in &self.tris[n.start as usize..(n.start + n.count) as usize] {
                let corners = mesh.faces()[t.face as usize].outer().iter();
                out.extend(corners.filter_map(|c| if edges { edge_place(mesh, c.edge) } else { vertex_place(mesh, c.vertex) }));
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Calls `hit` with the parameter `t` in `0..=limit` and the triangle for everything the line
    /// `origin + t * dir` crosses, in no particular order. `hit` returns the new limit.
    pub fn cast(&self, origin: DVec3, dir: DVec3, mut limit: f64, mut hit: impl FnMut(f64, &Tri) -> f64) {
        if self.nodes.is_empty() {
            return;
        }
        let inverse = dir.recip();
        let mut stack = vec![0usize];
        while let Some(i) = stack.pop() {
            let n = &self.nodes[i];
            let (a, b) = ((n.min - origin) * inverse, (n.max - origin) * inverse);
            // `min` and `max` skip the NaN of a zero direction on the boundary.
            let enter = a.x.min(b.x).max(a.y.min(b.y)).max(a.z.min(b.z)).max(0.0);
            let leave = a.x.max(b.x).min(a.y.max(b.y)).min(a.z.max(b.z)).min(limit);
            if enter > leave {
                continue;
            }
            if n.count == 0 {
                stack.push(n.right as usize);
                stack.push(i + 1);
                continue;
            }
            for t in &self.tris[n.start as usize..(n.start + n.count) as usize] {
                if let Some(d) = cross(origin, dir, &t.p).filter(|d| (0.0..=limit).contains(d)) {
                    limit = hit(d, t);
                }
            }
        }
    }
}

fn vertex_place(mesh: &PolyMesh, id: VertexId) -> Option<u32> {
    mesh.vertices().binary_search_by_key(&id, |v| v.id).ok().map(|i| i as u32)
}

fn edge_place(mesh: &PolyMesh, id: EdgeId) -> Option<u32> {
    mesh.edges().binary_search_by_key(&id, |e| e.id).ok().map(|i| i as u32)
}

fn split(tris: &mut [Tri], start: usize, nodes: &mut Vec<Node>, pad: f64) {
    let (mut min, mut max) = (DVec3::INFINITY, DVec3::NEG_INFINITY);
    let (mut low, mut high) = (min, max);
    let centre = |t: &Tri| t.p[0] + t.p[1] + t.p[2];
    for t in tris.iter() {
        for p in t.p {
            (min, max) = (min.min(p), max.max(p));
        }
        (low, high) = (low.min(centre(t)), high.max(centre(t)));
    }
    let at = nodes.len();
    let leaf = tris.len() <= LEAF;
    let count = if leaf { tris.len() as u32 } else { 0 };
    nodes.push(Node { min: min - pad, max: max + pad, start: start as u32, count, right: 0 });
    if leaf {
        return;
    }
    let size = high - low;
    let axis = if size.x >= size.y && size.x >= size.z { 0 } else { 1 + usize::from(size.z > size.y) };
    let half = tris.len() / 2;
    tris.select_nth_unstable_by(half, |a, b| centre(a)[axis].total_cmp(&centre(b)[axis]));
    let (left, right) = tris.split_at_mut(half);
    split(left, start, nodes, pad);
    nodes[at].right = nodes.len() as u32;
    split(right, start + half, nodes, pad);
}

/// Two-sided. The parameter is in units of `dir`, which need not be unit length.
fn cross(origin: DVec3, dir: DVec3, [a, b, c]: &[DVec3; 3]) -> Option<f64> {
    let (e1, e2) = (*b - *a, *c - *a);
    let p = dir.cross(e2);
    let det = e1.dot(p);
    if det.abs() <= 1e-14 * e1.length() * e2.length() * dir.length() {
        return None;
    }
    let s = origin - *a;
    let u = s.dot(p) / det;
    let q = s.cross(e1);
    let v = dir.dot(q) / det;
    (u >= -EDGE_SLACK && v >= -EDGE_SLACK && u + v <= 1.0 + EDGE_SLACK).then(|| e2.dot(q) / det)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wavy sheet of `n * n` quads in the unit square.
    pub(crate) fn sheet(n: usize) -> PolyMesh {
        let at = |i: usize| i as f64 / n as f64;
        let points: Vec<DVec3> = (0..=n)
            .flat_map(|y| (0..=n).map(move |x| (x, y)))
            .map(|(x, y)| DVec3::new(at(x), 0.05 * (at(x) * 9.0).sin() * (at(y) * 7.0).cos(), at(y)))
            .collect();
        let quads: Vec<Vec<usize>> =
            (0..n * n).map(|i| (i / n) * (n + 1) + i % n).map(|a| vec![a, a + n + 1, a + n + 2, a + 1]).collect();
        PolyMesh::from_polygons(&points, &quads).unwrap()
    }

    #[test]
    fn finds_what_testing_every_triangle_finds() {
        let mesh = Arc::new(sheet(20));
        let index = MeshIndex::of(&mesh);
        assert_eq!(index.tris.len(), 800);
        let mut found = 0;
        for i in 0..300 {
            let f = f64::from(i) * 0.618;
            let origin = DVec3::new(f.fract(), 1.0, (f * 7.3).fract());
            let dir = DVec3::new((f * 3.1).fract() - 0.5, -1.0, (f * 5.7).fract() - 0.5);
            let mut brute: Vec<f64> = index.tris.iter().filter_map(|t| cross(origin, dir, &t.p)).filter(|t| *t >= 0.0).collect();
            let mut tree = Vec::new();
            index.cast(origin, dir, f64::INFINITY, |t, _| {
                tree.push(t);
                f64::INFINITY
            });
            brute.sort_by(f64::total_cmp);
            tree.sort_by(f64::total_cmp);
            assert_eq!(tree, brute);
            found += usize::from(!tree.is_empty());
            let mut nearest = None;
            index.cast(origin, dir, f64::INFINITY, |t, _| *nearest.insert(t));
            assert_eq!(nearest, brute.first().copied());
        }
        assert!(found > 100);
    }

    #[test]
    fn axis_parallel_rays_through_corners_and_edges_hit() {
        let mesh = Arc::new(sheet(4));
        let index = MeshIndex::of(&mesh);
        for at in [DVec3::new(0.25, 1.0, 0.5), DVec3::new(0.0, 1.0, 0.0), DVec3::new(0.25, 1.0, 0.1)] {
            let mut n = 0;
            index.cast(at, DVec3::NEG_Y, f64::INFINITY, |_, _| {
                n += 1;
                f64::INFINITY
            });
            assert!(n > 0, "{at}");
        }
    }

    #[test]
    fn the_cache_follows_edits() {
        let mut mesh = Arc::new(sheet(2));
        let first = MeshIndex::of(&mesh);
        assert!(Rc::ptr_eq(&first, &MeshIndex::of(&mesh)));
        let id = mesh.vertices()[0].id;
        Arc::make_mut(&mut mesh).set_position(id, DVec3::splat(-3.0)).unwrap();
        assert_eq!(MeshIndex::of(&mesh).bounds.min, DVec3::splat(-3.0));
    }
}
