//! Selection walkers. All take persistent ids and return them in walking order without repeats.
//! None of them mutates the mesh or knows about the current selection.

use crate::{PolyMesh, TopoError};
use mesh_core::{ComponentId, ComponentKind, EdgeId, FaceId, Support, VertexId};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet, VecDeque};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Walk {
    EdgeLoop,
    EdgeRing,
    Shell,
    Boundary,
    Grow,
    Shrink,
    Convert,
    Perimeter,
    ShortestPath,
    /// Rows of faces and vertices, and the part of a row between two components.
    Row,
}

/// What works in this build. Flip an entry when its function below is done.
pub const fn support(walk: Walk) -> Support {
    match walk {
        Walk::EdgeLoop
        | Walk::EdgeRing
        | Walk::Shell
        | Walk::Boundary
        | Walk::Grow
        | Walk::Shrink
        | Walk::Convert
        | Walk::Perimeter
        | Walk::ShortestPath
        | Walk::Row => Support::Ready,
    }
}

/// How a conversion treats partially covered elements.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Convert {
    /// Everything incident to the selection.
    Touched,
    /// Only elements whose parts are all selected.
    Contained,
}

/// The path of an edge loop.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgePath {
    /// Every edge as (tail, head), so that each head is the tail of the next.
    pub edges: Vec<(EdgeId, [VertexId; 2])>,
    /// The last head is the first tail, and the walk goes on there.
    pub closed: bool,
}

impl EdgePath {
    /// Both directions from the seed, for as long as `next` finds a way on from an edge at a vertex.
    fn walk(mesh: &PolyMesh, seed: EdgeId, next: impl Fn(VertexId, EdgeId) -> Option<EdgeId>) -> Result<Self, TopoError> {
        let ends = mesh.edge(seed).ok_or(TopoError::Missing(seed.into()))?.v;
        let mut seen = HashSet::from([seed]);
        let mut closed = false;
        let mut half = |mut v: VertexId| {
            let mut out = Vec::new();
            let mut at = seed;
            while let Some(id) = next(v, at) {
                closed |= id == seed;
                if !seen.insert(id) {
                    break;
                }
                let Some(edge) = mesh.edge(id) else { break };
                out.push((id, [v, edge.other(v)]));
                v = edge.other(v);
                at = id;
            }
            out
        };
        let ahead = half(ends[1]);
        let back = half(ends[0]);
        let turned = back.into_iter().rev().map(|(e, [tail, head])| (e, [head, tail]));
        Ok(EdgePath { edges: turned.chain([(seed, ends)]).chain(ahead).collect(), closed })
    }

    pub fn ids(&self) -> Vec<EdgeId> {
        self.edges.iter().map(|e| e.0).collect()
    }

    /// The vertices along the path, in order.
    pub fn vertices(&self) -> Vec<VertexId> {
        let last = self.edges.last().filter(|_| !self.closed).map(|e| e.1[1]);
        self.edges.iter().map(|e| e.1[0]).chain(last).collect()
    }
}

/// Both directions from the seed. At a vertex with four edges in one closed fan the walk takes the
/// opposite edge, whatever the faces around it look like. Anywhere else it ends: at a pole, at a
/// corner of three edges, at a border and at a T. A border seed follows the whole border instead.
pub fn edge_path(mesh: &PolyMesh, seed: EdgeId) -> Result<EdgePath, TopoError> {
    if mesh.adjacency().is_border(seed) {
        return EdgePath::walk(mesh, seed, |v, e| next_border(mesh, v, e));
    }
    EdgePath::walk(mesh, seed, |v, e| opposite_at_vertex(mesh, v, e))
}

/// The edges of [`edge_path`].
pub fn edge_loop(mesh: &PolyMesh, seed: EdgeId) -> Result<Vec<EdgeId>, TopoError> {
    Ok(edge_path(mesh, seed)?.ids())
}

