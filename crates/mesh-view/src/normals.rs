//! Shading normals of the display triangles.

use mesh_core::{DVec3, FaceId, VertexId};
use mesh_topology::PolyMesh;

/// Faces that meet at a sharper angle than this keep a visible crease, whether their edge is marked
/// hard or not. Files from elsewhere, and most operations, do not mark edges; without this a plain
/// box would be shaded like a pillow.
const CREASE: f64 = 50.0;

/// One normal per face corner, faces in mesh order and corners in `Face::corners` order: the mean of
/// the faces around the vertex that are joined by smooth edges, weighted by their angle there.
pub(crate) fn corner_normals(mesh: &PolyMesh) -> Vec<[f32; 3]> {
    let faces = mesh.faces();
    let flat: Vec<DVec3> = faces.iter().map(|f| mesh.face_normal(f)).collect();
    let mut first = Vec::with_capacity(faces.len());
    let mut out = Vec::new();
    for (f, n) in faces.iter().zip(&flat) {
        first.push(out.len());
        out.extend(f.corners().map(|_| n.as_vec3().to_array()));
    }
    let index = |id: FaceId| faces.binary_search_by_key(&id, |f| f.id).unwrap_or(0);
    let adjacency = mesh.adjacency();
    let limit = CREASE.to_radians().cos() - 1e-9;
    for v in mesh.vertices() {
        let around: Vec<usize> = adjacency.vertex_faces(v.id).iter().map(|f| index(*f)).collect();
        if around.len() < 2 {
            continue;
        }
        // Groups of faces joined by smooth edges at this vertex.
        let mut group: Vec<usize> = (0..around.len()).collect();
        for e in adjacency.vertex_edges(v.id) {
            let [a, b] = adjacency.edge_uses(*e) else { continue };
            if mesh.edge(*e).is_none_or(|e| e.hard) {
                continue;
            }
            let place = |f: FaceId| around.iter().position(|i| faces[*i].id == f);
            let (Some(a), Some(b)) = (place(a.face), place(b.face)) else { continue };
            if flat[around[a]].dot(flat[around[b]]) >= limit && group[a] != group[b] {
                let (from, to) = (group[a], group[b]);
                group.iter_mut().filter(|g| **g == from).for_each(|g| *g = to);
            }
        }
        let mut sum = vec![DVec3::ZERO; around.len()];
        let mut size = vec![0; around.len()];
        for (g, f) in group.iter().zip(&around) {
            sum[*g] += flat[*f] * corner_angle(mesh, *f, v.id);
            size[*g] += 1;
        }
        for (g, f) in group.iter().zip(&around) {
            if size[*g] < 2 {
                continue;
            }
            let n = sum[*g].normalize_or(flat[*f]).as_vec3().to_array();
            for (k, _) in faces[*f].corners().enumerate().filter(|(_, c)| c.vertex == v.id) {
                out[first[*f] + k] = n;
            }
        }
    }
    out
}

fn corner_angle(mesh: &PolyMesh, face: usize, v: VertexId) -> f64 {
    let at = |v| mesh.position(v).unwrap_or(DVec3::ZERO);
    for l in &mesh.faces()[face].loops {
        if let Some(i) = l.iter().position(|c| c.vertex == v) {
            let here = at(v);
            let a = at(l[(i + l.len() - 1) % l.len()].vertex) - here;
            let b = at(l[(i + 1) % l.len()].vertex) - here;
            return if a == DVec3::ZERO || b == DVec3::ZERO { 0.0 } else { a.angle_between(b) };
        }
    }
    0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two unit quads folded along the z axis by `degrees`.
    fn fold(degrees: f64) -> PolyMesh {
        let (s, c) = degrees.to_radians().sin_cos();
        let p = [(-1., 0., 0.), (-1., 0., 1.), (0., 0., 1.), (0., 0., 0.), (c, -s, 1.), (c, -s, 0.)];
        let p: Vec<DVec3> = p.into_iter().map(DVec3::from).collect();
        PolyMesh::from_polygons(&p, &[vec![0, 1, 2, 3], vec![3, 2, 4, 5]]).unwrap()
    }

    #[test]
    fn shallow_folds_blend_and_sharp_or_hard_ones_do_not() {
        let smooth = corner_normals(&fold(30.0));
        // Corner 2 of the first face and corner 1 of the second share a vertex.
        assert_eq!(smooth[2], smooth[5]);
        assert_eq!(smooth[0], [0.0, 1.0, 0.0]);
        assert!((smooth[2][0] - 15f32.to_radians().sin()).abs() < 1e-6, "halfway: {:?}", smooth[2]);

        let sharp = corner_normals(&fold(90.0));
        assert_ne!(sharp[2], sharp[5]);
        let mut hard = fold(30.0);
        let v = hard.vertices().iter().map(|v| v.id).collect::<Vec<_>>();
        let e = hard.edge_between(v[2], v[3]).unwrap();
        hard.set_hard(e, true).unwrap();
        assert_eq!(corner_normals(&hard)[2], [0.0, 1.0, 0.0]);
    }
}
