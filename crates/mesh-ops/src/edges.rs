use crate::work::{
    Fan, Groups, Stop, at, corner_uv, crease, finish, opposite_uses, plain_face, refuse, split_all, split_face, stops, unchanged,
    unique, weld, whole,
};
use crate::{IdMap, OpError, OpOutput, OpResult, require};
use mesh_core::{ComponentId, DVec2, DVec3, EdgeId, FaceId, VertexId};
use mesh_topology::{PolyMesh, TopoError, boundary_edges, ring_quads};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Extrudes open edges into new faces, moved by `translate` in shape space. The outer edges are
/// selected.
pub fn extrude_edges(mesh: &PolyMesh, edges: &[EdgeId], translate: DVec3, divisions: u32) -> OpResult {
    require(mesh, edges, "select edges")?;
    if !translate.is_finite() {
        return Err(OpError::bad("translate", "is not finite"));
    }
    let divisions = whole("divisions", divisions, 1000)?;
    let adj = mesh.adjacency();
    let edges = unique(edges.iter().copied());
    let closed: Vec<EdgeId> = edges.iter().copied().filter(|e| !adj.is_border(*e)).collect();
    if !closed.is_empty() {
        return refuse("Only open edges, with one face, can be extruded", at(&closed));
    }
    let mut out = mesh.clone();
    // Where two borders touch in a vertex, each gets its own copy.
    let mut layers: HashMap<(VertexId, FaceId), Vec<VertexId>> = HashMap::new();
    let mut walls = Vec::new();
    let mut select = Vec::new();
    for e in edges {
        let Some(face) = mesh.face(adj.edge_uses(e)[0].face) else { continue };
        let ring = stops(face);
        let i = face.outer().iter().position(|c| c.edge == e).ok_or(TopoError::HasHoles(face.id))?;
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        let mut column = |v: VertexId| {
            let fans = mesh.vertex_fans(v);
            let fan = fans.iter().find(|f| f.contains(&face.id)).map_or(face.id, |f| f[0]);
            let base = mesh.position(v).unwrap_or_default();
            let build = || {
                let up = (1..=divisions).map(|d| out.add_vertex(base + translate * (f64::from(d) / f64::from(divisions))));
                std::iter::once(v).chain(up).collect::<Vec<_>>()
            };
            layers.entry((v, fan)).or_insert_with(build).clone()
        };
        let (ca, cb) = (column(a.0), column(b.0));
        for d in 0..divisions as usize {
            let quad = [(cb[d], b.1), (ca[d], a.1), (ca[d + 1], a.1), (cb[d + 1], b.1)];
            walls.push(out.add_face_with(&quad, face.material)?);
        }
        select.extend(ca.last().zip(cb.last()).and_then(|(a, b)| out.edge_between(*a, *b)).map(ComponentId::from));
    }
    let mut r = finish(mesh, out, IdMap::default(), select)?;
    crease(mesh, &mut r, &walls)?;
    Ok(r)
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BridgeEdges {
    pub divisions: u32,
    /// Shifts the correspondence of two closed loops by this many vertices.
    pub twist: i32,
}

/// Joins two open strips or closed borders of equal edge count. The new faces are selected.
pub fn bridge_edges(mesh: &PolyMesh, edges: &[EdgeId], p: &BridgeEdges) -> OpResult {
    require(mesh, edges, "select two borders")?;
    let divisions = whole("divisions", p.divisions, 1000)?;
    let edges = unique(edges.iter().copied());
    let chains = border_chains(mesh, &edges)?;
    let [a, b] = &chains[..] else {
        return refuse(format!("Select two borders to bridge; this is {}", chains.len()), at(&edges));
    };
    if a.closed != b.closed || a.points.len() != b.points.len() {
        let size = |c: &Chain| format!("{} {} edges", if c.closed { "a loop of" } else { "a strip of" }, c.edges());
        return refuse(format!("The borders do not match: {} and {}", size(a), size(b)), at(&edges));
    }
    if !a.closed && p.twist != 0 {
        return Err(OpError::bad("twist", "applies to closed borders only"));
    }
    let n = a.points.len();
    let place = |v: VertexId| mesh.position(v).unwrap_or_default();
    // Both run along their own faces, so the new faces need them against each other.
    let shift = if a.closed {
        let cost =
            |s: usize| -> f64 { (0..n).map(|i| place(a.points[i].0).distance_squared(place(b.points[(s + n - i) % n].0))).sum() };
        let best = (0..n).min_by(|x, y| cost(*x).total_cmp(&cost(*y))).unwrap_or(0);
        (best as i64 + i64::from(p.twist)).rem_euclid(n as i64) as usize
    } else {
        n - 1
    };
    let mut out = mesh.clone();
    let columns: Vec<Vec<VertexId>> = (0..n)
        .map(|i| {
            let (from, to) = (a.points[i].0, b.points[(shift + n - i) % n].0);
            let (p, q) = (place(from), place(to));
            let inner = (1..divisions).map(|d| f64::from(d) / f64::from(divisions));
            let inner: Vec<_> = if from == to {
                vec![from; divisions as usize - 1]
            } else {
                inner.map(|t| out.add_vertex(p.lerp(q, t))).collect()
            };
            std::iter::once(from).chain(inner).chain([to]).collect()
        })
        .collect();
    let mut new = Vec::new();
    for i in 0..a.edges() {
        let (c, d) = (&columns[i], &columns[(i + 1) % n]);
        for k in 0..divisions as usize {
            // Strips that share an end taper to it.
            let mut ring = unique([d[k], c[k], c[k + 1], d[k + 1]]);
            if ring.len() < 3 {
                continue;
            }
            new.push(out.add_face_with(&ring.drain(..).map(|v| (v, None)).collect::<Vec<_>>(), a.material)?);
        }
    }
    let mut r = finish(mesh, out, IdMap::default(), at(&new))?;
    crease(mesh, &mut r, &new)?;
    Ok(r)
}

/// Closes each border that contains one of the edges with a single face. An empty list means every
/// border of the mesh.
pub fn fill_holes(mesh: &PolyMesh, edges: &[EdgeId]) -> OpResult {
    mesh.require(edges.iter().map(|e| (*e).into()))?;
    let adj = mesh.adjacency();
    let closed: Vec<EdgeId> = edges.iter().copied().filter(|e| !adj.is_border(*e)).collect();
    if !closed.is_empty() {
        return refuse("This edge is not on an open border", at(&closed));
    }
    let seeds: Vec<EdgeId> =
        if edges.is_empty() { mesh.edges().iter().map(|e| e.id).filter(|e| adj.is_border(*e)).collect() } else { edges.to_vec() };
    if seeds.is_empty() {
        return Ok(unchanged(mesh, "There are no open borders"));
    }
    let mut done: HashSet<EdgeId> = HashSet::new();
    let mut out = mesh.clone();
    let mut new = Vec::new();
    for seed in seeds {
        if done.contains(&seed) {
            continue;
        }
        let border = boundary_edges(mesh, seed)?;
        done.extend(&border);
        let chains = border_chains(mesh, &border)?;
        let [Chain { points, closed: true, material }] = &chains[..] else {
            return refuse("This border is not one simple loop", at(&border));
        };
        let ring: Vec<Stop> = points.iter().rev().map(|s| (s.0, None)).collect();
        new.push(out.add_face_with(&ring, *material)?);
    }
    let mut r = finish(mesh, out, IdMap::default(), at(&new))?;
    crease(mesh, &mut r, &new)?;
    Ok(r)
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SplitEdges {
    /// Position of a single new vertex, from the lower to the higher vertex id. Used when `count` is 1.
    pub ratio: f64,
    /// Evenly spaced vertices when greater than 1.
    pub count: u32,
}

/// The new vertices are selected. The old edge maps to its pieces.
pub fn split_edges(mesh: &PolyMesh, edges: &[EdgeId], p: &SplitEdges) -> OpResult {
    require(mesh, edges, "select edges")?;
    let fractions = fractions(p.ratio, p.count)?;
    let cuts = edges.iter().map(|e| (*e, fractions.clone())).collect();
    let mut out = mesh.clone();
    let mut map = IdMap::default();
    let added = split_all(mesh, &mut out, &mut map, &cuts)?;
    let select = unique(edges.iter().copied()).iter().flat_map(|e| at(&added[e])).collect();
    finish(mesh, out, map, select)
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct InsertEdgeLoop {
    /// Position across the ring, from the seed's lower to higher vertex id. Used when `count` is 1.
    pub ratio: f64,
    /// Evenly spaced loops when greater than 1.
    pub count: u32,
}

/// Cuts the ring of quads through the seed. The new loop is selected.
pub fn insert_edge_loop(mesh: &PolyMesh, seed: EdgeId, p: &InsertEdgeLoop) -> OpResult {
    require(mesh, &[seed], "select an edge")?;
    let fractions = fractions(p.ratio, p.count)?;
    let ring = ring_quads(mesh, seed)?;
    if ring.faces.is_empty() {
        return refuse("There is no quad beside this edge to run a loop through", vec![seed.into()]);
    }
    if ring.twisted {
        return refuse("This ring comes back with its sides swapped, so a loop cannot close", vec![seed.into()]);
    }
    let mut once = HashSet::new();
    let twice: Vec<FaceId> = ring.faces.iter().copied().filter(|f| !once.insert(*f)).collect();
    if !twice.is_empty() {
        return refuse("The ring crosses itself in this face", at(&twice));
    }
    let cuts = (ring.edges.iter())
        .map(|(e, [tail, head])| {
            let turned = || fractions.iter().rev().map(|t| 1.0 - t).collect();
            (*e, if tail < head { fractions.clone() } else { turned() })
        })
        .collect();
    let mut out = mesh.clone();
    let mut map = IdMap::default();
    let added = split_all(mesh, &mut out, &mut map, &cuts)?;
    // Every ring edge from tail to head, with its new vertices.
    let rungs: Vec<Vec<VertexId>> = (ring.edges.iter())
        .map(|(e, [tail, head])| {
            let mut new = added[e].clone();
            if tail > head {
                new.reverse();
            }
            std::iter::once(*tail).chain(new).chain([*head]).collect()
        })
        .collect();
    let mut select = Vec::new();
    for (i, id) in ring.faces.iter().enumerate() {
        let (a, b) = (&rungs[i], &rungs[(i + 1) % rungs.len()]);
        let face = plain_face(&out, *id)?.clone();
        let uv: HashMap<VertexId, Option<DVec2>> = stops(&face).into_iter().collect();
        let tail = face.outer().iter().position(|c| c.vertex == a[0]).unwrap_or(0);
        let forward = face.outer()[(tail + 1) % face.outer().len()].vertex == a[1];
        let parts = map.faces.entry(*id).or_default();
        for k in 0..a.len() - 1 {
            let mut quad = [a[k], a[k + 1], b[k + 1], b[k]].map(|v| (v, uv.get(&v).copied().flatten()));
            if !forward {
                quad.reverse();
            }
            parts.push(if k == 0 {
                out.set_face_loop(*id, &quad)?;
                *id
            } else {
                out.add_face_with(&quad, face.material)?
            });
        }
        for k in 1..a.len() - 1 {
            select.extend(out.edge_between(a[k], b[k]).map(ComponentId::from));
        }
    }
    finish(mesh, out, map, select)
}

/// Connects selected vertices across faces, or the midpoints of selected edges. New edges are
/// selected.
pub fn connect(mesh: &PolyMesh, components: &[ComponentId], segments: u32) -> OpResult {
    require(mesh, components, "select vertices or edges")?;
    let segments = whole("segments", segments, 1000)?;
    let mut points: HashSet<VertexId> = HashSet::new();
    let mut cuts: BTreeMap<EdgeId, Vec<f64>> = BTreeMap::new();
    for c in components {
        match *c {
            ComponentId::Vertex(v) => {
                points.insert(v);
            }
            ComponentId::Edge(e) => {
                cuts.insert(e, fractions(0.5, segments)?);
            }
            ComponentId::Face(_) => return refuse("Connect works on vertices and edges", vec![*c]),
        }
    }
    let adj = mesh.adjacency();
    let mut out = mesh.clone();
    let mut map = IdMap::default();
    let added = split_all(mesh, &mut out, &mut map, &cuts)?;
    let faces: BTreeSet<FaceId> = (points.iter().flat_map(|v| adj.vertex_faces(*v)).copied())
        .chain(cuts.keys().flat_map(|e| adj.edge_uses(*e)).map(|u| u.face))
        .collect();
    let mut select = Vec::new();
    for id in faces {
        // Picked vertices and picked edges of this face, in the order of its outline.
        let original = plain_face(mesh, id)?;
        let mut marks: Vec<Vec<VertexId>> = Vec::new();
        for c in original.outer() {
            if points.contains(&c.vertex) {
                marks.push(vec![c.vertex]);
            }
            if let Some(new) = added.get(&c.edge) {
                let mut new = new.clone();
                if mesh.edge(c.edge).is_some_and(|e| e.v[0] != c.vertex) {
                    new.reverse();
                }
                marks.push(new);
            }
        }
        let mut chords: Vec<(VertexId, VertexId)> = Vec::new();
        match &marks[..] {
            [] | [_] => continue,
            // Two edges: matching points, from the outside in.
            [a, b] if a.len() == b.len() => chords.extend(a.iter().copied().zip(b.iter().rev().copied())),
            _ if marks.iter().all(|m| m.len() == 1) => {
                // Neighbours along the outline. Each cut leaves its corner behind, so that the face that
                // keeps the id is what remains for the next.
                chords.extend((0..marks.len()).map(|i| (marks[(i + 1) % marks.len()][0], marks[i][0])));
            }
            _ => {
                let why = "With more than one segment, only two selected edges can be connected across a face";
                return refuse(why, vec![id.into()]);
            }
        }
        for (a, b) in chords {
            if out.edge_between(a, b).is_some() {
                continue;
            }
            let new = split_face(&mut out, id, a, b, &[])?;
            map.faces.entry(id).or_insert_with(|| vec![id]).push(new);
            select.extend(out.edge_between(a, b).map(ComponentId::from));
        }
    }
    if select.is_empty() {
        return refuse("No two of the selected components can be joined across a face", components.to_vec());
    }
    finish(mesh, out, map, select)
}

/// Identifies the two ends of each edge at its midpoint. Edges that touch shrink to one point.
pub fn collapse_edges(mesh: &PolyMesh, edges: &[EdgeId]) -> OpResult {
    require(mesh, edges, "select edges")?;
    let ends: Vec<[VertexId; 2]> = edges.iter().filter_map(|e| mesh.edge(*e)).map(|e| e.v).collect();
    let vertices: Vec<VertexId> = ends.iter().flatten().copied().collect::<BTreeSet<_>>().into_iter().collect();
    let index: HashMap<VertexId, usize> = vertices.iter().enumerate().map(|(i, v)| (*v, i)).collect();
    let mut groups = Groups::new(vertices.len());
    ends.iter().for_each(|[a, b]| groups.join(index[a], index[b]));
    let mut clusters: BTreeMap<VertexId, Vec<DVec3>> = BTreeMap::new();
    let mut target = HashMap::new();
    for (i, v) in vertices.iter().enumerate() {
        let keep = vertices[groups.root(i)];
        clusters.entry(keep).or_default().push(mesh.position(*v).unwrap_or_default());
        if keep != *v {
            target.insert(*v, keep);
        }
    }
    let positions: Vec<_> = clusters.iter().map(|(v, p)| (*v, p.iter().sum::<DVec3>() / p.len() as f64)).collect();
    let (out, map) = weld(mesh, &target, &positions)?;
    if out.faces().is_empty() {
        return refuse("Collapsing these edges would leave no faces; delete the object instead", at(edges));
    }
    let mut r = finish(mesh, out, map, Vec::new())?;
    let pinched: Vec<VertexId> =
        (clusters.keys().copied()).filter(|v| r.mesh.vertex_fans(*v).len() > 1 && mesh.vertex_fans(*v).len() == 1).collect();
    if !pinched.is_empty() {
        return refuse("This would pinch the surface together in one point", at(&pinched));
    }
    r.select = clusters.into_keys().filter(|v| r.mesh.vertex(*v).is_some()).map(ComponentId::from).collect();
    Ok(r)
}

/// Removes edges or vertices and joins the faces around them where the outline stays simple. The
/// joined face keeps the lowest id. `clean` also removes the two-edge vertices this leaves.
pub fn dissolve(mesh: &PolyMesh, components: &[ComponentId], clean: bool) -> OpResult {
    require(mesh, components, "select vertices or edges")?;
    let adj = mesh.adjacency();
    let mut edges: BTreeSet<EdgeId> = BTreeSet::new();
    let mut drop: BTreeSet<VertexId> = BTreeSet::new();
    for c in components {
        match *c {
            ComponentId::Edge(e) => {
                if opposite_uses(adj.edge_uses(e)).is_none() {
                    return refuse("Only an edge between two faces with the same outside can be dissolved", vec![*c]);
                }
                edges.insert(e);
            }
            ComponentId::Vertex(v) => {
                let fan = Fan::require(mesh, v)?;
                // With two edges there is nothing to join: the vertex just leaves the outline.
                if fan.edges.len() > 2 {
                    edges.extend(fan.edges.iter().filter(|e| !adj.is_border(**e)));
                }
                drop.insert(v);
            }
            ComponentId::Face(_) => return refuse("Dissolve works on vertices and edges", vec![*c]),
        }
    }
    let (mut out, mut map) = join_faces(mesh, &edges)?;
    out.remove_unused(|c| match c {
        ComponentId::Edge(e) => !adj.edge_uses(e).is_empty(),
        ComponentId::Vertex(v) => !adj.vertex_faces(v).is_empty(),
        ComponentId::Face(_) => false,
    });
    let joined: BTreeSet<FaceId> = map.faces.values().flatten().copied().collect();
    let mut leftover = drop.clone();
    if clean {
        let ends = edges.iter().filter_map(|e| mesh.edge(*e)).flat_map(|e| e.v);
        leftover.extend(ends.filter(|v| adj.vertex_edges(*v).len() > 2));
    }
    let (trimmed, trimmed_map) = remove_passing_vertices(&out, &leftover)?;
    // An edge that led to an edge that is gone now leads to its replacement.
    let follow =
        |list: &mut Vec<EdgeId>| *list = list.iter().flat_map(|e| trimmed_map.get(e).cloned().unwrap_or(vec![*e])).collect();
    map.edges.values_mut().for_each(follow);
    for (e, new) in trimmed_map {
        map.edges.entry(e).or_insert(new);
    }
    let stuck: Vec<VertexId> = drop.iter().copied().filter(|v| trimmed.vertex(*v).is_some()).collect();
    if !stuck.is_empty() {
        return refuse("A face around this vertex needs it as one of its last three corners", at(&stuck));
    }
    finish(mesh, trimmed, map, at(&joined.into_iter().collect::<Vec<_>>()))
}

/// Moves the vertices of an edge loop along the edges beside it. `factor` is -1..=1: how much of the
/// side edge to go, positive to the left of the lowest selected edge seen from its lower to its higher
/// vertex. Uvs slide along.
pub fn slide_edges(mesh: &PolyMesh, edges: &[EdgeId], factor: f64) -> OpResult {
    require(mesh, edges, "select edges")?;
    if !(-1.0..=1.0).contains(&factor) {
        return Err(OpError::bad("factor", "must be between -1 and 1"));
    }
    let adj = mesh.adjacency();
    let chosen: BTreeSet<EdgeId> = edges.iter().copied().collect();
    let mut at_vertex: HashMap<VertexId, Vec<EdgeId>> = HashMap::new();
    for e in chosen.iter().filter_map(|e| mesh.edge(*e)) {
        e.v.iter().for_each(|v| at_vertex.entry(*v).or_default().push(e.id));
    }
    // Every edge as (from, to), all turned the same way along their loop.
    let mut along: BTreeMap<EdgeId, [VertexId; 2]> = BTreeMap::new();
    for seed in chosen.iter().filter_map(|e| mesh.edge(*e)) {
        if along.contains_key(&seed.id) {
            continue;
        }
        along.insert(seed.id, seed.v);
        let mut open = vec![seed.id];
        while let Some(e) = open.pop() {
            let [a, b] = along[&e];
            for (v, arrives) in [(a, false), (b, true)] {
                let here = &at_vertex[&v];
                if here.len() > 2 {
                    return refuse("More than two of the selected edges meet here", vec![v.into()]);
                }
                for next in here.iter().filter(|n| **n != e).filter_map(|n| mesh.edge(*n)) {
                    let turned = if arrives { [v, next.other(v)] } else { [next.other(v), v] };
                    match along.get(&next.id) {
                        None => {
                            along.insert(next.id, turned);
                            open.push(next.id);
                        }
                        Some(t) if *t != turned => return refuse("The two sides of this loop swap", vec![next.id.into()]),
                        Some(_) => {}
                    }
                }
            }
        }
    }
    let left = factor >= 0.0;
    let mut target: BTreeMap<VertexId, (VertexId, FaceId)> = BTreeMap::new();
    for (e, [a, b]) in &along {
        // The face on the left walks the edge from a to b.
        let side = (adj.edge_uses(*e).iter().filter_map(|u| mesh.face(u.face))).find_map(|f| {
            let l = f.outer();
            let i = l.iter().position(|c| c.edge == *e)?;
            ((l[i].vertex == *a) == left).then_some((f, i))
        });
        let Some((f, i)) = side.filter(|_| adj.edge_uses(*e).len() <= 2) else {
            return refuse("There is no face on that side of the edge", vec![(*e).into()]);
        };
        let l = f.outer();
        let (before, after) = (l[(i + l.len() - 1) % l.len()].vertex, l[(i + 2) % l.len()].vertex);
        for (v, to) in if left { [(*a, before), (*b, after)] } else { [(*b, before), (*a, after)] } {
            if target.insert(v, (to, f.id)).is_some_and(|old| old.0 != to) {
                return refuse("More than one edge leads away on that side of this vertex", vec![v.into()]);
            }
        }
    }
    if factor == 0.0 {
        return Ok(OpOutput::new(mesh.clone(), IdMap::default(), at(edges)));
    }
    let mut out = mesh.clone();
    let t = factor.abs();
    for (v, (to, face)) in &target {
        let (p, q) = (mesh.position(*v).unwrap_or_default(), mesh.position(*to).unwrap_or_default());
        out.set_position(*v, p.lerp(q, t))?;
        let Some((old, end)) = corner_uv(mesh, *face, *v).zip(corner_uv(mesh, *face, *to)) else { continue };
        for f in adj.vertex_faces(*v).iter().filter_map(|f| mesh.face(*f)) {
            for c in f.corners().filter(|c| c.vertex == *v && c.uv.is_some_and(|uv| uv.abs_diff_eq(old, 1e-9))) {
                out.set_uv(f.id, c.id, Some(old.lerp(end, t)))?;
            }
        }
    }
    let r = OpOutput::new(out, IdMap::default(), at(edges));
    Ok(if t == 1.0 { r.with_warning("The loop lies on its neighbours now; merge vertices to join them", Vec::new()) } else { r })
}

/// A run of open edges in the direction their faces walk them.
struct Chain {
    points: Vec<Stop>,
    closed: bool,
    material: u32,
}

impl Chain {
    fn edges(&self) -> usize {
        if self.closed { self.points.len() } else { self.points.len() - 1 }
    }
}

/// Sorts open edges into runs, by their lowest edge.
fn border_chains(mesh: &PolyMesh, edges: &[EdgeId]) -> Result<Vec<Chain>, OpError> {
    let adj = mesh.adjacency();
    let mut next: BTreeMap<VertexId, (EdgeId, VertexId)> = BTreeMap::new();
    let mut before: HashMap<VertexId, VertexId> = HashMap::new();
    let mut order: BTreeMap<EdgeId, VertexId> = BTreeMap::new();
    for e in edges {
        let [only] = adj.edge_uses(*e) else {
            return refuse("Only open edges, with one face, can be joined", vec![(*e).into()]);
        };
        let v = mesh.edge(*e).map(|e| e.v).ok_or(TopoError::Missing((*e).into()))?;
        let [a, b] = if only.forward { v } else { [v[1], v[0]] };
        if next.insert(a, (*e, b)).is_some() || before.insert(b, a).is_some() {
            let shared = if before.contains_key(&b) && next.get(&a).is_some_and(|n| n.0 == *e) { b } else { a };
            return refuse("More than two of the selected open edges meet here, or their faces disagree", vec![shared.into()]);
        }
        order.insert(*e, a);
    }
    let mut chains = Vec::new();
    while let Some((&edge, &seed)) = order.iter().next() {
        // Back to the start of an open run; a closed one starts at its lowest edge.
        let mut start = seed;
        while let Some(b) = before.get(&start) {
            start = *b;
            if start == seed {
                break;
            }
        }
        let material = mesh.face(adj.edge_uses(edge)[0].face).map_or(0, |f| f.material);
        let mut chain = Chain { points: vec![(start, None)], closed: false, material };
        let mut v = start;
        while let Some((e, to)) = next.remove(&v) {
            order.remove(&e);
            if to == start {
                chain.closed = true;
                break;
            }
            chain.points.push((to, None));
            v = to;
        }
        chains.push(chain);
    }
    Ok(chains)
}

/// Positions of new vertices along an edge: one at `ratio`, or `count` evenly spaced.
fn fractions(ratio: f64, count: u32) -> Result<Vec<f64>, OpError> {
    let count = whole("count", count, 1000)?;
    if count > 1 {
        return Ok((1..=count).map(|i| f64::from(i) / f64::from(count + 1)).collect());
    }
    if ratio > 0.0 && ratio < 1.0 { Ok(vec![ratio]) } else { Err(OpError::bad("ratio", "must lie between 0 and 1")) }
}

/// Joins the faces on both sides of every edge. The old edges stay behind unused.
fn join_faces(mesh: &PolyMesh, edges: &BTreeSet<EdgeId>) -> Result<(PolyMesh, IdMap), OpError> {
    let adj = mesh.adjacency();
    let pairs: Vec<(FaceId, FaceId)> = edges.iter().filter_map(|e| opposite_uses(adj.edge_uses(*e))).collect();
    let faces: Vec<FaceId> = pairs.iter().flat_map(|(a, b)| [*a, *b]).collect::<BTreeSet<_>>().into_iter().collect();
    let index: HashMap<FaceId, usize> = faces.iter().enumerate().map(|(i, f)| (*f, i)).collect();
    let mut groups = Groups::new(faces.len());
    pairs.iter().for_each(|(a, b)| groups.join(index[a], index[b]));
    let mut members: BTreeMap<FaceId, Vec<FaceId>> = BTreeMap::new();
    for (i, f) in faces.iter().enumerate() {
        members.entry(faces[groups.root(i)]).or_default().push(*f);
    }
    let mut out = mesh.clone();
    let mut map = IdMap::default();
    let mut gone = HashSet::new();
    for (keep, group) in members {
        // The outline: every edge that only one face of the group uses. An edge the group has on both
        // sides goes too, even when it was not selected, since it would dangle inside the new face.
        let mut next: BTreeMap<VertexId, (VertexId, Stop)> = BTreeMap::new();
        for f in &group {
            let ring = stops(plain_face(mesh, *f)?);
            for (i, c) in mesh.face(*f).into_iter().flat_map(|f| f.outer().iter().enumerate()) {
                if adj.edge_uses(c.edge).iter().filter(|u| group.contains(&u.face)).count() > 1 {
                    continue;
                }
                if next.insert(c.vertex, (ring[(i + 1) % ring.len()].0, ring[i])).is_some() {
                    return refuse("The joined face would touch itself in this vertex", vec![c.vertex.into()]);
                }
            }
        }
        let Some((&start, _)) = next.iter().next() else {
            return refuse("These edges hold a whole closed shell together", at(&group));
        };
        let mut ring: Vec<Stop> = Vec::new();
        let mut v = start;
        while let Some((to, stop)) = next.remove(&v) {
            ring.push(stop);
            v = to;
        }
        if !next.is_empty() || v != start {
            return refuse("The joined face would have a hole in it", at(&group));
        }
        out.set_face_loop(keep, &ring)?;
        for f in group {
            map.faces.insert(f, vec![keep]);
            if f != keep {
                gone.insert(f);
            }
        }
    }
    out.remove_faces(|f| gone.contains(&f.id));
    Ok((out, map))
}

/// Takes vertices with only two edges out of the outlines they are on, unless a face would be left
/// with fewer than three corners or two edges would fall together. Also returns what the edges became.
fn remove_passing_vertices(
    mesh: &PolyMesh,
    candidates: &BTreeSet<VertexId>,
) -> Result<(PolyMesh, BTreeMap<EdgeId, Vec<EdgeId>>), OpError> {
    let adj = mesh.adjacency();
    let mut remove: BTreeSet<VertexId> =
        candidates.iter().copied().filter(|v| adj.vertex_edges(*v).len() == 2 && !adj.vertex_faces(*v).is_empty()).collect();
    let faces: BTreeSet<FaceId> = remove.iter().flat_map(|v| adj.vertex_faces(*v)).copied().collect();
    // The kept neighbours on both sides of a removed vertex, along the chain of removed ones.
    let ends = |remove: &BTreeSet<VertexId>, v: VertexId| -> [VertexId; 2] {
        [0, 1].map(|side| {
            let mut e = adj.vertex_edges(v)[side];
            let mut at = v;
            loop {
                at = mesh.edge(e).map_or(at, |e| e.other(at));
                if at == v || !remove.contains(&at) {
                    return at;
                }
                e = if adj.vertex_edges(at)[0] == e { adj.vertex_edges(at)[1] } else { adj.vertex_edges(at)[0] };
            }
        })
    };
    loop {
        let before = remove.len();
        for f in &faces {
            let ring: Vec<VertexId> = plain_face(mesh, *f)?.outer().iter().map(|c| c.vertex).collect();
            if ring.iter().filter(|v| !remove.contains(v)).count() < 3 {
                ring.iter().for_each(|v| {
                    remove.remove(v);
                });
            }
        }
        // The straightened edge must be new, and only one chain may make it.
        let mut made: HashMap<BTreeSet<VertexId>, BTreeSet<VertexId>> = HashMap::new();
        for v in &remove {
            made.entry(ends(&remove, *v).into()).or_default().insert(*v);
        }
        for (pair, chain) in made {
            let pair: Vec<VertexId> = pair.into_iter().collect();
            let linked = |v: VertexId| adj.vertex_edges(v).iter().filter_map(|e| mesh.edge(*e)).map(move |e| e.other(v));
            let starts = chain.iter().filter(|v| linked(**v).any(|n| n == pair[0])).count();
            if pair.len() < 2 || mesh.edge_between(pair[0], pair[1]).is_some() || starts > 1 {
                chain.iter().for_each(|v| {
                    remove.remove(v);
                });
            }
        }
        if remove.len() == before {
            break;
        }
    }
    let mut out = mesh.clone();
    let mut map: BTreeMap<EdgeId, Vec<EdgeId>> = BTreeMap::new();
    for f in &faces {
        let ring: Vec<Stop> = stops(plain_face(mesh, *f)?).into_iter().filter(|s| !remove.contains(&s.0)).collect();
        if ring.len() < mesh.face(*f).map_or(0, |f| f.outer().len()) {
            out.set_face_loop(*f, &ring)?;
        }
    }
    for v in &remove {
        let [a, b] = ends(&remove, *v);
        if let Some(new) = out.edge_between(a, b) {
            adj.vertex_edges(*v).iter().for_each(|e| {
                map.insert(*e, vec![new]);
            });
        }
    }
    out.remove_unused(|c| match c {
        ComponentId::Edge(e) => map.contains_key(&e),
        ComponentId::Vertex(v) => remove.contains(&v),
        ComponentId::Face(_) => false,
    });
    Ok((out, map))
}

/// Hard edges break the smooth normals. An empty list means every edge.
pub fn set_edge_hardness(mesh: &PolyMesh, edges: &[EdgeId], hard: bool) -> OpResult {
    let all: Vec<EdgeId>;
    let edges = if edges.is_empty() {
        all = mesh.edges().iter().map(|e| e.id).collect();
        &all
    } else {
        edges
    };
    require(mesh, edges, "the mesh has no edges")?;
    let mut out = mesh.clone();
    for e in edges {
        out.set_hard(*e, hard)?;
    }
    Ok(OpOutput::new(out, IdMap::default(), edges.iter().map(|e| (*e).into()).collect()))
}
