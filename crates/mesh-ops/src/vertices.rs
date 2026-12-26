use crate::work::{
    Fan, Stop, at, crease, finish, finish_with_notes, keeps_shape, mm, plain_face, refuse, reloop, shared_uv, stops, unchanged,
    unique, uv_at, weld,
};
use crate::{IdMap, OpError, OpOutput, OpResult, require};
use mesh_core::{ComponentId, DAffine3, DVec3, FaceId, VertexId};
use mesh_topology::{PolyMesh, vertices_of};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Applies `m` (shape space) to the vertices, scaled by a per-vertex weight for soft selection.
/// `weights` is empty (all 1) or as long as `vertices`. Winding is never changed.
pub fn transform_vertices(mesh: &PolyMesh, vertices: &[VertexId], m: &DAffine3, weights: &[f64]) -> OpResult {
    require(mesh, vertices, "select vertices")?;
    if !m.is_finite() {
        return Err(OpError::bad("transform", "is not finite"));
    }
    if !weights.is_empty() && weights.len() != vertices.len() {
        return Err(OpError::bad("weights", "must match the vertices"));
    }
    let mut out = mesh.clone();
    for (i, v) in vertices.iter().enumerate() {
        if let Some(p) = mesh.position(*v) {
            let moved = m.transform_point3(p);
            let w = weights.get(i).copied().unwrap_or(1.0);
            // Exact at full weight, so a move and its inverse cancel as well as they can.
            out.set_position(*v, if w == 1.0 { moved } else { p.lerp(moved, w) })?;
        }
    }
    Ok(OpOutput::new(out, IdMap::default(), Vec::new()))
}

/// Deletes faces, and every face around the listed edges and vertices, leaving the shell open.
/// Edges and vertices that only served deleted faces go with them.
pub fn delete_components(mesh: &PolyMesh, components: &[ComponentId]) -> OpResult {
    require(mesh, components, "select something to delete")?;
    let adj = mesh.adjacency();
    let mut faces: BTreeSet<FaceId> = BTreeSet::new();
    let mut candidates: BTreeSet<ComponentId> = components.iter().copied().collect();
    for c in components {
        match *c {
            ComponentId::Face(f) => {
                faces.insert(f);
            }
            ComponentId::Edge(e) => faces.extend(adj.edge_uses(e).iter().map(|u| u.face)),
            ComponentId::Vertex(v) => {
                faces.extend(adj.vertex_faces(v));
                candidates.extend(adj.vertex_edges(v).iter().map(|e| ComponentId::from(*e)));
            }
        }
    }
    for f in faces.iter().filter_map(|f| mesh.face(*f)) {
        candidates.extend(f.corners().flat_map(|c| [ComponentId::Edge(c.edge), ComponentId::Vertex(c.vertex)]));
    }
    candidates.extend(vertices_of(mesh, candidates.iter().copied()).into_iter().map(ComponentId::from));
    let mut out = mesh.clone();
    out.remove_faces(|f| faces.contains(&f.id));
    out.remove_unused(|c| candidates.contains(&c));
    Ok(OpOutput::new(out, IdMap::default(), Vec::new()))
}

