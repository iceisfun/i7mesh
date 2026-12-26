use crate::work::{
    Fan, Stop, at, corner_uv, crease, finish, keeps_shape, largest, lerp_uv, mm, opposite_uses, plain_face, refuse, reloop,
    shared_uv, stops, unique, uv_at, whole,
};
use crate::{IdMap, OpError, OpResult, require};
use mesh_core::{ComponentKind, DVec2, DVec3, EdgeId, FaceId, VertexId};
use mesh_topology::PolyMesh;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BevelEdges {
    /// How far the neighbouring faces step back from the edge, measured in each face at right angles
    /// to the edge, metres.
    pub width: f64,
    /// 1 makes a flat chamfer, more a rounded edge.
    pub segments: u32,
}

/// A vertex of the result: `vertex + direction * width`. All of the bevel scales with the width, so a
/// width can be tried without building anything.
struct Point {
    vertex: VertexId,
    direction: DVec3,
    /// The old vertex itself, which may move, and not a new one.
    old: bool,
}

/// Index into the list of points.
type P = usize;

/// What happens at one vertex.
struct Corner {
    /// What replaces the vertex in each face around it, in the direction of the face.
    in_face: BTreeMap<FaceId, Vec<P>>,
    /// Outline of the face that closes the corner, when it needs one.
    cap: Vec<P>,
    /// Middle of a rounded cap.
    hub: Option<P>,
    /// The first face of the fan; the cap takes its material.
    face: FaceId,
}

/// Cross-section of the bevel of an edge at one of its ends, from the face that arrives there along
/// the edge to the face that leaves along it.
type Profiles = HashMap<(EdgeId, VertexId), Vec<P>>;

