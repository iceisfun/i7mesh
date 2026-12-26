use crate::work::{Groups, Stop, finish_with_notes, lerp_uv, plain_face, stops, unchanged, weld};
use crate::{IdMap, OpError, OpOutput, OpResult};
use mesh_core::{Axis, ComponentId, DAffine3, DVec2, DVec3, EdgeId, FaceId, VertexId};
use mesh_topology::{Corner, Edge, Face, IdMarks, PolyMesh, Vertex};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mirror {
    pub axis: Axis,
    /// Position of the mirror plane along the axis, shape space, metres.
    pub offset: f64,
    /// Weld the seam: vertices within this distance of the plane are shared. `None` keeps two shells.
    pub weld: Option<f64>,
}

/// Adds the reflected copy to the mesh, and selects it. With a weld, seam vertices move exactly onto the
/// plane, and faces that lie in it are removed, since they would end up inside the joined solid. Loose
/// vertices and edges have no copy.
pub fn mirror(mesh: &PolyMesh, p: &Mirror) -> OpResult {
    if mesh.is_empty() {
        return Err(OpError::EmptyInput("the mesh has no vertices"));
    }
    if !p.offset.is_finite() {
        return Err(OpError::bad("offset", "is not a number"));
    }
    if p.weld.is_some_and(|d| !(d.is_finite() && d >= 0.0)) {
        return Err(OpError::bad("weld_distance", "must not be negative"));
    }
    let k = Axis::ALL.iter().position(|a| *a == p.axis).unwrap_or(0);
    let mut out = mesh.clone();
    let mut twin: HashMap<VertexId, VertexId> = HashMap::new();
    let mut seam: HashSet<VertexId> = HashSet::new();
    for v in mesh.vertices() {
        let mut q = v.position;
        if p.weld.is_some_and(|d| (q[k] - p.offset).abs() <= d) {
            q[k] = p.offset;
            out.set_position(v.id, q)?;
            seam.insert(v.id);
            twin.insert(v.id, v.id);
        } else {
            q[k] = 2.0 * p.offset - q[k];
            twin.insert(v.id, out.add_vertex(q));
        }
    }
    let mut inside: Vec<FaceId> = Vec::new();
    let mut select = Vec::new();
    for f in mesh.faces() {
        if f.vertices().all(|v| seam.contains(&v)) {
            inside.push(f.id);
            continue;
        }
        let ring: Vec<Stop> = stops(plain_face(mesh, f.id)?).into_iter().rev().map(|(v, uv)| (twin[&v], uv)).collect();
        select.push(out.add_face_with(&ring, f.material)?.into());
    }
    for e in mesh.edges() {
        if e.hard
            && let Some(copy) = out.edge_between(twin[&e.v[0]], twin[&e.v[1]])
        {
            out.set_hard(copy, true)?;
        }
    }
    let gone: HashSet<FaceId> = inside.iter().copied().collect();
    out.remove_faces(|f| gone.contains(&f.id));
    let r = finish_with_notes(mesh, out, IdMap::default(), select)?;
    Ok(match (p.weld, seam.len(), inside.len()) {
        (Some(_), 0, _) => r.with_warning("No vertex lies on the mirror plane, so nothing was welded", Vec::new()),
        (_, _, 0) => r,
        (_, _, n) => r.with_note(format!("{n} face(s) in the mirror plane were removed"), Vec::new()),
    })
}