/// Welds vertices closer than `distance` metres. An empty list means the whole mesh. Merged
/// vertices map to the survivor (the lowest id of each cluster), which moves to the middle of its
/// cluster. A cluster reaches `distance` from its lowest vertex, so a chain of close vertices does not
/// melt into one.
pub fn merge_vertices(mesh: &PolyMesh, vertices: &[VertexId], distance: f64) -> OpResult {
    if !(distance.is_finite() && distance >= 0.0) {
        return Err(OpError::bad("distance", "must not be negative"));
    }
    mesh.require(vertices.iter().map(|v| (*v).into()))?;
    let mut ids: Vec<VertexId> =
        if vertices.is_empty() { mesh.vertices().iter().map(|v| v.id).collect() } else { vertices.to_vec() };
    ids.sort();
    ids.dedup();
    // Cells as large as the distance: everything close lies in the 27 cells around. At distance 0
    // the cell is the exact position (adding 0.0 makes -0.0 and 0.0 the same).
    let cell = |p: DVec3| -> [i64; 3] {
        p.to_array().map(|x| if distance > 0.0 { (x / distance).floor() as i64 } else { (x + 0.0).to_bits() as i64 })
    };
    let steps: &[i64] = if distance > 0.0 { &[-1, 0, 1] } else { &[0] };
    let around: Vec<[i64; 3]> =
        steps.iter().flat_map(|x| steps.iter().flat_map(move |y| steps.iter().map(move |z| [*x, *y, *z]))).collect();
    let mut survivors: HashMap<[i64; 3], Vec<(VertexId, DVec3)>> = HashMap::new();
    let mut clusters: BTreeMap<VertexId, Vec<DVec3>> = BTreeMap::new();
    let mut target = HashMap::new();
    for v in ids {
        let p = mesh.position(v).unwrap_or_default();
        let c = cell(p);
        let mut best: Option<(f64, VertexId)> = None;
        for step in &around {
            let near = std::array::from_fn(|k| c[k].saturating_add(step[k]));
            for (s, q) in survivors.get(&near).into_iter().flatten() {
                let d = p.distance(*q);
                if d <= distance && best.is_none_or(|b| (d, *s) < b) {
                    best = Some((d, *s));
                }
            }
        }
        if let Some((_, s)) = best {
            target.insert(v, s);
            clusters.entry(s).or_default().push(p);
        } else {
            survivors.entry(c).or_default().push((v, p));
        }
    }
    if target.is_empty() {
        return Ok(unchanged(mesh, format!("No two vertices are closer than {}", mm(distance))));
    }
    let middle = |(s, rest): (&VertexId, &Vec<DVec3>)| {
        let own = mesh.position(*s).unwrap_or_default();
        // Exact for vertices that coincide already.
        (*s, own + rest.iter().map(|p| *p - own).sum::<DVec3>() / (rest.len() + 1) as f64)
    };
    let positions: Vec<_> = clusters.iter().map(middle).collect();
    let (out, map) = weld(mesh, &target, &positions)?;
    let what = format!("Merged {} into {}", count(target.len() + clusters.len()), clusters.len());
    welded(mesh, out, map, clusters.into_keys(), what)
}

fn count(n: usize) -> String {
    mesh_core::ComponentKind::Vertex.count_label(n)
}