/// The edge across from `e` at a regular vertex: four edges and four faces in one closed fan.
fn opposite_at_vertex(mesh: &PolyMesh, v: VertexId, e: EdgeId) -> Option<EdgeId> {
    let adj = mesh.adjacency();
    let edges = adj.vertex_edges(v);
    if edges.len() != 4 || adj.vertex_faces(v).len() != 4 || edges.iter().any(|e| adj.edge_uses(*e).len() != 2) {
        return None;
    }
    // Four faces and four edges of two faces each can still be two separate pairs of faces.
    if mesh.vertex_fans(v).len() != 1 {
        return None;
    }
    let sides: Vec<EdgeId> = adj.edge_uses(e).iter().filter_map(|u| other_edge_at(mesh, u.face, v, e)).collect();
    let [a, b] = sides[..] else { return None };
    let mut rest = edges.iter().copied().filter(|x| *x != e && *x != a && *x != b);
    match (a != b, rest.next(), rest.next()) {
        (true, Some(x), None) => Some(x),
        _ => None,
    }
}

/// The other edge of `face` that meets `e` at `v`.
fn other_edge_at(mesh: &PolyMesh, face: FaceId, v: VertexId, e: EdgeId) -> Option<EdgeId> {
    mesh.face(face)?.loops.iter().find_map(|l| {
        let i = l.iter().position(|c| c.vertex == v)?;
        let (into, out) = (l[(i + l.len() - 1) % l.len()].edge, l[i].edge);
        if into == e {
            Some(out)
        } else if out == e {
            Some(into)
        } else {
            None
        }
    })
}

/// The quads crossed by an edge ring.
#[derive(Clone, Debug, PartialEq)]
pub struct Ring {
    /// Every edge as (tail, head): all tails lie on the same side of the ring.
    pub edges: Vec<(EdgeId, [VertexId; 2])>,
    /// `faces[i]` lies between `edges[i]` and `edges[i + 1]`; in a closed ring the last one leads
    /// back to `edges[0]`.
    pub faces: Vec<FaceId>,
    pub closed: bool,
    /// The closed ring comes back with its sides swapped, as on a Moebius strip.
    pub twisted: bool,
}

/// The ring through `seed` with the quads between its edges. The seed runs from its lower to its
/// higher vertex id. A ring ends at a border, at a face that is not a quad and at an edge with more
/// than two faces.
pub fn ring_quads(mesh: &PolyMesh, seed: EdgeId) -> Result<Ring, TopoError> {
    let start = mesh.edge(seed).ok_or(TopoError::Missing(seed.into()))?.v;
    let adj = mesh.adjacency();
    // Across `face`: the opposite edge, turned the same way.
    let across = |face: FaceId, edge: EdgeId, tail: VertexId| -> Option<(EdgeId, [VertexId; 2])> {
        let f = mesh.face(face).filter(|f| f.loops.len() == 1 && f.outer().len() == 4)?;
        let l = f.outer();
        let i = l.iter().position(|c| c.edge == edge)?;
        let far = [l[(i + 3) % 4].vertex, l[(i + 2) % 4].vertex];
        Some((l[(i + 2) % 4].edge, if l[i].vertex == tail { far } else { [far[1], far[0]] }))
    };
    let mut ring = Ring { edges: vec![(seed, start)], faces: Vec::new(), closed: false, twisted: false };
    let uses = adj.edge_uses(seed);
    if uses.len() > 2 {
        return Ok(ring);
    }
    let mut seen = HashSet::from([seed]);
    let mut parts: [(Vec<_>, Vec<_>); 2] = Default::default();
    for (side, first) in uses.iter().enumerate().take(2) {
        let (mut face, mut edge, mut ends) = (first.face, seed, start);
        while let Some((next, turned)) = across(face, edge, ends[0]) {
            if next == seed {
                parts[side].1.push(face);
                ring.closed = true;
                ring.twisted = turned != start;
                break;
            }
            if !seen.insert(next) {
                break;
            }
            parts[side].0.push((next, turned));
            parts[side].1.push(face);
            (edge, ends) = (next, turned);
            match adj.edge_uses(next) {
                [a, b] => face = if a.face == face { b.face } else { a.face },
                _ => break,
            }
        }
        if ring.closed {
            break;
        }
    }
    let [(ahead, ahead_faces), (mut back, mut back_faces)] = parts;
    back.reverse();
    back_faces.reverse();
    ring.edges = back.into_iter().chain(ring.edges).chain(ahead).collect();
    ring.faces = back_faces.into_iter().chain(ahead_faces).collect();
    Ok(ring)
}