/// One mesh from several, each brought into the common space by its matrix. Ids are renumbered; the
/// map of input `i` is `maps[i]` and lists every component. Overlapping volumes stay separate shells.
pub fn combine(parts: &[(&PolyMesh, DAffine3)]) -> Result<(PolyMesh, Vec<IdMap>), OpError> {
    if parts.len() < 2 {
        return Err(OpError::EmptyInput("select at least two meshes"));
    }
    let (mut vertices, mut edges, mut faces) = (Vec::new(), Vec::new(), Vec::new());
    let mut maps = Vec::with_capacity(parts.len());
    let mut corner = 0;
    for (mesh, matrix) in parts {
        let size = matrix.matrix3.determinant();
        if !matrix.is_finite() || !size.is_finite() || size == 0.0 {
            return Err(OpError::bad("transform", "flattens a mesh or is not finite"));
        }
        // Also turns the faces of a mirrored part, so that its outside stays out.
        let mut moved = (*mesh).clone();
        moved.transform(matrix);
        let mut map = IdMap::default();
        for v in moved.vertices() {
            let id = VertexId(vertices.len() as u64 + 1);
            vertices.push(Vertex { id, position: v.position });
            map.vertices.insert(v.id, vec![id]);
        }
        for e in moved.edges() {
            let id = EdgeId(edges.len() as u64 + 1);
            // Vertices are renumbered in order, so the lower one stays first.
            edges.push(Edge { id, v: e.v.map(|v| map.vertices[&v][0]), hard: e.hard });
            map.edges.insert(e.id, vec![id]);
        }
        for f in moved.faces() {
            let id = FaceId(faces.len() as u64 + 1);
            let mut renumber = |c: &Corner| {
                corner += 1;
                Corner {
                    id: mesh_core::CornerId(corner),
                    vertex: map.vertices[&c.vertex][0],
                    edge: map.edges[&c.edge][0],
                    uv: c.uv,
                }
            };
            let loops = f.loops.iter().map(|l| l.iter().map(&mut renumber).collect()).collect();
            faces.push(Face { id, loops, material: f.material });
            map.faces.insert(f.id, vec![id]);
        }
        maps.push(map);
    }
    Ok((PolyMesh::from_parts(vertices, edges, faces, IdMarks::default())?, maps))
}

/// One mesh per connected shell, in order of the lowest face id. Component ids are kept. Loose
/// vertices and edges stay with the first one.
pub fn separate(mesh: &PolyMesh) -> Result<Vec<PolyMesh>, OpError> {
    if mesh.faces().is_empty() {
        return Err(OpError::EmptyInput("the mesh has no faces"));
    }
    let adj = mesh.adjacency();
    let index: HashMap<FaceId, usize> = mesh.faces().iter().enumerate().map(|(i, f)| (f.id, i)).collect();
    let mut groups = Groups::new(index.len());
    for e in mesh.edges() {
        for w in adj.edge_uses(e.id).windows(2) {
            groups.join(index[&w[0].face], index[&w[1].face]);
        }
    }
    let mut shells: BTreeMap<usize, Vec<&Face>> = BTreeMap::new();
    for (i, f) in mesh.faces().iter().enumerate() {
        shells.entry(groups.root(i)).or_default().push(f);
    }
    let mut out = Vec::with_capacity(shells.len());
    for (n, faces) in shells.into_values().enumerate() {
        let mut edges: BTreeSet<EdgeId> = faces.iter().flat_map(|f| f.corners()).map(|c| c.edge).collect();
        let mut vertices: BTreeSet<VertexId> = faces.iter().flat_map(|f| f.vertices()).collect();
        if n == 0 {
            for e in mesh.edges().iter().filter(|e| adj.edge_uses(e.id).is_empty()) {
                edges.insert(e.id);
                vertices.extend(e.v);
            }
            vertices.extend(mesh.vertices().iter().map(|v| v.id).filter(|v| adj.vertex_edges(*v).is_empty()));
        }
        out.push(PolyMesh::from_parts(
            vertices.iter().filter_map(|v| mesh.vertex(*v)).copied().collect(),
            edges.iter().filter_map(|e| mesh.edge(*e)).copied().collect(),
            faces.into_iter().cloned().collect(),
            mesh.marks(),
        )?);
    }
    Ok(out)
}

