//! The rim of a hole, a boss or a cap: what an edge loop cannot follow, because three edges meet in its
//! corners, or five where a seam of the flat face around it ends.

use crate::{PolyMesh, TopoError};
use mesh_core::{DVec3, EdgeId, FaceId, VertexId};
use std::collections::HashSet;

/// Normals closer than this, as a cosine, belong to one plane.
const FLAT: f64 = 1.0 - 1e-8;

/// The closed row of edges through `seed` around a flat surface or a hole in one, in order.
///
/// Hard edges are followed first, as long as only one goes on in each vertex. Where they fork, as at a square
/// hole, it is the outline of the flat surface on one side of the edge: the one with a hole there, else the one
/// that turns least next to the edge. No result when both sides are alike, as on a plain box.
pub fn rim(mesh: &PolyMesh, seed: EdgeId) -> Result<Vec<EdgeId>, TopoError> {
    mesh.require([seed.into()])?;
    let none = |why: &str| Err(TopoError::NoResult(why.to_owned()));
    let adj = mesh.adjacency();
    let [one, two] = adj.edge_uses(seed) else {
        return none("A rim has faces on both sides; Border takes the edge of an open surface");
    };
    let normal = |f: FaceId| mesh.face(f).map_or(DVec3::ZERO, |f| mesh.face_normal(f));
    if normal(one.face).dot(normal(two.face)) > FLAT {
        return none("The surface is flat at this edge, so it is not on a rim");
    }
    if let Some(row) = hard_row(mesh, seed) {
        return Ok(row);
    }
    let outlines = [one, two].map(|u| outline(mesh, seed, u.face, u.forward));
    let [Some(a), Some(b)] = &outlines else {
        return none("The faces around this edge do not make a rim");
    };
    let first = match (a.hole, b.hole) {
        (true, false) => true,
        (false, true) => false,
        _ if (a.turn - b.turn).abs() < 1e-3 => {
            return none("Two flat surfaces end alike at this edge. Select the faces of one and use Perimeter Edges");
        }
        _ => a.turn < b.turn,
    };
    let [a, b] = outlines;
    Ok(if first { a } else { b }.map(|o| o.edges).unwrap_or_default())
}

/// The closed row of hard edges, if it does not fork.
fn hard_row(mesh: &PolyMesh, seed: EdgeId) -> Option<Vec<EdgeId>> {
    let start = mesh.edge(seed).filter(|e| e.hard)?.v;
    let adj = mesh.adjacency();
    let hard = |e: &EdgeId| mesh.edge(*e).is_some_and(|e| e.hard);
    let mut row = vec![seed];
    let (mut at, mut v) = (seed, start[1]);
    while v != start[0] {
        let mut on = adj.vertex_edges(v).iter().copied().filter(|e| *e != at && hard(e));
        let (Some(next), None) = (on.next(), on.next()) else { return None };
        row.push(next);
        v = mesh.edge(next)?.other(v);
        at = next;
        // A row that came back to itself elsewhere.
        if row.len() > mesh.edges().len() {
            return None;
        }
    }
    let closes = adj.vertex_edges(v).iter().filter(|e| hard(e)).count() == 2;
    closes.then_some(row)
}

struct Outline {
    edges: Vec<EdgeId>,
    /// It goes around a hole in the surface.
    hole: bool,
    /// The larger of the angles at both ends of the seed.
    turn: f64,
}

/// Around the flat surface that `face` is a part of, along its side at `seed`.
fn outline(mesh: &PolyMesh, seed: EdgeId, face: FaceId, forward: bool) -> Option<Outline> {
    let normal = mesh.face_normal(mesh.face(face)?);
    let ends = mesh.edge(seed)?.v;
    let (first, mut v) = if forward { (ends[0], ends[1]) } else { (ends[1], ends[0]) };
    let mut inside = face;
    let mut edges = vec![seed];
    let mut corners: Vec<VertexId> = vec![first, v];
    let mut seen = HashSet::from([(seed, face)]);
    loop {
        let at;
        (at, inside) = next_side(mesh, v, inside, normal)?;
        if at == seed && inside == face {
            break;
        }
        if !seen.insert((at, inside)) {
            return None;
        }
        edges.push(at);
        v = mesh.edge(at)?.other(v);
        corners.push(v);
    }
    corners.pop();
    let p: Vec<DVec3> = corners.iter().map(|v| mesh.position(*v).unwrap_or_default()).collect();
    let area: DVec3 = (1..p.len().saturating_sub(1)).map(|i| (p[i] - p[0]).cross(p[i + 1] - p[0])).sum();
    let n = p.len();
    let along = |i: usize| p[(i + 1) % n] - p[i % n];
    let turn = along(0).angle_between(along(1)).max(along(n - 1).angle_between(along(0)));
    Some(Outline { edges, hole: area.dot(normal) < 0.0, turn })
}

/// Turns around `v` from face to face as long as they lie in the plane with this normal. Returns the edge where
/// that ends, which leaves `v`, and the last face.
fn next_side(mesh: &PolyMesh, v: VertexId, mut inside: FaceId, normal: DVec3) -> Option<(EdgeId, FaceId)> {
    let adj = mesh.adjacency();
    for _ in 0..=adj.vertex_faces(v).len() {
        let at = mesh.face(inside)?.corners().find(|c| c.vertex == v)?.edge;
        let across = match adj.edge_uses(at) {
            [a, b] => {
                if a.face == inside {
                    b.face
                } else {
                    a.face
                }
            }
            _ => return Some((at, inside)),
        };
        if across == inside || mesh.face_normal(mesh.face(across)?).dot(normal) <= FLAT {
            return Some((at, inside));
        }
        inside = across;
    }
    None
}