/// Steps across quads to the opposite edge, both directions from the seed.
pub fn edge_ring(mesh: &PolyMesh, seed: EdgeId) -> Result<Vec<EdgeId>, TopoError> {
    Ok(ring_quads(mesh, seed)?.edges.into_iter().map(|e| e.0).collect())
}

/// Faces connected to the seed through shared edges, nearest first.
pub fn shell_faces(mesh: &PolyMesh, seed: FaceId) -> Result<Vec<FaceId>, TopoError> {
    mesh.require([seed.into()])?;
    let adj = mesh.adjacency();
    let mut seen = HashSet::from([seed]);
    let mut out = vec![seed];
    let mut next = 0;
    while let Some(f) = out.get(next).and_then(|f| mesh.face(*f)) {
        next += 1;
        for u in f.corners().flat_map(|c| adj.edge_uses(c.edge)) {
            if seen.insert(u.face) {
                out.push(u.face);
            }
        }
    }
    Ok(out)
}

/// The connected open border through the seed, in order. Where two borders touch in one vertex the
/// walk stays on the one it came from.
pub fn boundary_edges(mesh: &PolyMesh, seed: EdgeId) -> Result<Vec<EdgeId>, TopoError> {
    mesh.require([seed.into()])?;
    if !mesh.adjacency().is_border(seed) {
        return Err(TopoError::NoResult(format!("Edge {seed} is not on an open border")));
    }
    Ok(EdgePath::walk(mesh, seed, |v, e| next_border(mesh, v, e))?.ids())
}

/// Turns around `v` through the faces, from one open edge to the next.
fn next_border(mesh: &PolyMesh, v: VertexId, from: EdgeId) -> Option<EdgeId> {
    let adj = mesh.adjacency();
    let mut face = adj.edge_uses(from).first()?.face;
    let mut edge = from;
    for _ in 0..=adj.vertex_faces(v).len() {
        edge = other_edge_at(mesh, face, v, edge)?;
        match adj.edge_uses(edge) {
            [_] => return Some(edge),
            [a, b] => face = if a.face == face { b.face } else { a.face },
            _ => return None,
        }
    }
    None
}

/// Neighbours of the same kind, the element itself included. Edges and faces touch through a shared
/// vertex; vertices through a shared face or edge, so that growing one vertex of a quad grid gives
/// a 3 x 3 patch and shrinking takes it back.
fn neighbours(mesh: &PolyMesh, c: ComponentId) -> Vec<ComponentId> {
    let adj = mesh.adjacency();
    match c {
        ComponentId::Vertex(v) => {
            let by_face = adj.vertex_faces(v).iter().filter_map(|f| mesh.face(*f)).flat_map(|f| f.vertices());
            let by_edge = adj.vertex_edges(v).iter().filter_map(|e| mesh.edge(*e)).flat_map(|e| e.v);
            by_face.chain(by_edge).map(ComponentId::from).collect()
        }
        ComponentId::Edge(_) => {
            vertices_of(mesh, [c]).into_iter().flat_map(|v| adj.vertex_edges(v).iter().map(|e| (*e).into())).collect()
        }
        ComponentId::Face(_) => {
            vertices_of(mesh, [c]).into_iter().flat_map(|v| adj.vertex_faces(v).iter().map(|f| (*f).into())).collect()
        }
    }
}

/// Adds one ring of neighbours of the same kind (through shared vertices). The old elements come
/// first, in their order.
pub fn grow(mesh: &PolyMesh, set: &[ComponentId]) -> Result<Vec<ComponentId>, TopoError> {
    mesh.require(set.iter().copied())?;
    let mut seen = HashSet::new();
    let old = set.iter().copied();
    Ok(old.chain(set.iter().flat_map(|c| neighbours(mesh, *c))).filter(|c| seen.insert(*c)).collect())
}

/// Removes the elements that touch an unselected one of the same kind.
pub fn shrink(mesh: &PolyMesh, set: &[ComponentId]) -> Result<Vec<ComponentId>, TopoError> {
    mesh.require(set.iter().copied())?;
    let all: HashSet<ComponentId> = set.iter().copied().collect();
    let mut seen = HashSet::new();
    let inside = |c: &ComponentId| neighbours(mesh, *c).iter().all(|n| all.contains(n));
    Ok(set.iter().copied().filter(|c| seen.insert(*c) && inside(c)).collect())
}