/// More faces than this are refused before any work is done. The limit is that of the numbers of 32 bits in which
/// pictures and searches count corners; what memory allows ends much earlier on most computers, and callers look
/// at that.
const MOST_FACES: usize = 500_000_000;

/// Memory for a face of a finished mesh with its share of vertices and edges, what is derived from it for
/// drawing and picking, and what an operation holds while it makes it. Measured, and rounded up.
pub const FACE_BYTES: u64 = 1500;

/// How many faces [`subdivide`] makes.
pub fn subdivided_faces(mesh: &PolyMesh, levels: u32) -> usize {
    let corners: usize = mesh.faces().iter().map(|f| f.corners().count()).sum();
    corners.saturating_mul(4usize.saturating_pow(levels.saturating_sub(1)))
}

/// Catmull-Clark subdivision. Also used for the smooth preview of the viewport.
///
/// Open borders become smooth curves of their own and keep the corners where only one face meets.
/// Hard edges stay hard but are rounded like the others. Uvs are divided evenly, not smoothed. Old
/// vertices keep their ids, and the first part of a face keeps the id of the face.
pub fn subdivide(mesh: &PolyMesh, levels: u32) -> OpResult {
    if levels == 0 || levels > 6 {
        return Err(OpError::bad("levels", "must be between 1 and 6"));
    }
    if mesh.faces().is_empty() {
        return Err(OpError::EmptyInput("the mesh has no faces"));
    }
    let faces = subdivided_faces(mesh, levels);
    if faces > MOST_FACES {
        return Err(OpError::bad("levels", format!("would make {faces} faces; the limit is {MOST_FACES}")));
    }
    let mut r = subdivide_once(mesh)?;
    for _ in 1..levels {
        let next = subdivide_once(&r.mesh)?;
        let IdMap { edges, faces, .. } = &next.map;
        r.map.edges.values_mut().for_each(|l| *l = l.iter().flat_map(|e| edges[e].iter().copied()).collect());
        r.map.faces.values_mut().for_each(|l| *l = l.iter().flat_map(|f| faces[f].iter().copied()).collect());
        r.mesh = next.mesh;
    }
    r.select = r.map.faces.values().flatten().map(|f| (*f).into()).collect();
    Ok(r)
}

fn subdivide_once(mesh: &PolyMesh) -> OpResult {
    let adj = mesh.adjacency();
    let place = |v: VertexId| mesh.position(v).unwrap_or_default();
    let centre: HashMap<FaceId, DVec3> = mesh.faces().iter().map(|f| (f.id, mesh.face_center(f))).collect();
    let mut out = mesh.clone();
    let mut map = IdMap::default();
    let mut middle: HashMap<EdgeId, VertexId> = HashMap::new();
    for e in mesh.edges() {
        let uses = adj.edge_uses(e.id);
        let half = (place(e.v[0]) + place(e.v[1])) * 0.5;
        let at = match uses {
            [] => continue,
            [a, b] => (half + (centre[&a.face] + centre[&b.face]) * 0.5) * 0.5,
            _ => half,
        };
        let m = out.add_vertex(at);
        middle.insert(e.id, m);
        map.edges.insert(e.id, vec![out.ensure_edge(e.v[0], m)?, out.ensure_edge(m, e.v[1])?]);
    }
    for v in mesh.vertices() {
        let (edges, faces) = (adj.vertex_edges(v.id), adj.vertex_faces(v.id));
        if faces.is_empty() {
            continue;
        }
        let half = |e: &EdgeId| mesh.edge(*e).map_or(v.position, |e| (place(e.other(v.id)) + v.position) * 0.5);
        // Open edges, and edges with too many faces, are curves of their own.
        let rim: Vec<&EdgeId> = edges.iter().filter(|e| adj.edge_uses(**e).len() != 2).collect();
        let n = faces.len() as f64;
        let moved = match rim[..] {
            [] => {
                let q = faces.iter().map(|f| centre[f]).sum::<DVec3>() / n;
                let r = edges.iter().map(half).sum::<DVec3>() / edges.len() as f64;
                (q + 2.0 * r + (n - 3.0) * v.position) / n
            }
            [a, b] if faces.len() > 1 => (half(a) + half(b) + 2.0 * v.position) * 0.25,
            _ => v.position,
        };
        out.set_position(v.id, moved)?;
    }
    for f in mesh.faces() {
        let ring = stops(plain_face(mesh, f.id)?);
        let n = ring.len();
        let uv = ring.iter().map(|s| s.1).collect::<Option<Vec<DVec2>>>().map(|u| u.iter().sum::<DVec2>() / n as f64);
        let hub = (out.add_vertex(centre[&f.id]), uv);
        let half = |i: usize| (middle[&f.outer()[i].edge], lerp_uv(ring[i].1, ring[(i + 1) % n].1, 0.5));
        let parts = map.faces.entry(f.id).or_default();
        for (i, corner) in ring.iter().enumerate() {
            let quad = [*corner, half(i), hub, half((i + n - 1) % n)];
            parts.push(if i == 0 {
                out.set_face_loop(f.id, &quad)?;
                f.id
            } else {
                out.add_face_with(&quad, f.material)?
            });
        }
    }
    finish_with_notes(mesh, out, map, Vec::new())
}