/// Replaces interior edges by a strip of faces, and the corners where they meet by a face. The strips
/// and corners are selected. A width beyond the local clearance is an error naming the corners and the
/// largest valid width.
pub fn bevel_edges(mesh: &PolyMesh, edges: &[EdgeId], p: &BevelEdges) -> OpResult {
    require(mesh, edges, "select edges")?;
    if !(p.width.is_finite() && p.width > 0.0) {
        return Err(OpError::bad("width", "must be greater than zero"));
    }
    let width = p.width;
    let segments = whole("segments", p.segments, 100)? as usize;
    let adj = mesh.adjacency();
    let chosen: BTreeSet<EdgeId> = edges.iter().copied().collect();
    let open: Vec<EdgeId> = chosen.iter().copied().filter(|e| opposite_uses(adj.edge_uses(*e)).is_none()).collect();
    if !open.is_empty() {
        return refuse("Only an edge between two faces with the same outside can be beveled", at(&open));
    }

    let mut points: Vec<Point> = Vec::new();
    let mut profiles = Profiles::new();
    let mut corners: BTreeMap<VertexId, Corner> = BTreeMap::new();
    let ends: BTreeSet<VertexId> = chosen.iter().filter_map(|e| mesh.edge(*e)).flat_map(|e| e.v).collect();
    for v in &ends {
        corners.insert(*v, plan_corner(mesh, *v, &chosen, segments, &mut points, &mut profiles)?);
    }

    // Every face that loses a corner, with the lists that replace its corners.
    let faces: BTreeSet<FaceId> = corners.values().flat_map(|c| c.in_face.keys()).copied().collect();
    let place = |v: VertexId| mesh.position(v).unwrap_or_default();
    let point_at = |i: P, width: f64| place(points[i].vertex) + points[i].direction * width;
    let broken = |width: f64| -> Vec<FaceId> {
        let fails = |f: &&FaceId| {
            let Some(face) = mesh.face(**f) else { return false };
            let new: Vec<Vec<DVec3>> = (face.outer().iter())
                .map(|c| match corners.get(&c.vertex).and_then(|k| k.in_face.get(f)) {
                    Some(l) => l.iter().map(|i| point_at(*i, width)).collect(),
                    None => vec![place(c.vertex)],
                })
                .collect();
            !keeps_shape(&mesh.face_positions(face), &new, mesh.face_normal(face))
        };
        faces.iter().filter(fails).copied().collect()
    };
    let too_tight = broken(p.width);
    if !too_tight.is_empty() {
        let most = largest(p.width, |w| broken(w).is_empty());
        let near = too_tight.iter().filter_map(|f| mesh.face(*f)).flat_map(|f| f.vertices().collect::<Vec<_>>());
        let near: Vec<VertexId> = near.filter(|v| ends.contains(v)).collect::<BTreeSet<_>>().into_iter().collect();
        let why = if most > p.width * 1e-9 {
            format!(
                "The bevel is too wide at {}; the largest valid width is {}",
                ComponentKind::Vertex.count_label(near.len()),
                mm(most)
            )
        } else {
            "There is no room for a bevel of any width here".to_owned()
        };
        return refuse(why, at(&near));
    }

    let mut out = mesh.clone();
    let mut map = IdMap::default();
    let mut ids: Vec<VertexId> = Vec::with_capacity(points.len());
    for (i, p) in points.iter().enumerate() {
        ids.push(if p.old {
            // One that ends up unused is removed with its edges.
            out.set_position(p.vertex, point_at(i, width))?;
            p.vertex
        } else {
            out.add_vertex(point_at(i, width))
        });
    }
    let position = |i: P| point_at(i, width);
    for f in &faces {
        let face = plain_face(mesh, *f)?;
        let ring: Vec<Vec<Stop>> = (stops(face).into_iter())
            .map(|s| match corners.get(&s.0).and_then(|k| k.in_face.get(f)) {
                Some(l) => l.iter().map(|i| (ids[*i], uv_at(mesh, face, position(*i)))).collect(),
                None => vec![s],
            })
            .collect();
        reloop(&mut out, &mut map, face, &ring)?;
    }

    let mut new: Vec<FaceId> = Vec::new();
    // The two long sides of every strip.
    let mut rails: Vec<EdgeId> = Vec::new();
    for e in &chosen {
        let Some(edge) = mesh.edge(*e) else { continue };
        let [u, w] = edge.v;
        // The face that walks the edge from u to w, and the one that comes back.
        let uses = adj.edge_uses(*e);
        let (a, b) = if uses[0].forward { (uses[0].face, uses[1].face) } else { (uses[1].face, uses[0].face) };
        let (Some(a), Some(b)) = (mesh.face(a), mesh.face(b)) else { continue };
        // Both from the side of `a` to the side of `b`.
        let near: Vec<P> = profiles[&(*e, u)].iter().rev().copied().collect();
        let far = &profiles[&(*e, w)];
        let continuous = [u, w].iter().all(|v| match (corner_uv(mesh, a.id, *v), corner_uv(mesh, b.id, *v)) {
            (Some(x), Some(y)) => x.abs_diff_eq(y, 1e-9),
            _ => false,
        });
        let uv = |line: &[P], i: usize| -> Option<DVec2> {
            if !continuous {
                return None;
            }
            lerp_uv(uv_at(mesh, a, position(line[0])), uv_at(mesh, b, position(line[segments])), i as f64 / segments as f64)
        };
        for i in 0..segments {
            let quad = [
                (ids[far[i]], uv(far, i)),
                (ids[near[i]], uv(&near, i)),
                (ids[near[i + 1]], uv(&near, i + 1)),
                (ids[far[i + 1]], uv(far, i + 1)),
            ];
            let mut ring: Vec<Stop> = Vec::new();
            for s in quad {
                if ring.iter().all(|r| r.0 != s.0) {
                    ring.push(s);
                }
            }
            if ring.len() >= 3 {
                new.push(out.add_face_with(&ring, a.material)?);
            }
        }
        let sides = [0, segments].map(|i| out.edge_between(ids[near[i]], ids[far[i]]));
        let sides = unique(sides.into_iter().flatten());
        rails.extend(&sides);
        map.edges.insert(*e, sides);
    }
    for (v, corner) in &corners {
        let kept = corner.in_face.values().flatten().any(|i| ids[*i] == *v);
        if !kept {
            map.vertices.insert(*v, unique(corner.in_face.values().flatten().map(|i| ids[*i])));
        }
        if corner.cap.is_empty() {
            continue;
        }
        let flat_uv = shared_uv(mesh, *v).and(mesh.face(corner.face));
        let stop = |i: P| (ids[i], flat_uv.and_then(|f| uv_at(mesh, f, position(i))));
        let material = mesh.face(corner.face).map_or(0, |f| f.material);
        let ring: Vec<Stop> = corner.cap.iter().map(|i| stop(*i)).collect();
        match corner.hub {
            None => new.push(out.add_face_with(&ring, material)?),
            Some(hub) => {
                for i in 0..ring.len() {
                    new.push(out.add_face_with(&[ring[i], ring[(i + 1) % ring.len()], stop(hub)], material)?);
                }
            }
        }
    }

    let mut r = finish(mesh, out, map, at(&new))?;
    for e in &rails {
        r.mesh.set_hard(*e, false)?;
    }
    crease(mesh, &mut r, &new)?;
    if segments > 1 {
        // Rounded: smooth across the strips and into the faces beside them, creased at open ends.
        let made: BTreeSet<FaceId> = new.iter().copied().collect();
        let after = r.mesh.adjacency();
        let within = |e: &EdgeId| after.edge_uses(*e).iter().all(|u| made.contains(&u.face));
        let inner: Vec<EdgeId> =
            r.mesh.edges().iter().map(|e| e.id).filter(|e| !after.edge_uses(*e).is_empty() && within(e)).collect();
        for e in inner.iter().chain(&rails) {
            r.mesh.set_hard(*e, false)?;
        }
    }
    Ok(r)
}

