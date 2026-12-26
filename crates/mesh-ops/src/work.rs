//! Shared parts of the operations: outlines, uv interpolation, shape checks and the final step that
//! cleans up, carries attributes over and refuses broken results.

use crate::{IdMap, OpError, OpOutput, OpResult};
use mesh_core::{ComponentId, DVec2, DVec3, EdgeId, FaceId, VertexId};
use mesh_topology::{EdgeUse, Face, PolyMesh, TopoError};
use std::collections::{BTreeSet, HashMap, HashSet};

/// A corner to be: its vertex and uv.
pub(crate) type Stop = (VertexId, Option<DVec2>);

pub(crate) fn refuse<T>(message: impl Into<String>, at: Vec<ComponentId>) -> Result<T, OpError> {
    Err(OpError::Unsupported { message: message.into(), at })
}

/// The face, if it is there and has no holes.
pub(crate) fn plain_face(mesh: &PolyMesh, id: FaceId) -> Result<&Face, OpError> {
    let f = mesh.face(id).ok_or(TopoError::Missing(id.into()))?;
    if f.loops.len() == 1 { Ok(f) } else { Err(TopoError::HasHoles(id).into()) }
}

/// The listed faces once each, in the given order.
pub(crate) fn plain_faces<'a>(mesh: &'a PolyMesh, ids: &[FaceId]) -> Result<Vec<&'a Face>, OpError> {
    let mut seen = HashSet::new();
    ids.iter().filter(|f| seen.insert(**f)).map(|f| plain_face(mesh, *f)).collect()
}

pub(crate) fn stops(face: &Face) -> Vec<Stop> {
    face.outer().iter().map(|c| (c.vertex, c.uv)).collect()
}

pub(crate) fn unique<T: Copy + Eq + std::hash::Hash>(ids: impl IntoIterator<Item = T>) -> Vec<T> {
    let mut seen = HashSet::new();
    ids.into_iter().filter(|i| seen.insert(*i)).collect()
}

pub(crate) fn at<T: Copy + Into<ComponentId>>(ids: &[T]) -> Vec<ComponentId> {
    ids.iter().map(|i| (*i).into()).collect()
}

/// Millimetres for messages, rounded down so that the printed limit itself is accepted.
pub(crate) fn mm(metres: f64) -> String {
    let v = metres * 1000.0;
    let scale = if v >= 1.0 { 1e3 } else { 1e6 };
    format!("{} mm", (v * scale).floor() / scale)
}

pub(crate) fn finite(name: &'static str, v: f64) -> Result<f64, OpError> {
    if v.is_finite() { Ok(v) } else { Err(OpError::bad(name, "is not a number")) }
}

pub(crate) fn whole(name: &'static str, v: u32, max: u32) -> Result<u32, OpError> {
    if (1..=max).contains(&v) { Ok(v) } else { Err(OpError::bad(name, format!("must be between 1 and {max}"))) }
}

/// Union-find over indices; the lowest index of a group is its root.
pub(crate) struct Groups(Vec<usize>);

impl Groups {
    pub fn new(n: usize) -> Self {
        Groups((0..n).collect())
    }
    pub fn root(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }
    pub fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        self.0[a.max(b)] = a.min(b);
    }
}

/// Two faces that walk the edge in opposite directions.
pub(crate) fn opposite_uses(uses: &[EdgeUse]) -> Option<(FaceId, FaceId)> {
    match uses {
        [a, b] if a.forward != b.forward && a.face != b.face => Some((a.face, b.face)),
        _ => None,
    }
}

/// Replaces corner `i` of a face by `lists[i]` (one or more stops) and records what its edges became.
pub(crate) fn reloop(out: &mut PolyMesh, map: &mut IdMap, face: &Face, lists: &[Vec<Stop>]) -> Result<(), OpError> {
    let ring: Vec<Stop> = lists.iter().flatten().copied().collect();
    out.set_face_loop(face.id, &ring)?;
    let n = lists.len();
    for (i, c) in face.outer().iter().enumerate() {
        if let (Some((a, _)), Some((b, _))) = (lists[i].last(), lists[(i + 1) % n].first())
            && let Some(e) = out.edge_between(*a, *b)
            && e != c.edge
        {
            became(map, c.edge, e);
        }
    }
    Ok(())
}