/// Removes loose vertices and edges, zero-area faces and zero-length edges. The notes say what was
/// removed; open borders are never closed.
///
/// Edges up to `distance` long are zero-length. A face counts as zero-area when all its corners lie
/// within `distance` of one line. A flat triangle hands its middle vertex to the face across its long
/// side, so that a closed surface stays closed.
pub fn cleanup(mesh: &PolyMesh, distance: f64) -> Result<OpOutput, OpError> {
    if !(distance.is_finite() && distance >= 0.0) {
        return Err(OpError::bad("distance", "must not be negative"));
    }
    let mut map = IdMap::default();
    let mut notes = Vec::new();
    let mut now = mesh.clone();
    let mut say = |n: usize, what: &str| {
        if n > 0 {
            notes.push(format!("Removed {n} {what}"));
        }
    };

    // Zero-length edges, by welding their ends.
    let length = |m: &PolyMesh, e: &Edge| m.position(e.v[0]).unwrap_or_default().distance(m.position(e.v[1]).unwrap_or_default());
    let short: Vec<&Edge> = mesh.edges().iter().filter(|e| length(mesh, e) <= distance).collect();
    if !short.is_empty() {
        let index: HashMap<VertexId, usize> = mesh.vertices().iter().enumerate().map(|(i, v)| (v.id, i)).collect();
        let mut groups = Groups::new(index.len());
        short.iter().for_each(|e| groups.join(index[&e.v[0]], index[&e.v[1]]));
        let target: HashMap<VertexId, VertexId> = (short.iter().flat_map(|e| e.v))
            .map(|v| (v, mesh.vertices()[groups.root(index[&v])].id))
            .filter(|(a, b)| a != b)
            .collect();
        (now, map) = weld(mesh, &target, &[])?;
        say(short.len(), "zero-length edge(s)");
        say(mesh.faces().iter().filter(|f| now.face(f.id).is_none()).count(), "face(s) that collapsed with them");
    }

    // Flat faces. Handing a vertex over can flatten the neighbour, which is then looked at again.
    let (mut healed, mut dropped) = (0, 0);
    let mut todo: BTreeSet<FaceId> = now.faces().iter().map(|f| f.id).collect();
    while let Some(id) = todo.pop_first() {
        let Some(face) = now.face(id).filter(|f| is_flat(&now, f, distance)).cloned() else { continue };
        if let Some((next, neighbour)) = hand_over(&now, &face)? {
            healed += 1;
            now = next;
            todo.insert(neighbour);
        } else {
            dropped += 1;
            now.remove_face(id)?;
        }
    }
    say(healed + dropped, "face(s) without area");

    // Loose parts: those of the input, and what the steps above left behind.
    let adj = mesh.adjacency();
    say(mesh.edges().iter().filter(|e| adj.edge_uses(e.id).is_empty()).count(), "loose edge(s)");
    say(mesh.vertices().iter().filter(|v| adj.vertex_faces(v.id).is_empty()).count(), "loose vertex(es)");
    now.remove_unused(|_| true);
    if notes.is_empty() {
        return Ok(unchanged(mesh, "Nothing to clean up"));
    }
    map.edges.values_mut().for_each(|l| l.retain(|e| now.edge(*e).is_some()));
    map.vertices.values_mut().for_each(|l| l.retain(|v| now.vertex(*v).is_some()));
    map.faces.values_mut().for_each(|l| l.retain(|f| now.face(*f).is_some()));
    for (e, new) in &map.edges {
        if mesh.edge(*e).is_some_and(|e| e.hard) {
            for n in new {
                now.set_hard(*n, true)?;
            }
        }
    }
    let mut r = OpOutput::new(now, map, Vec::new());
    for n in notes {
        r = r.with_note(n, Vec::new());
    }
    if dropped > 0 {
        r = r.with_warning(
            format!("{dropped} of them had no neighbour to close the gap, which left it open"),
            Vec::<ComponentId>::new(),
        );
    }
    Ok(r)
}

