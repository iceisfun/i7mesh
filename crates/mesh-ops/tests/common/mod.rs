#![allow(dead_code, reason = "every test file uses a part of this")]
use mesh_core::{ComponentId, DVec2, DVec3, EdgeId, FaceId, VertexId};
use mesh_ops::*;
use mesh_topology::{IssueKind, PolyMesh};

pub fn boxed(w: f64, h: f64, d: f64, sub: [u32; 3]) -> PolyMesh {
    Primitive::Box { width: w, height: h, depth: d, sub_width: sub[0], sub_height: sub[1], sub_depth: sub[2] }.build().unwrap()
}
pub fn cube() -> PolyMesh {
    boxed(1.0, 1.0, 1.0, [1, 1, 1])
}
/// `n` x `n` unit quads around the origin, facing +Y.
pub fn plane(n: u32) -> PolyMesh {
    let size = f64::from(n);
    Primitive::Plane { width: size, depth: size, sub_width: n, sub_depth: n }.build().unwrap()
}
pub fn cylinder(segments: u32, sub_height: u32) -> PolyMesh {
    Primitive::Cylinder { radius: 1.0, height: 2.0, segments, sub_height, cap_rings: 1 }.build().unwrap()
}

pub fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * b.abs().max(1.0)
}

/// Faces whose normal is `n`.
pub fn facing(m: &PolyMesh, n: DVec3) -> Vec<FaceId> {
    m.faces().iter().filter(|f| m.face_normal(f).abs_diff_eq(n, 1e-6)).map(|f| f.id).collect()
}
pub fn vertex_at(m: &PolyMesh, p: DVec3) -> VertexId {
    m.vertices().iter().find(|v| v.position.abs_diff_eq(p, 1e-9)).unwrap_or_else(|| panic!("no vertex at {p}")).id
}
pub fn edge_at(m: &PolyMesh, a: DVec3, b: DVec3) -> EdgeId {
    m.edge_between(vertex_at(m, a), vertex_at(m, b)).unwrap_or_else(|| panic!("no edge {a} {b}"))
}
pub fn face_ids(c: &[ComponentId]) -> Vec<FaceId> {
    c.iter().filter_map(|c| if let ComponentId::Face(f) = c { Some(*f) } else { None }).collect()
}
pub fn edge_ids(c: &[ComponentId]) -> Vec<EdgeId> {
    c.iter().filter_map(|c| if let ComponentId::Edge(e) = c { Some(*e) } else { None }).collect()
}

/// Everything an operation promises, whatever it did: a consistent mesh, no unexpected defects, ids
/// and marks that never go back, and a map and selection that lead to components of the result.
pub fn sound(old: &PolyMesh, r: &OpOutput) {
    let m = &r.mesh;
    m.check().unwrap();
    let odd: Vec<_> = m.validate().into_iter().filter(|i| i.kind != IssueKind::OpenBorder).collect();
    assert!(odd.is_empty(), "{odd:?}");
    let (a, b) = (old.marks(), m.marks());
    assert!(b.vertex >= a.vertex && b.edge >= a.edge && b.face >= a.face && b.corner >= a.corner);
    for v in m.vertices() {
        assert!(old.vertex(v.id).is_some() || v.id.0 >= a.vertex, "vertex {} is a reused id", v.id);
    }
    for f in m.faces() {
        assert!(old.face(f.id).is_some() || f.id.0 >= a.face, "face {} is a reused id", f.id);
    }
    for e in m.edges() {
        assert!(old.edge(e.id).is_none_or(|o| o.v == e.v), "edge {} joins other vertices than before", e.id);
        assert!(old.edge(e.id).is_some() || e.id.0 >= a.edge);
    }
    assert!(r.select.iter().all(|c| m.contains(*c)));
    let mapped = (r.map.vertices.values().flatten().map(|v| ComponentId::from(*v)))
        .chain(r.map.edges.values().flatten().map(|e| (*e).into()))
        .chain(r.map.faces.values().flatten().map(|f| (*f).into()));
    mapped.for_each(|c| assert!(m.contains(c), "the map leads to {c:?}, which is not there"));
}

/// [`sound`], closed, and with the given V - E + F.
pub fn solid(old: &PolyMesh, r: &OpOutput, euler: i64) {
    sound(old, r);
    let s = r.mesh.stats();
    assert!(s.closed && s.euler == euler, "{s:?}");
}

/// Uvs that are the position seen from above, so that a correct interpolation is easy to verify.
pub fn uv_from_above(mut m: PolyMesh) -> PolyMesh {
    let corners: Vec<_> = m.faces().iter().flat_map(|f| f.corners().map(|c| (f.id, c.id, c.vertex))).collect();
    for (f, c, v) in corners {
        let p = m.position(v).unwrap();
        m.set_uv(f, c, Some(DVec2::new(p.x, p.z))).unwrap();
    }
    m
}
pub fn uvs_follow_positions(m: &PolyMesh) {
    for c in m.faces().iter().flat_map(|f| f.corners()) {
        let p = m.position(c.vertex).unwrap();
        assert!(c.uv.unwrap().abs_diff_eq(DVec2::new(p.x, p.z), 1e-9), "corner {}: {:?} at {p}", c.id, c.uv);
    }
}

pub fn refusal(r: OpResult) -> (String, Vec<ComponentId>) {
    match r {
        Err(OpError::Unsupported { message, at }) => (message, at),
        other => panic!("expected a refusal, got {other:?}"),
    }
}