pub(crate) fn became(map: &mut IdMap, old: EdgeId, new: EdgeId) {
    let list = map.edges.entry(old).or_default();
    if !list.contains(&new) {
        list.push(new);
    }
}

fn is_bad(uses: &[EdgeUse]) -> bool {
    uses.len() > 2 || matches!(uses, [a, b] if a.forward == b.forward)
}

/// Edges with more than two faces or with disagreeing winding that the input did not have.
fn new_defects(old: &PolyMesh, out: &PolyMesh, map: &IdMap) -> Vec<EdgeId> {
    let (before, after) = (old.adjacency(), out.adjacency());
    let mut known: HashSet<EdgeId> = HashSet::new();
    for e in old.edges().iter().filter(|e| is_bad(before.edge_uses(e.id))) {
        known.insert(e.id);
        known.extend(map.edges.get(&e.id).into_iter().flatten());
    }
    out.edges().iter().map(|e| e.id).filter(|e| is_bad(after.edge_uses(*e)) && !known.contains(e)).collect()
}

fn settle(old: &PolyMesh, out: &mut PolyMesh, map: &mut IdMap) -> Result<(), OpError> {
    let before = old.adjacency();
    // Loose parts of the input stay; what this operation left behind goes.
    out.remove_unused(|c| match c {
        ComponentId::Edge(e) => old.edge(e).is_none() || !before.edge_uses(e).is_empty(),
        ComponentId::Vertex(v) => old.vertex(v).is_none() || !before.vertex_edges(v).is_empty(),
        ComponentId::Face(_) => false,
    });
    map.edges.retain(|e, new| {
        new.retain(|n| out.edge(*n).is_some());
        out.edge(*e).is_none()
    });
    for (e, new) in &map.edges {
        if old.edge(*e).is_some_and(|e| e.hard) {
            for n in new {
                out.set_hard(*n, true)?;
            }
        }
    }
    Ok(())
}

/// Last step of an operation that must not break the surface.
pub(crate) fn finish(old: &PolyMesh, mut out: PolyMesh, mut map: IdMap, select: Vec<ComponentId>) -> OpResult {
    settle(old, &mut out, &mut map)?;
    let bad = new_defects(old, &out, &map);
    if !bad.is_empty() {
        let ends = unique(bad.iter().filter_map(|e| out.edge(*e)).flat_map(|e| e.v));
        let seen = ends.into_iter().filter(|v| old.vertex(*v).is_some()).map(ComponentId::from).collect();
        let what = if bad.len() == 1 { "an edge".to_owned() } else { format!("{} edges", bad.len()) };
        return refuse(format!("This would leave {what} shared by more than two faces or with clashing sides"), seen);
    }
    Ok(OpOutput::new(out, map, select))
}

/// Last step of an operation that may, such as a weld: the finding becomes a note.
pub(crate) fn finish_with_notes(old: &PolyMesh, mut out: PolyMesh, mut map: IdMap, select: Vec<ComponentId>) -> OpResult {
    settle(old, &mut out, &mut map)?;
    let bad = new_defects(old, &out, &map);
    let r = OpOutput::new(out, map, select);
    Ok(match bad.len() {
        0 => r,
        n => {
            let edges = if n == 1 { "edge is".to_owned() } else { "edges are".to_owned() };
            r.with_warning(format!("{n} {edges} now shared by more than two faces or joined with clashing sides"), at(&bad))
        }
    })
}

/// Hard edges for a crease of more than 30 degrees at the edges of `faces`. An edge that was a soft
/// crease before stays soft: that was somebody's choice.
pub(crate) fn crease(old: &PolyMesh, r: &mut OpOutput, faces: &[FaceId]) -> Result<(), OpError> {
    let sharp = |m: &PolyMesh, e: EdgeId| -> Option<bool> {
        let adj = m.adjacency();
        let [a, b] = adj.edge_uses(e) else { return None };
        let n = |f: FaceId| m.face(f).map_or(DVec3::ZERO, |f| m.face_normal(f));
        let (a, b) = (n(a.face), n(b.face));
        Some(a == DVec3::ZERO || b == DVec3::ZERO || a.dot(b) < 0.75f64.sqrt() - 1e-9)
    };
    let edges: BTreeSet<EdgeId> =
        faces.iter().filter_map(|f| r.mesh.face(*f)).flat_map(|f| f.corners()).map(|c| c.edge).collect();
    let hard: Vec<EdgeId> =
        edges.into_iter().filter(|e| sharp(&r.mesh, *e) == Some(true) && sharp(old, *e) != Some(true)).collect();
    for e in hard {
        r.mesh.set_hard(e, true)?;
    }
    Ok(())
}