/// The size of the middle point of a rounded corner relative to the mean of its outline: exact for a
/// corner of a box, where it puts the point on the sphere.
const HUB: f64 = 1.0 - 0.366_025_403_784_438_6;

fn plan_corner(
    mesh: &PolyMesh,
    v: VertexId,
    chosen: &BTreeSet<EdgeId>,
    segments: usize,
    points: &mut Vec<Point>,
    profiles: &mut Profiles,
) -> Result<Corner, OpError> {
    let fan = Fan::require(mesh, v)?;
    let here = mesh.position(v).unwrap_or_default();
    let along: Vec<DVec3> = (fan.edges.iter().filter_map(|e| mesh.edge(*e)))
        .map(|e| (mesh.position(e.other(v)).unwrap_or_default() - here).normalize_or_zero())
        .collect();
    let normals: Vec<DVec3> = (fan.faces.iter()).map(|f| mesh.face(*f).map_or(DVec3::ZERO, |f| mesh.face_normal(f))).collect();
    if along.contains(&DVec3::ZERO) || normals.contains(&DVec3::ZERO) {
        return refuse("A face without area or an edge without length meets this vertex", vec![v.into()]);
    }
    let beveled: Vec<bool> = fan.edges.iter().map(|e| chosen.contains(e)).collect();
    let bevels = beveled.iter().filter(|b| **b).count();
    points.push(Point { vertex: v, direction: DVec3::ZERO, old: true });
    let itself = points.len() - 1;
    let mut add = |direction: DVec3| {
        points.push(Point { vertex: v, direction, old: false });
        points.len() - 1
    };

    // Unit step into face `i`, away from its leaving or arriving edge.
    let into_from_leaving = |i: usize| normals[i].cross(along[i]).normalize_or_zero();
    let into_from_arriving = |i: usize| -normals[i].cross(along[fan.next(i)]).normalize_or_zero();

    let tapers = fan.closed && fan.edges.len() == 2 && bevels == 1;
    // Points on the edges that stay, next to a beveled one.
    let mut on_edge: Vec<Option<P>> = vec![None; fan.edges.len()];
    for i in (0..fan.edges.len()).filter(|i| !beveled[*i] && !tapers) {
        let mut slopes = Vec::new();
        if i < fan.faces.len() && beveled[fan.next(i)] {
            slopes.push(along[i].dot(into_from_arriving(i)));
        }
        let before = if i > 0 { Some(i - 1) } else { fan.closed.then(|| fan.faces.len() - 1) };
        if let Some(k) = before.filter(|k| beveled[*k]) {
            slopes.push(along[i].dot(into_from_leaving(k)));
        }
        if slopes.is_empty() {
            continue;
        }
        if slopes.iter().any(|s| *s < 1e-3) {
            let why = "The edge beside the bevel runs in line with it or away from it here, so the bevel has no side to end on";
            return refuse(why, vec![v.into()]);
        }
        // A seam in a flat face, such as between the pieces around a drilled hole, does not bend the bevel:
        // the seam gives way and not the outline.
        if let (Some(k), true) = (before.filter(|k| beveled[*k]), slopes.len() == 2)
            && normals[k].dot(normals[i]) > 1.0 - 1e-12
        {
            let (a, b) = (into_from_leaving(k), into_from_arriving(i));
            if a.dot(b) > 1e-9 - 1.0 {
                on_edge[i] = Some(add((a + b) / (1.0 + a.dot(b))));
                continue;
            }
        }
        on_edge[i] = Some(add(along[i] * (slopes.iter().map(|s| 1.0 / s).sum::<f64>() / slopes.len() as f64)));
    }

    // Per face: from the arriving to the leaving edge.
    let mut lists: Vec<Vec<P>> = Vec::with_capacity(fan.faces.len());
    for i in 0..fan.faces.len() {
        let k = fan.next(i);
        lists.push(if tapers {
            vec![itself]
        } else if beveled[i] && beveled[k] {
            let (a, b) = (into_from_leaving(i), into_from_arriving(i));
            if a.dot(b) <= 1e-9 - 1.0 {
                return refuse("The two beveled edges fold back on each other here", vec![v.into()]);
            }
            vec![add((a + b) / (1.0 + a.dot(b)))]
        } else {
            let (arriving, leaving) = (on_edge[k], on_edge[i]);
            // The vertex itself stays where an edge ends that nothing moved.
            let middle = (arriving.is_none() || leaving.is_none()) && !beveled[i] && !beveled[k];
            arriving.into_iter().chain(middle.then_some(itself)).chain(leaving).collect()
        });
    }

    // Around the vertex, counter-clockwise: the points, each with the beveled edge that follows it.
    let mut outline: Vec<(P, Option<usize>)> = Vec::new();
    for (i, list) in lists.iter().enumerate() {
        for p in list.iter().rev() {
            if outline.last() != Some(&(*p, None)) {
                outline.push((*p, None));
            }
        }
        let crossed = if fan.closed || i + 1 < fan.faces.len() { Some(fan.next(i)) } else { None };
        if let (Some(e), Some(last)) = (crossed.filter(|e| beveled[*e]), outline.last_mut()) {
            last.1 = Some(e);
        }
    }
    if outline.len() > 1 && outline.last() == outline.first().map(|f| (f.0, None)).as_ref() {
        outline.pop();
    }
    if outline.iter().filter(|p| p.0 == itself).count() > 1 && !tapers {
        return refuse("Too many edges meet between the beveled ones at this vertex", vec![v.into()]);
    }

    // Where the vertex stays between the ends of a strip and the edges beyond, it makes way: along the
    // one edge that is left, or into the open when it would lie on the line between its neighbours.
    if let Some(n) = outline.iter().position(|p| p.0 == itself).filter(|_| !tapers) {
        let len = outline.len();
        let beside = [outline[(n + len - 1) % len].0, outline[(n + 1) % len].0].map(|p| points[p].direction.normalize_or_zero());
        let beyond: Vec<DVec3> =
            (0..fan.edges.len()).filter(|i| !beveled[*i] && on_edge[*i].is_none()).map(|i| along[i]).collect();
        if (fan.closed && beyond.len() == 1) || beside[0].dot(beside[1]) < 1e-6 - 1.0 {
            points[itself].direction = beyond.iter().sum::<DVec3>().normalize_or_zero();
        }
    }

    // Half of the turn between the two faces of edge `e`; the arc of a rounded bevel spans it.
    let half_turn = |e: usize| {
        let before = if e > 0 { e - 1 } else { fan.faces.len() - 1 };
        normals[before].angle_between(normals[e]) * 0.5
    };
    let shared = bevels == 2 && outline.len() == 2;
    let mut cap: Vec<P> = Vec::new();
    let mut first_arc: Option<Vec<P>> = None;
    for (n, (from, crossed)) in outline.iter().enumerate() {
        cap.push(*from);
        let Some(e) = *crossed else { continue };
        let to = outline[(n + 1) % outline.len()].0;
        let inner: Vec<P> = if tapers {
            vec![itself; segments - 1]
        } else if let (true, Some(arc)) = (shared, &first_arc) {
            // The strips on both sides meet in the same line.
            arc.iter().rev().copied().collect()
        } else {
            let (a, b) = (points[*from].direction, points[to].direction);
            // Where the two faces meet in the plane of this cross-section.
            let ridge = if shared || bevels == 1 { DVec3::ZERO } else { along[e] * ((a + b).dot(along[e]) * 0.5) };
            let turn = if shared {
                let both: Vec<f64> = outline.iter().filter_map(|o| o.1).map(half_turn).collect();
                both.iter().sum::<f64>() / both.len() as f64
            } else {
                half_turn(e)
            };
            (1..segments)
                .map(|i| {
                    points.push(Point { vertex: v, direction: arc(a, ridge, b, turn, i as f64 / segments as f64), old: false });
                    points.len() - 1
                })
                .collect()
        };
        if first_arc.is_none() {
            first_arc = Some(inner.clone());
        }
        cap.extend(&inner);
        profiles.insert((fan.edges[e], v), std::iter::once(*from).chain(inner).chain([to]).collect());
    }

    let mut corner = Corner { in_face: BTreeMap::new(), cap: Vec::new(), hub: None, face: fan.faces[0] };
    if outline.len() >= 3 {
        if segments > 1 && bevels > 1 && !outline.iter().any(|p| p.0 == itself) {
            let mean = outline.iter().map(|p| points[p.0].direction).sum::<DVec3>() / outline.len() as f64;
            points.push(Point { vertex: v, direction: mean * HUB, old: false });
            corner.hub = Some(points.len() - 1);
        }
        corner.cap = cap;
    } else if bevels == 1 && fan.closed && !tapers {
        // The end of the strip lies in the one face across, which takes the arc into its outline.
        if let (Some(arc), Some(list)) = (first_arc, lists.iter_mut().find(|l| l.len() == 2)) {
            list.splice(1..1, arc);
        }
    }
    corner.in_face = fan.faces.iter().copied().zip(lists).collect();
    Ok(corner)
}

/// A point of the arc from `a` to `b` that is tangent to the lines through `ridge`: a circle when both
/// are equally far from it, otherwise the matching part of an ellipse. `half_turn` is half the angle
/// that the arc turns through.
fn arc(a: DVec3, ridge: DVec3, b: DVec3, half_turn: f64, t: f64) -> DVec3 {
    // Even steps of angle, as the parameter of a rational curve of second degree.
    let u = if half_turn > 1e-6 { 0.5 + 0.5 * ((2.0 * t - 1.0) * half_turn * 0.5).tan() / (half_turn * 0.5).tan() } else { t };
    let (wa, wr, wb) = ((1.0 - u) * (1.0 - u), 2.0 * u * (1.0 - u) * half_turn.cos(), u * u);
    (a * wa + ridge * wr + b * wb) / (wa + wr + wb)
}