fn welded(mesh: &PolyMesh, out: PolyMesh, map: IdMap, keep: impl Iterator<Item = VertexId>, what: String) -> OpResult {
    let mut r = finish_with_notes(mesh, out, map, Vec::new())?;
    r.select = keep.filter(|v| r.mesh.vertex(*v).is_some()).map(ComponentId::from).collect();
    let lost = mesh.faces().iter().filter(|f| r.mesh.face(f.id).is_none()).count();
    let select = r.select.clone();
    let r = r.with_note(what, select);
    Ok(if lost > 0 { r.with_note(format!("{lost} face(s) collapsed and are gone"), Vec::new()) } else { r })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeTarget {
    Center,
    First,
    Last,
}

/// Merges all listed vertices into one, regardless of distance. `Center` keeps the lowest id.
pub fn merge_to(mesh: &PolyMesh, vertices: &[VertexId], target: MergeTarget) -> OpResult {
    require(mesh, vertices, "select vertices")?;
    let all = unique(vertices.iter().copied());
    let [first, .., last] = all[..] else {
        return Err(OpError::EmptyInput("select at least two vertices of one mesh"));
    };
    let place = |v: VertexId| mesh.position(v).unwrap_or_default();
    let (keep, position) = match target {
        MergeTarget::First => (first, place(first)),
        MergeTarget::Last => (last, place(last)),
        MergeTarget::Center => {
            let sum: DVec3 = all.iter().map(|v| place(*v)).sum();
            (all.iter().copied().min().unwrap_or(first), sum / all.len() as f64)
        }
    };
    let targets = all.iter().filter(|v| **v != keep).map(|v| (*v, keep)).collect();
    let (out, map) = weld(mesh, &targets, &[(keep, position)])?;
    welded(mesh, out, map, std::iter::once(keep), format!("Merged {} into 1", count(all.len())))
}

/// Replaces each vertex by a face cut `width` metres along its edges. The new faces are selected. The
/// corner of an open sheet is cut off, which makes no face.
pub fn bevel_vertices(mesh: &PolyMesh, vertices: &[VertexId], width: f64) -> OpResult {
    require(mesh, vertices, "select vertices")?;
    if !(width.is_finite() && width > 0.0) {
        return Err(OpError::bad("width", "must be greater than zero"));
    }
    let chosen: BTreeSet<VertexId> = vertices.iter().copied().collect();
    let place = |v: VertexId| mesh.position(v).unwrap_or_default();
    let mut fans = Vec::new();
    let mut limit = f64::INFINITY;
    let mut tight = BTreeSet::new();
    for v in &chosen {
        let fan = Fan::require(mesh, *v)?;
        if fan.closed && fan.edges.len() < 3 {
            return refuse("Only two edges meet here, so there is no corner to cut", vec![(*v).into()]);
        }
        for e in fan.edges.iter().filter_map(|e| mesh.edge(*e)) {
            let other = e.other(*v);
            let room = place(*v).distance(place(other)) * if chosen.contains(&other) { 0.5 } else { 1.0 };
            limit = limit.min(room);
            if width >= room {
                tight.insert(*v);
            }
        }
        fans.push((*v, fan));
    }
    if !tight.is_empty() {
        let tight: Vec<VertexId> = tight.into_iter().collect();
        let why = format!("The width is too large at {}; the limit is {}", count(tight.len()), mm(limit * (1.0 - 1e-9)));
        return refuse(why, at(&tight));
    }
    let mut out = mesh.clone();
    let mut map = IdMap::default();
    let mut lists: BTreeMap<FaceId, HashMap<VertexId, Vec<Stop>>> = BTreeMap::new();
    let mut caps: Vec<(Vec<Stop>, u32)> = Vec::new();
    for (v, fan) in &fans {
        let mut points = Vec::new();
        for e in fan.edges.iter().filter_map(|e| mesh.edge(*e)) {
            let p = place(*v) + (place(e.other(*v)) - place(*v)).normalize() * width;
            points.push((out.add_vertex(p), p));
        }
        let smooth = shared_uv(mesh, *v).is_some();
        let mut cap: Vec<Stop> = points.iter().map(|p| (p.0, None)).collect();
        for (i, f) in fan.faces.iter().enumerate() {
            let Some(face) = mesh.face(*f) else { continue };
            let stop = |k: usize| (points[k].0, uv_at(mesh, face, points[k].1));
            let (leaving, arriving) = (stop(i), stop(fan.next(i)));
            if smooth {
                cap[i] = leaving;
                cap[fan.next(i)] = arriving;
            }
            lists.entry(*f).or_default().insert(*v, vec![arriving, leaving]);
        }
        map.vertices.insert(*v, points.iter().map(|p| p.0).collect());
        if cap.len() >= 3 {
            caps.push((cap, mesh.face(fan.faces[0]).map_or(0, |f| f.material)));
        }
    }
    for (f, mut at_vertex) in lists {
        let face = plain_face(mesh, f)?;
        let ring: Vec<Vec<Stop>> = stops(face).into_iter().map(|s| at_vertex.remove(&s.0).unwrap_or_else(|| vec![s])).collect();
        let points: Vec<Vec<DVec3>> =
            ring.iter().map(|l| l.iter().map(|s| out.position(s.0).unwrap_or_default()).collect()).collect();
        if !keeps_shape(&mesh.face_positions(face), &points, mesh.face_normal(face)) {
            return refuse("The width is too large for this face", vec![f.into()]);
        }
        reloop(&mut out, &mut map, face, &ring)?;
    }
    let mut new = Vec::new();
    for (cap, material) in caps {
        new.push(out.add_face_with(&cap, material)?);
    }
    let select = if new.is_empty() { map.vertices.values().flatten().map(|v| (*v).into()).collect() } else { at(&new) };
    let mut r = finish(mesh, out, map, select)?;
    crease(mesh, &mut r, &new)?;
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Primitive;

    fn cube() -> PolyMesh {
        Primitive::Box { width: 1.0, height: 1.0, depth: 1.0, sub_width: 1, sub_height: 1, sub_depth: 1 }.build().unwrap()
    }

    #[test]
    fn deleting_by_domain() {
        let m = cube();
        let count = |c: ComponentId| {
            let r = delete_components(&m, &[c]).unwrap().mesh;
            (r.vertices().len(), r.edges().len(), r.faces().len())
        };
        assert_eq!(count(FaceId(1).into()), (8, 12, 5));
        assert_eq!(count(m.edges()[0].id.into()), (8, 11, 4));
        assert_eq!(count(VertexId(1).into()), (7, 9, 3));
        let all = delete_components(&m, &m.component_ids(mesh_core::ComponentKind::Face)).unwrap();
        assert!(all.mesh.is_empty());
        assert!(delete_components(&m, &[FaceId(77).into()]).is_err());
    }

    #[test]
    fn weighted_moves() {
        let m = cube();
        let t = DAffine3::from_translation(DVec3::X);
        let r = transform_vertices(&m, &[VertexId(1), VertexId(2)], &t, &[1.0, 0.5]).unwrap().mesh;
        let dx = |i| r.position(VertexId(i)).unwrap().x - m.position(VertexId(i)).unwrap().x;
        assert_eq!((dx(1), dx(2), dx(3)), (1.0, 0.5, 0.0));
    }
}