/// A face seen along its normal.
pub(crate) struct Flat {
    origin: DVec3,
    u: DVec3,
    v: DVec3,
}

impl Flat {
    pub fn new(origin: DVec3, normal: DVec3) -> Self {
        let u = normal.any_orthonormal_vector();
        Flat { origin, u, v: normal.cross(u) }
    }
    pub fn of(mesh: &PolyMesh, face: &Face) -> Option<Self> {
        let n = mesh.face_normal(face);
        (n != DVec3::ZERO).then(|| Flat::new(mesh.face_center(face), n))
    }
    pub fn at(&self, p: DVec3) -> DVec2 {
        DVec2::new((p - self.origin).dot(self.u), (p - self.origin).dot(self.v))
    }
    pub fn all(&self, p: &[DVec3]) -> Vec<DVec2> {
        p.iter().map(|p| self.at(*p)).collect()
    }
}

fn turn(a: DVec2, b: DVec2, c: DVec2) -> f64 {
    (b - a).perp_dot(c - a)
}

/// Counter-clockwise, with some area, and without touching or crossing itself.
pub(crate) fn is_simple(p: &[DVec2]) -> bool {
    let n = p.len();
    let size = p.iter().map(|q| q.distance_squared(p[0])).fold(0.0, f64::max);
    let area: f64 = (1..n.saturating_sub(1)).map(|i| turn(p[0], p[i], p[i + 1])).sum();
    if n < 3 || area <= 1e-12 * size {
        return false;
    }
    let crosses = |a: DVec2, b: DVec2, c: DVec2, d: DVec2| {
        let (lo, hi) = (a.min(b), a.max(b));
        if c.max(d).cmplt(lo).any() || c.min(d).cmpgt(hi).any() {
            return false;
        }
        turn(a, b, c) * turn(a, b, d) <= 0.0 && turn(c, d, a) * turn(c, d, b) <= 0.0
    };
    (0..n).all(|i| {
        let (a, b, c) = (p[i], p[(i + 1) % n], p[(i + 2) % n]);
        // The next edge may not run back over this one.
        let folds = turn(a, b, c) == 0.0 && (b - a).dot(c - b) < 0.0;
        !folds && (i + 2..n).filter(|j| (j + 1) % n != i).all(|j| !crosses(a, b, p[j], p[(j + 1) % n]))
    })
}