/// Turns a selection into another kind. `Contained` means, going to a larger kind, that all parts
/// are selected, and going to a smaller kind, that everything using the element is selected. A mixed
/// selection is converted kind by kind.
pub fn convert(mesh: &PolyMesh, set: &[ComponentId], to: ComponentKind, rule: Convert) -> Result<Vec<ComponentId>, TopoError> {
    mesh.require(set.iter().copied())?;
    let adj = mesh.adjacency();
    // How many selected elements of each kind touch a candidate.
    let mut hits: BTreeMap<(ComponentId, ComponentKind), usize> = BTreeMap::new();
    let mut out = BTreeSet::new();
    for c in set.iter().copied().collect::<BTreeSet<_>>() {
        if c.kind() == to {
            out.insert(c);
            continue;
        }
        let touched: Vec<ComponentId> = match (c, to) {
            (ComponentId::Vertex(v), ComponentKind::Edge) => adj.vertex_edges(v).iter().map(|e| (*e).into()).collect(),
            (ComponentId::Vertex(v), _) => adj.vertex_faces(v).iter().map(|f| (*f).into()).collect(),
            (ComponentId::Edge(e), ComponentKind::Face) => adj.edge_uses(e).iter().map(|u| u.face.into()).collect(),
            (ComponentId::Face(f), ComponentKind::Edge) => {
                mesh.face(f).into_iter().flat_map(|f| f.corners()).map(|c| c.edge.into()).collect()
            }
            _ => vertices_of(mesh, [c]).into_iter().map(ComponentId::from).collect(),
        };
        for t in touched {
            *hits.entry((t, c.kind())).or_default() += 1;
        }
    }
    let needed = |c: ComponentId, from: ComponentKind| match (c, from) {
        (ComponentId::Vertex(v), ComponentKind::Edge) => adj.vertex_edges(v).len(),
        (ComponentId::Vertex(v), _) => adj.vertex_faces(v).len(),
        (ComponentId::Edge(e), ComponentKind::Face) => adj.edge_uses(e).len(),
        (ComponentId::Edge(_), _) => 2,
        (ComponentId::Face(f), _) => mesh.face(f).map_or(0, |f| f.corners().count()),
    };
    out.extend(
        hits.into_iter().filter(|((c, from), n)| rule == Convert::Touched || *n >= needed(*c, *from)).map(|((c, _), _)| c),
    );
    Ok(out.into_iter().collect())
}

/// Edges with exactly one selected incident face, exposed borders included. In id order.
pub fn perimeter_edges(mesh: &PolyMesh, faces: &[FaceId]) -> Result<Vec<EdgeId>, TopoError> {
    mesh.require(faces.iter().map(|f| ComponentId::from(*f)))?;
    let mut uses: BTreeMap<EdgeId, usize> = BTreeMap::new();
    for f in faces.iter().collect::<BTreeSet<_>>().into_iter().filter_map(|f| mesh.face(*f)) {
        for c in f.corners() {
            *uses.entry(c.edge).or_default() += 1;
        }
    }
    Ok(uses.into_iter().filter(|(_, n)| *n == 1).map(|(e, _)| e).collect())
}

