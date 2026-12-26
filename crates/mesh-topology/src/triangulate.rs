use crate::{Face, PolyMesh};
use mesh_core::{DVec2, DVec3};

/// Triangles of a face as indices into `face.corners()` order. Never adds points.
///
/// Used for display, picking, volume and export. The diagonals are not edges of the mesh and must
/// not be shown or selected. Inner loops are not cut out yet: a face with holes returns nothing, so
/// the caller can report it instead of drawing a wrong surface.
pub fn triangulate_face(mesh: &PolyMesh, face: &Face) -> Vec<[usize; 3]> {
    let n = face.outer().len();
    if face.loops.len() != 1 || n < 3 {
        return Vec::new();
    }
    if n == 3 {
        return vec![[0, 1, 2]];
    }
    let p = mesh.face_positions(face);
    let normal = mesh.face_normal(face);
    if normal == DVec3::ZERO {
        return (1..n - 1).map(|i| [0, i, i + 1]).collect();
    }
    let u = normal.any_orthonormal_vector();
    let v = normal.cross(u);
    let q: Vec<DVec2> = p.iter().map(|x| DVec2::new((*x - p[0]).dot(u), (*x - p[0]).dot(v))).collect();
    if n == 4 {
        // Split along the diagonal that keeps both halves upright, the shorter one when both do.
        let ok = |a: usize, b: usize, c: usize| cross(q[a], q[b], q[c]) > 0.0;
        let d02 = ok(0, 1, 2) && ok(0, 2, 3);
        let d13 = ok(1, 2, 3) && ok(1, 3, 0);
        let shorter = p[0].distance_squared(p[2]) <= p[1].distance_squared(p[3]);
        return if d13 && (!d02 || !shorter) { vec![[1, 2, 3], [1, 3, 0]] } else { vec![[0, 1, 2], [0, 2, 3]] };
    }
    ear_clip(&q)
}

fn cross(a: DVec2, b: DVec2, c: DVec2) -> f64 {
    (b - a).perp_dot(c - a)
}

fn ear_clip(q: &[DVec2]) -> Vec<[usize; 3]> {
    let mut ring: Vec<usize> = (0..q.len()).collect();
    let mut out = Vec::with_capacity(q.len() - 2);
    while ring.len() > 3 {
        let n = ring.len();
        let corner = |i: usize| (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
        // Only a corner that does not bulge outward can lie inside an ear; a convex outline has none.
        let inward: Vec<usize> = (0..n).map(corner).filter(|&(a, b, c)| cross(q[a], q[b], q[c]) <= 0.0).map(|t| t.1).collect();
        let is_ear = |i: usize| {
            let (a, b, c) = corner(i);
            cross(q[a], q[b], q[c]) > 0.0
                && !inward.iter().any(|&k| {
                    k != a
                        && k != b
                        && k != c
                        && cross(q[a], q[b], q[k]) >= 0.0
                        && cross(q[b], q[c], q[k]) >= 0.0
                        && cross(q[c], q[a], q[k]) >= 0.0
                })
        };
        // Best-shaped ear first keeps slivers away; a self-crossing outline has none, so take the
        // most convex corner and still finish.
        let quality = |i: usize| {
            let (a, b, c) = corner(i);
            let longest = q[a].distance_squared(q[b]).max(q[b].distance_squared(q[c])).max(q[c].distance_squared(q[a]));
            cross(q[a], q[b], q[c]) / longest.max(f64::MIN_POSITIVE)
        };
        let best = (0..n)
            .filter(|&i| is_ear(i))
            .max_by(|&a, &b| quality(a).total_cmp(&quality(b)))
            .or_else(|| (0..n).max_by(|&a, &b| quality(a).total_cmp(&quality(b))))
            .unwrap_or(0);
        let (a, b, c) = corner(best);
        out.push([a, b, c]);
        ring.remove(best);
    }
    out.push([ring[0], ring[1], ring[2]]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(points: &[(f64, f64)]) -> (f64, usize, bool) {
        let p: Vec<DVec3> = points.iter().map(|(x, y)| DVec3::new(*x, 0.0, -*y)).collect();
        let m = PolyMesh::from_polygons(&p, &[(0..p.len()).collect()]).unwrap();
        let tris = triangulate_face(&m, &m.faces()[0]);
        let mut positive = true;
        let total = tris
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| p[i]);
                let n = (b - a).cross(c - a).y * 0.5;
                positive &= n > 0.0;
                n
            })
            .sum();
        (total, tris.len(), positive)
    }

    #[test]
    fn concave_outlines_are_covered_exactly() {
        let (a, n, positive) = area(&[(0., 0.), (4., 0.), (4., 4.), (2., 1.), (0., 4.)]);
        assert!((a - 10.0).abs() < 1e-12 && n == 3 && positive);
        // An arrow-head quad has only one legal diagonal.
        let (a, n, positive) = area(&[(0., 0.), (2., 1.), (4., 0.), (2., 4.)]);
        assert!((a - 6.0).abs() < 1e-12 && n == 2 && positive);
        let (a, _, positive) = area(&[(2., 1.), (4., 0.), (2., 4.), (0., 0.)]);
        assert!((a - 6.0).abs() < 1e-12 && positive);
    }
}