/// All corners within `distance` of the line between the two that are farthest apart.
fn is_flat(mesh: &PolyMesh, face: &Face, distance: f64) -> bool {
    if face.loops.len() != 1 {
        return false;
    }
    let p = mesh.face_positions(face);
    let far = |a: DVec3| p.iter().copied().max_by(|x, y| x.distance_squared(a).total_cmp(&y.distance_squared(a))).unwrap_or(a);
    let a = far(p[0]);
    let line = far(a) - a;
    // Rounding alone keeps exactly collinear corners a little off their line.
    let limit = distance.max(line.length() * 1e-12);
    let unit = line.normalize_or_zero();
    p.iter().all(|q| (*q - a).cross(unit).length() <= limit)
}

/// Removes a flat triangle by putting its middle vertex into the face across its longest edge, which is
/// returned too. `None` when that is not possible.
fn hand_over(mesh: &PolyMesh, face: &Face) -> Result<Option<(PolyMesh, FaceId)>, OpError> {
    let l = face.outer();
    if l.len() != 3 {
        return Ok(None);
    }
    let p = mesh.face_positions(face);
    let i = (0..3).max_by(|a, b| p[*a].distance(p[(a + 1) % 3]).total_cmp(&p[*b].distance(p[(b + 1) % 3]))).unwrap_or(0);
    let middle = l[(i + 2) % 3].vertex;
    let adj = mesh.adjacency();
    let [a, b] = adj.edge_uses(l[i].edge) else { return Ok(None) };
    let other = if a.face == face.id { b.face } else { a.face };
    let Some(other) = mesh.face(other).filter(|f| f.id != face.id && f.loops.len() == 1) else { return Ok(None) };
    if other.vertices().any(|v| v == middle) {
        return Ok(None);
    }
    let Some(at_edge) = other.outer().iter().position(|c| c.edge == l[i].edge) else { return Ok(None) };
    let mut ring = stops(other);
    let next = ring[(at_edge + 1) % ring.len()];
    let place = |v: VertexId| mesh.position(v).unwrap_or_default();
    let (from, to, m) = (place(ring[at_edge].0), place(next.0), place(middle));
    let t = from.distance(m) / (from.distance(m) + m.distance(to)).max(f64::MIN_POSITIVE);
    let uv = lerp_uv(ring[at_edge].1, next.1, t);
    ring.insert(at_edge + 1, (middle, uv));
    let mut out = mesh.clone();
    out.remove_face(face.id)?;
    out.set_face_loop(other.id, &ring)?;
    Ok(Some((out, other.id)))
}