/// Vertices from `from` to `to` inclusive. `by_length` weighs edges by distance, otherwise by count.
/// Of equally short paths the one through lower ids is taken.
pub fn shortest_path(mesh: &PolyMesh, from: VertexId, to: VertexId, by_length: bool) -> Result<Vec<VertexId>, TopoError> {
    #[derive(PartialEq)]
    struct Cost(f64);
    impl Eq for Cost {}
    impl PartialOrd for Cost {
        fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
            Some(self.cmp(o))
        }
    }
    impl Ord for Cost {
        fn cmp(&self, o: &Self) -> std::cmp::Ordering {
            self.0.total_cmp(&o.0)
        }
    }

    mesh.require([from.into(), to.into()])?;
    let adj = mesh.adjacency();
    let mut best: HashMap<VertexId, (f64, VertexId)> = HashMap::from([(from, (0.0, from))]);
    let mut done = HashSet::new();
    let mut queue = BinaryHeap::from([Reverse((Cost(0.0), from))]);
    while let Some(Reverse((Cost(cost), v))) = queue.pop() {
        if !done.insert(v) {
            continue;
        }
        if v == to {
            let mut path = VecDeque::from([to]);
            while let Some(&(_, before)) = path.front().filter(|v| **v != from).and_then(|v| best.get(v)) {
                path.push_front(before);
            }
            return Ok(path.into());
        }
        for e in adj.vertex_edges(v).iter().filter_map(|e| mesh.edge(*e)) {
            let n = e.other(v);
            let step = match (mesh.position(v), mesh.position(n)) {
                (Some(a), Some(b)) if by_length => a.distance(b),
                _ => 1.0,
            };
            let total = cost + step;
            if best.get(&n).is_none_or(|(old, via)| total < *old || (total == *old && v < *via && !done.contains(&n))) {
                best.insert(n, (total, v));
                queue.push(Reverse((Cost(total), n)));
            }
        }
    }
    Err(TopoError::NoResult(format!("No path of edges joins vertices {from} and {to}")))
}