pub(crate) fn contains(p: &[DVec2], x: DVec2) -> bool {
    let mut inside = false;
    for (i, a) in p.iter().enumerate() {
        let b = p[(i + 1) % p.len()];
        if (a.y > x.y) != (b.y > x.y) && x.x < (b.x - a.x) * (x.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
    }
    inside
}

/// Whether a face still looks like itself after its corners moved: no edge turned around and the
/// outline did not run into itself. `new[i]` are the points that replace corner `i`.
pub(crate) fn keeps_shape(old: &[DVec3], new: &[Vec<DVec3>], normal: DVec3) -> bool {
    let n = old.len();
    let forward = (0..n).all(|i| {
        let k = (i + 1) % n;
        let edge = old[k] - old[i];
        match (new[i].last(), new[k].first()) {
            (Some(a), Some(b)) => (*b - *a).dot(edge) > 1e-9 * edge.length_squared(),
            _ => true,
        }
    });
    if !forward {
        return false;
    }
    let flat = Flat::new(old[0], normal);
    let ring: Vec<DVec3> = new.iter().flatten().copied().collect();
    is_simple(&flat.all(&ring)) || !is_simple(&flat.all(old))
}

/// The largest value in `0..high` that `ok` accepts, assuming it accepts everything below.
pub(crate) fn largest(high: f64, ok: impl Fn(f64) -> bool) -> f64 {
    let (mut lo, mut hi) = (0.0, high);
    for _ in 0..48 {
        let mid = 0.5 * (lo + hi);
        if ok(mid) { lo = mid } else { hi = mid }
    }
    lo
}

/// Uv of a point in the plane of a face, by mean value coordinates: linear maps stay linear, and
/// on an edge it is the plain interpolation along that edge. `None` when a corner has no uv.
pub(crate) fn uv_at(mesh: &PolyMesh, face: &Face, x: DVec3) -> Option<DVec2> {
    let l = face.outer();
    let uv: Vec<DVec2> = l.iter().map(|c| c.uv).collect::<Option<_>>()?;
    let flat = Flat::of(mesh, face)?;
    let p = flat.all(&mesh.face_positions(face));
    let x = flat.at(x);
    let n = p.len();
    let size = p.iter().map(|q| q.distance(x)).fold(0.0, f64::max);
    let mut half = vec![0.0; n];
    for i in 0..n {
        let k = (i + 1) % n;
        let (a, b) = (p[i] - x, p[k] - x);
        let (ra, rb) = (a.length(), b.length());
        if ra <= 1e-12 * size {
            return Some(uv[i]);
        }
        let area = a.perp_dot(b);
        if area.abs() <= 1e-12 * size * size {
            if a.dot(b) < 0.0 {
                return Some(uv[i].lerp(uv[k], ra / (ra + rb)));
            }
        } else {
            half[i] = (ra * rb - a.dot(b)) / area;
        }
    }
    let w: Vec<f64> = (0..n).map(|i| (half[(i + n - 1) % n] + half[i]) / p[i].distance(x)).collect();
    let total: f64 = w.iter().sum();
    let mixed = uv.iter().zip(&w).map(|(u, w)| *u * *w).sum::<DVec2>() / total;
    mixed.is_finite().then_some(mixed)
}

pub(crate) fn lerp_uv(a: Option<DVec2>, b: Option<DVec2>, t: f64) -> Option<DVec2> {
    Some(a?.lerp(b?, t))
}

/// Puts new vertices on edges, at the given fractions from the lower to the higher vertex id
/// (ascending, strictly between 0 and 1). Every face on the edge gets them. The old edges stay
/// behind without a face; [`finish`] removes them.
pub(crate) fn split_all(
    mesh: &PolyMesh,
    out: &mut PolyMesh,
    map: &mut IdMap,
    cuts: &std::collections::BTreeMap<EdgeId, Vec<f64>>,
) -> Result<HashMap<EdgeId, Vec<VertexId>>, OpError> {
    let adj = mesh.adjacency();
    let mut added: HashMap<EdgeId, Vec<VertexId>> = HashMap::new();
    let mut faces: BTreeSet<FaceId> = BTreeSet::new();
    for (id, fractions) in cuts {
        let e = mesh.edge(*id).ok_or(TopoError::Missing((*id).into()))?;
        let ends = e.v.map(|v| mesh.position(v).unwrap_or_default());
        let new: Vec<VertexId> = fractions.iter().map(|t| out.add_vertex(ends[0].lerp(ends[1], *t))).collect();
        let mut chain = vec![e.v[0]];
        chain.extend(&new);
        chain.push(e.v[1]);
        for w in chain.windows(2) {
            let piece = out.ensure_edge(w[0], w[1])?;
            became(map, *id, piece);
        }
        faces.extend(adj.edge_uses(*id).iter().map(|u| u.face));
        added.insert(*id, new);
    }
    for f in faces {
        let face = plain_face(mesh, f)?;
        let l = face.outer();
        let mut ring: Vec<Stop> = Vec::new();
        for (i, c) in l.iter().enumerate() {
            let next = &l[(i + 1) % l.len()];
            ring.push((c.vertex, c.uv));
            if let (Some(new), Some(fractions)) = (added.get(&c.edge), cuts.get(&c.edge)) {
                let on_edge = new.iter().zip(fractions);
                if c.vertex < next.vertex {
                    ring.extend(on_edge.map(|(v, t)| (*v, lerp_uv(c.uv, next.uv, *t))));
                } else {
                    ring.extend(on_edge.rev().map(|(v, t)| (*v, lerp_uv(c.uv, next.uv, 1.0 - *t))));
                }
            }
        }
        out.set_face_loop(f, &ring)?;
    }
    Ok(added)
}

/// Cuts a face from `a` to `b` through the `inner` stops. The face keeps the outline from `a`
/// forward to `b`; the rest becomes the new face that is returned. Both halves must be proper.
pub(crate) fn split_face(out: &mut PolyMesh, id: FaceId, a: VertexId, b: VertexId, inner: &[Stop]) -> Result<FaceId, OpError> {
    let face = plain_face(out, id)?.clone();
    let ring = stops(&face);
    let find = |v: VertexId| ring.iter().position(|c| c.0 == v).ok_or(TopoError::Missing(v.into()));
    let (i, k, n) = (find(a)?, find(b)?, ring.len());
    let span = |from: usize, to: usize| (0..=(to + n - from) % n).map(move |s| (from + s) % n);
    let mut kept: Vec<Stop> = span(i, k).map(|j| ring[j]).collect();
    kept.extend(inner.iter().rev());
    let mut rest: Vec<Stop> = span(k, i).map(|j| ring[j]).collect();
    rest.extend(inner);
    if kept.len() < 3 || rest.len() < 3 {
        return refuse(format!("Vertices {a} and {b} are already joined by an edge"), at(&[a, b]));
    }
    if let Some(flat) = Flat::of(out, &face) {
        let shape = |r: &[Stop]| flat.all(&r.iter().map(|s| out.position(s.0).unwrap_or_default()).collect::<Vec<_>>());
        if is_simple(&shape(&ring)) && !(is_simple(&shape(&kept)) && is_simple(&shape(&rest))) {
            return refuse("The cut would leave the face or make a part without area", vec![id.into()]);
        }
    }
    out.set_face_loop(id, &kept)?;
    Ok(out.add_face_with(&rest, face.material)?)
}

/// The input as it was, with the reason why nothing happened.
pub(crate) fn unchanged(mesh: &PolyMesh, why: impl Into<String>) -> OpOutput {
    OpOutput::new(mesh.clone(), IdMap::default(), Vec::new()).with_note(why, Vec::new())
}

/// The faces around a vertex in order, counter-clockwise seen from outside. `edges[i]` leaves the
/// vertex in `faces[i]` and `edges[i + 1]` arrives there; an open fan has one edge more than faces.
pub(crate) struct Fan {
    pub edges: Vec<EdgeId>,
    pub faces: Vec<FaceId>,
    pub closed: bool,
}

impl Fan {
    /// `None` when the vertex joins separate fans, has loose or crowded edges, or faces that
    /// disagree on their outside.
    pub fn around(mesh: &PolyMesh, v: VertexId) -> Option<Self> {
        let adj = mesh.adjacency();
        // (leaving, arriving) edge of the vertex in a face.
        let ends = |f: FaceId| {
            let l = mesh.face(f).filter(|f| f.loops.len() == 1)?.outer();
            let i = l.iter().position(|c| c.vertex == v)?;
            Some((l[i].edge, l[(i + l.len() - 1) % l.len()].edge))
        };
        let around = adj.vertex_faces(v);
        let open = around.iter().copied().find(|f| ends(*f).is_some_and(|(leaving, _)| adj.is_border(leaving)));
        let first = open.or_else(|| around.first().copied())?;
        let mut fan = Fan { edges: vec![ends(first)?.0], faces: Vec::new(), closed: open.is_none() };
        let mut face = first;
        loop {
            let (_, arriving) = ends(face)?;
            fan.faces.push(face);
            let uses = adj.edge_uses(arriving);
            if uses.len() == 1 {
                fan.edges.push(arriving);
                if fan.closed {
                    return None;
                }
                break;
            }
            let (a, b) = opposite_uses(uses)?;
            face = if a == face { b } else { a };
            if face == first {
                break;
            }
            if fan.faces.len() > around.len() {
                return None;
            }
            fan.edges.push(arriving);
        }
        (fan.faces.len() == around.len() && fan.edges.len() == adj.vertex_edges(v).len()).then_some(fan)
    }

    pub fn require(mesh: &PolyMesh, v: VertexId) -> Result<Self, OpError> {
        let why = "The faces around this vertex do not form one clean fan";
        Self::around(mesh, v).map_or_else(|| refuse(why, vec![v.into()]), Ok)
    }

    /// Index of the edge after `i`.
    pub fn next(&self, i: usize) -> usize {
        (i + 1) % self.edges.len()
    }
}

/// Uv of a vertex if all faces around it agree on it.
pub(crate) fn shared_uv(mesh: &PolyMesh, v: VertexId) -> Option<DVec2> {
    let adj = mesh.adjacency();
    let mut all = adj.vertex_faces(v).iter().map(|f| corner_uv(mesh, *f, v));
    let first = all.next()??;
    all.all(|uv| uv.is_some_and(|uv| uv.abs_diff_eq(first, 1e-9))).then_some(first)
}

pub(crate) fn corner_uv(mesh: &PolyMesh, f: FaceId, v: VertexId) -> Option<DVec2> {
    mesh.face(f)?.corners().find(|c| c.vertex == v)?.uv
}

/// Moves vertices onto others: `target` names the survivor of every vertex that goes. Faces lose the
/// corners that fall together, vanish when fewer than three are left, and are divided where their
/// outline now touches itself.
pub(crate) fn weld(
    mesh: &PolyMesh,
    target: &HashMap<VertexId, VertexId>,
    positions: &[(VertexId, DVec3)],
) -> Result<(PolyMesh, IdMap), OpError> {
    let adj = mesh.adjacency();
    let to = |v: VertexId| target.get(&v).copied().unwrap_or(v);
    let mut out = mesh.clone();
    let mut map = IdMap::default();
    for (v, p) in positions {
        out.set_position(*v, *p)?;
    }
    let moved: BTreeSet<VertexId> = target.iter().filter(|(a, b)| a != b).map(|(a, _)| *a).collect();
    let faces: BTreeSet<FaceId> = moved.iter().flat_map(|v| adj.vertex_faces(*v)).copied().collect();
    let mut gone = HashSet::new();
    for id in &faces {
        let face = plain_face(mesh, *id)?;
        let mut ring: Vec<Stop> = Vec::new();
        let mut loops: Vec<Vec<Stop>> = Vec::new();
        for (v, uv) in stops(face) {
            let v = to(v);
            if let Some(i) = ring.iter().position(|s| s.0 == v) {
                // Back at a vertex of this outline: what lies between is a loop of its own.
                loops.push(ring.split_off(i));
            }
            ring.push((v, uv));
        }
        loops.push(ring);
        loops.retain(|l| l.len() >= 3);
        let mut parts = Vec::new();
        for l in &loops {
            parts.push(if parts.is_empty() {
                out.set_face_loop(*id, l)?;
                *id
            } else {
                out.add_face_with(l, face.material)?
            });
        }
        if parts.is_empty() {
            gone.insert(*id);
        } else if parts.len() > 1 {
            map.faces.insert(*id, parts);
        }
    }
    out.remove_faces(|f| gone.contains(&f.id));
    for e in moved.iter().flat_map(|v| adj.vertex_edges(*v)).filter_map(|e| mesh.edge(*e)) {
        map.edges.entry(e.id).or_default();
        if let Some(new) = out.edge_between(to(e.v[0]), to(e.v[1])) {
            became(&mut map, e.id, new);
        }
    }
    // Nothing may hold on to the old vertices, loose edges included.
    out.remove_unused(|c| match c {
        ComponentId::Edge(e) => out_of_use(mesh, e, &moved),
        ComponentId::Vertex(v) => moved.contains(&v),
        ComponentId::Face(_) => false,
    });
    map.vertices = moved.iter().map(|v| (*v, vec![to(*v)])).collect();
    Ok((out, map))
}

fn out_of_use(mesh: &PolyMesh, e: EdgeId, moved: &BTreeSet<VertexId>) -> bool {
    mesh.edge(e).is_some_and(|e| e.v.iter().any(|v| moved.contains(v)))
}