/// Every vertex touched by the components, each once, in id order. Ids that are not in the mesh are
/// ignored.
pub fn vertices_of(mesh: &PolyMesh, set: impl IntoIterator<Item = ComponentId>) -> Vec<VertexId> {
    let mut out = BTreeSet::new();
    for c in set {
        match c {
            ComponentId::Vertex(v) if mesh.vertex(v).is_some() => {
                out.insert(v);
            }
            ComponentId::Vertex(_) => {}
            ComponentId::Edge(e) => out.extend(mesh.edge(e).into_iter().flat_map(|e| e.v)),
            ComponentId::Face(f) => out.extend(mesh.face(f).into_iter().flat_map(|f| f.vertices().collect::<Vec<_>>())),
        }
    }
    out.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mesh_core::DVec3;

    /// `nx` by `ny` quads in the XY plane; vertex (i, j) has id 1 + i + j * (nx + 1).
    fn grid(nx: usize, ny: usize) -> PolyMesh {
        let w = nx + 1;
        let p: Vec<DVec3> = (0..w * (ny + 1)).map(|k| DVec3::new((k % w) as f64, (k / w) as f64, 0.0)).collect();
        let quads: Vec<Vec<usize>> = (0..nx * ny)
            .map(|k| {
                let a = k % nx + k / nx * w;
                vec![a, a + 1, a + 1 + w, a + w]
            })
            .collect();
        PolyMesh::from_polygons(&p, &quads).unwrap()
    }

    /// Open tube: `n` around, `h` quads high; vertex (i, j) has id 1 + i + j * n.
    fn tube(n: usize, h: usize, twist: bool) -> PolyMesh {
        let p: Vec<DVec3> = (0..n * (h + 1))
            .map(|k| {
                let a = (k % n) as f64 / n as f64 * std::f64::consts::TAU;
                DVec3::new(a.cos(), a.sin(), (k / n) as f64)
            })
            .collect();
        let mut quads = Vec::new();
        for j in 0..h {
            for i in 0..n {
                let k = (i + 1) % n;
                let (c, d) = if twist && k == 0 { (j * n, (j + 1) * n) } else { ((j + 1) * n + k, j * n + k) };
                quads.push(vec![j * n + i, d, c, (j + 1) * n + i]);
            }
        }
        PolyMesh::from_polygons(&p, &quads).unwrap()
    }

    fn edge(m: &PolyMesh, a: u64, b: u64) -> EdgeId {
        m.edge_between(VertexId(a), VertexId(b)).unwrap()
    }

    fn connected(m: &PolyMesh, path: &[EdgeId]) -> bool {
        path.windows(2).all(|w| {
            let (a, b) = (m.edge(w[0]).unwrap().v, m.edge(w[1]).unwrap().v);
            a.iter().any(|v| b.contains(v))
        })
    }

    #[test]
    fn loops_run_straight_and_close() {
        let m = grid(4, 3);
        // The middle row from (0,1) to (4,1), in walking order.
        let l = edge_loop(&m, edge(&m, 8, 9)).unwrap();
        assert_eq!(l, [edge(&m, 6, 7), edge(&m, 7, 8), edge(&m, 8, 9), edge(&m, 9, 10)]);
        // A border seed follows the border.
        assert_eq!(edge_loop(&m, edge(&m, 1, 2)).unwrap().len(), 14);

        let t = tube(6, 2, false);
        let l = edge_loop(&t, edge(&t, 7, 8)).unwrap();
        assert!(l.len() == 6 && connected(&t, &l));
        assert_eq!(edge_loop(&t, edge(&t, 1, 7)).unwrap().len(), 2, "a vertical loop ends at the rims");
        assert!(edge_loop(&t, EdgeId(999)).is_err());
    }

    #[test]
    fn the_rim_of_a_one_polygon_cap_is_no_loop() {
        // Three edges meet in every vertex of the rim: two of the rim and one of the wall.
        let t = tube(6, 1, false);
        let p: Vec<DVec3> = t.vertices().iter().map(|v| v.position).collect();
        let mut faces: Vec<Vec<usize>> = t.faces().iter().map(|f| f.vertices().map(|v| v.0 as usize - 1).collect()).collect();
        faces.push((6..12).collect());
        let m = PolyMesh::from_polygons(&p, &faces).unwrap();
        assert_eq!(edge_loop(&m, edge(&m, 7, 8)).unwrap(), [edge(&m, 7, 8)]);
        assert_eq!(edge_loop(&m, edge(&m, 1, 7)).unwrap().len(), 1, "a side edge has no way on");
        // The open end is a border, and that is one loop.
        assert_eq!(edge_loop(&m, edge(&m, 1, 2)).unwrap().len(), 6);
        // Closed by triangles around a middle vertex, four edges meet along the rim.
        let mut p = p;
        p.push(DVec3::Z);
        faces.pop();
        faces.extend((0..6).map(|i| vec![6 + i, 6 + (i + 1) % 6, 12]));
        let m = PolyMesh::from_polygons(&p, &faces).unwrap();
        let l = edge_path(&m, edge(&m, 7, 8)).unwrap();
        assert!(l.closed && l.edges.len() == 6 && connected(&m, &l.ids()) && l.vertices().len() == 6);
    }

    #[test]
    fn a_loop_stops_at_a_pole() {
        // A fan of five triangles: the hub has five edges.
        let mut p = vec![DVec3::ZERO];
        p.extend((0..5).map(|i| DVec3::new(f64::from(i).cos(), f64::from(i).sin(), 0.0)));
        let fan: Vec<Vec<usize>> = (0..5).map(|i| vec![0, 1 + i, 1 + (i + 1) % 5]).collect();
        let m = PolyMesh::from_polygons(&p, &fan).unwrap();
        assert_eq!(edge_loop(&m, edge(&m, 1, 2)).unwrap(), [edge(&m, 1, 2)]);
    }

    #[test]
    fn rings_cross_quads() {
        let m = grid(4, 3);
        let r = edge_ring(&m, edge(&m, 8, 9)).unwrap();
        assert_eq!(r, [edge(&m, 18, 19), edge(&m, 13, 14), edge(&m, 8, 9), edge(&m, 3, 4)]);
        let t = tube(6, 2, false);
        let q = ring_quads(&t, edge(&t, 1, 7)).unwrap();
        assert!(q.closed && !q.twisted && q.edges.len() == 6 && q.faces.len() == 6);
        assert!(q.edges.iter().all(|(_, v)| v[0].0 <= 6 && v[1].0 > 6), "tails stay on one side");
        for (i, f) in q.faces.iter().enumerate() {
            let has = |e: EdgeId| t.face(*f).unwrap().corners().any(|c| c.edge == e);
            assert!(has(q.edges[i].0) && has(q.edges[(i + 1) % 6].0));
        }
        let open = ring_quads(&m, edge(&m, 8, 9)).unwrap();
        for (i, f) in open.faces.iter().enumerate() {
            let has = |e: EdgeId| m.face(*f).unwrap().corners().any(|c| c.edge == e);
            assert!(has(open.edges[i].0) && has(open.edges[i + 1].0));
        }
        let moebius = tube(6, 1, true);
        let q = ring_quads(&moebius, edge(&moebius, 1, 7)).unwrap();
        assert!(q.closed && q.twisted);
    }

    #[test]
    fn borders_shells_and_perimeters() {
        let t = tube(6, 2, false);
        assert_eq!(boundary_edges(&t, edge(&t, 1, 2)).unwrap().len(), 6);
        assert!(matches!(boundary_edges(&t, edge(&t, 1, 7)), Err(TopoError::NoResult(_))));
        assert_eq!(shell_faces(&t, FaceId(3)).unwrap().len(), 12);

        // Two triangles touching in vertex 1: the borders stay apart.
        let p = [DVec3::ZERO, DVec3::X, DVec3::Y, -DVec3::X, -DVec3::Y];
        let bow = PolyMesh::from_polygons(&p, &[vec![0, 1, 2], vec![0, 3, 4]]).unwrap();
        assert_eq!(boundary_edges(&bow, edge(&bow, 1, 2)).unwrap().len(), 3);
        assert_eq!(shell_faces(&bow, FaceId(1)).unwrap(), [FaceId(1)]);

        let m = grid(4, 3);
        assert_eq!(perimeter_edges(&m, &[FaceId(1), FaceId(2)]).unwrap().len(), 6);
        assert_eq!(perimeter_edges(&m, &[FaceId(6), FaceId(6)]).unwrap().len(), 4);
    }

    #[test]
    fn grow_and_shrink_are_opposites_on_a_grid() {
        let m = grid(6, 6);
        let centre = [ComponentId::from(VertexId(25))];
        let g = grow(&m, &centre).unwrap();
        assert_eq!(g.len(), 9);
        assert_eq!(shrink(&m, &g).unwrap(), centre);
        let f = [ComponentId::from(FaceId(15))];
        let g = grow(&m, &f).unwrap();
        assert_eq!((g.len(), g[0]), (9, f[0]));
        assert_eq!(shrink(&m, &g).unwrap(), f);
        let all = m.component_ids(ComponentKind::Face);
        assert_eq!(shrink(&m, &all).unwrap().len(), 36, "nothing unselected to touch");
        assert_eq!(grow(&m, &[edge(&m, 25, 26).into()]).unwrap().len(), 7);
    }

    #[test]
    fn conversions() {
        use ComponentKind::{Edge, Face, Vertex};
        let m = grid(4, 3);
        let n = |set: &[ComponentId], to, rule| convert(&m, set, to, rule).unwrap().len();
        let (touched, contained) = (Convert::Touched, Convert::Contained);
        let f = [FaceId(6).into(), FaceId(7).into()];
        assert_eq!((n(&f, Vertex, touched), n(&f, Edge, touched)), (6, 7));
        assert_eq!((n(&f, Vertex, contained), n(&f, Edge, contained)), (0, 1));
        let corners = convert(&m, &f, Vertex, touched).unwrap();
        assert_eq!((n(&corners, Face, contained), n(&corners, Face, touched)), (2, 12));
        assert_eq!(n(&corners, Edge, contained), 7);
        let edges = convert(&m, &f[..1], Edge, touched).unwrap();
        assert_eq!((n(&edges, Face, contained), n(&edges, Face, touched)), (1, 5));
        assert_eq!(convert(&m, &f, Face, contained).unwrap(), f);
    }

    #[test]
    fn shortest_paths() {
        let m = grid(4, 3);
        let p = shortest_path(&m, VertexId(1), VertexId(20), false).unwrap();
        assert!(p.len() == 8 && p[0] == VertexId(1) && p[7] == VertexId(20));
        assert_eq!(shortest_path(&m, VertexId(3), VertexId(3), true).unwrap(), [VertexId(3)]);
        // By length the detour around a stretched vertex wins; by count it does not matter.
        let mut far = m.clone();
        far.set_position(VertexId(2), DVec3::new(1.0, -50.0, 0.0)).unwrap();
        let p = shortest_path(&far, VertexId(1), VertexId(3), true).unwrap();
        assert!(!p.contains(&VertexId(2)) && p.len() == 5);
        assert_eq!(shortest_path(&far, VertexId(1), VertexId(3), false).unwrap().len(), 3);
        let mut lone = m;
        let v = lone.add_vertex(DVec3::ONE);
        assert!(matches!(shortest_path(&lone, VertexId(1), v, true), Err(TopoError::NoResult(_))));
    }
}
