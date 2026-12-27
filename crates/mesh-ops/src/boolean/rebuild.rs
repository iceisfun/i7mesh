//! From the triangles of the kernel back to polygons: pieces of one source face are joined again,
//! regions with holes are cut into proper outlines, and ids, uvs and hard edges are carried over.

use super::kernel::{Solved, Soup};
use super::{BooleanOutput, partition};
use crate::watch::{Cancelled, Watch};
use crate::work::{Flat, Groups, Stop, became, stops, uv_at};
use crate::{IdMap, OpError};
use mesh_core::{ComponentId, DVec2, DVec3, EdgeId, FaceId, VertexId};
use mesh_topology::{Face, PolyMesh, TopoError, triangulate_face};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// A flat part of a source face: all of it, or one triangle of a face that is not flat.
pub(super) struct Facet {
    /// Index into the faces of the mesh.
    pub face: usize,
    /// Corners of the face.
    pub triangles: Vec<[usize; 3]>,
    pub whole: bool,
}

/// An operand in the space of the result.
pub(super) struct Side<'a> {
    pub mesh: &'a PolyMesh,
    pub facets: Vec<Facet>,
    /// Tags of the kernel are `first_tag` + index into `facets`.
    pub first_tag: u32,
}

impl<'a> Side<'a> {
    pub fn new(mesh: &'a PolyMesh, first_tag: u32, watch: &Watch) -> Result<Self, Cancelled> {
        let mut facets = Vec::new();
        for (face, f) in mesh.faces().iter().enumerate() {
            watch.every(face)?;
            let mut triangles = triangulate_face(mesh, f);
            if triangles.len() == 1 || is_flat(mesh, f) {
                if let Some(flat) = Flat::of(mesh, f).filter(|_| triangles.len() > 1) {
                    partition::improve(&mut triangles, &flat.all(&mesh.face_positions(f)));
                }
                facets.push(Facet { face, triangles, whole: true });
            } else {
                facets.extend(triangles.into_iter().map(|t| Facet { face, triangles: vec![t], whole: false }));
            }
        }
        Ok(Side { mesh, facets, first_tag })
    }
}

fn is_flat(mesh: &PolyMesh, face: &Face) -> bool {
    let n = mesh.face_normal(face);
    let p = mesh.face_positions(face);
    let (o, size) = (p[0], p.iter().map(|q| q.distance(p[0])).fold(0.0, f64::max));
    n != DVec3::ZERO && p.iter().all(|q| (*q - o).dot(n).abs() <= 1e-7 * size)
}

/// Which source face a polygon lies in: operand and index of the face.
type Origin = (usize, usize);

/// What is left of every source face: outlines of vertices of the result.
type Polygons = BTreeMap<Origin, Vec<Vec<usize>>>;

pub(super) fn rebuild(
    sides: [&Side<'_>; 2],
    input: &[Soup; 2],
    solved: &Solved,
    tolerance: f64,
    place: impl Fn(DVec3) -> DVec3,
    watch: &Watch,
) -> Result<BooleanOutput, OpError> {
    let known = Known::new(sides, input, &solved.soup, watch)?;
    let position: Vec<DVec3> = (solved.soup.positions.iter().zip(&known.source))
        .map(|(p, s)| match s {
            Some((side, v)) => sides[*side].mesh.vertices()[*v].position,
            None => place(*p),
        })
        .collect();
    // Polygons as they should be; plain triangles if that went wrong somewhere, which are never wrong.
    for plain in [false, true] {
        watch.reach(0.7)?;
        let Some(polygons) = polygons(sides, &solved.soup, &known, &position, tolerance, plain, watch)? else { continue };
        watch.reach(0.8)?;
        let out = match assemble(sides, &known, &position, polygons, tolerance, watch) {
            Ok(out) => out,
            Err(OpError::Cancelled) => return Err(OpError::Cancelled),
            Err(_) => continue,
        };
        watch.reach(0.95)?;
        let s = out.mesh.stats();
        let slack = 1e-7 * solved.volume.abs() + 10.0 * tolerance * s.area;
        if (s.signed_volume - solved.volume).abs() <= slack && (s.closed || plain && s.border_edges == 0) {
            return Ok(out);
        }
    }
    crate::work::refuse("The result could not be put together. Moving a mesh a little may help", Vec::new())
}

/// Whether every triangle lies in the plane of the facet that it is said to come from. A result that passes
/// has only surface of the operands.
pub(super) fn is_faithful(
    sides: [&Side<'_>; 2],
    input: &[Soup; 2],
    out: &Soup,
    tolerance: f64,
    watch: &Watch,
) -> Result<bool, Cancelled> {
    // The largest triangle of a facet gives its plane, the others how far it may be off.
    let mut planes: HashMap<u32, (DVec3, DVec3, f64)> = HashMap::new();
    let all = || input.iter().flat_map(|s| s.triangles.iter().zip(&s.tags).map(|(t, tag)| (t.map(|v| s.positions[v]), *tag)));
    for (i, (p, tag)) in all().enumerate() {
        watch.every(i)?;
        let n = area2(p);
        let plane = planes.entry(tag).or_insert((p[0], n, 0.0));
        if n.length() > plane.1.length() {
            *plane = (p[0], n, 0.0);
        }
    }
    planes.values_mut().for_each(|p| p.1 = p.1.normalize_or_zero());
    let off = |(o, n, _): &(DVec3, DVec3, f64), p: [DVec3; 3]| p.map(|p| (p - *o).dot(*n).abs()).into_iter().fold(0.0, f64::max);
    for (i, (p, tag)) in all().enumerate() {
        watch.every(i)?;
        if let Some(plane) = planes.get_mut(&tag) {
            plane.2 = off(plane, p).max(plane.2);
        }
    }
    let last = sides[1].first_tag + sides[1].facets.len() as u32;
    let fits =
        |plane: &(DVec3, DVec3, f64), t: &[usize; 3]| off(plane, t.map(|v| out.positions[v])) <= 2.0 * plane.2 + 10.0 * tolerance;
    for (i, (t, tag)) in out.triangles.iter().zip(&out.tags).enumerate() {
        watch.every(i)?;
        if *tag >= last || !planes.get(tag).is_some_and(|plane| fits(plane, t)) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The source vertices that the vertices of the result are.
struct Known {
    source: Vec<Option<(usize, usize)>>,
}

impl Known {
    fn new(sides: [&Side<'_>; 2], input: &[Soup; 2], out: &Soup, watch: &Watch) -> Result<Self, Cancelled> {
        let key = |p: DVec3| (p + DVec3::ZERO).to_array().map(f64::to_bits);
        let mut at: HashMap<[u64; 3], Vec<(usize, usize)>> = HashMap::new();
        for (side, s) in input.iter().enumerate() {
            for (i, p) in s.positions.iter().enumerate() {
                watch.every(i)?;
                at.entry(key(*p)).or_default().push((side, i));
            }
        }
        // Where several vertices share a place, those go together that have a face in common.
        let mut faces: Vec<BTreeSet<Origin>> = vec![BTreeSet::new(); out.positions.len()];
        for (i, (t, tag)) in out.triangles.iter().zip(&out.tags).enumerate() {
            watch.every(i)?;
            let o = origin(sides, *tag);
            t.iter().for_each(|v| faces[*v].extend([o]));
        }
        let index = sides.map(|s| s.mesh.faces().iter().enumerate().map(|(i, f)| (f.id, i)).collect::<HashMap<FaceId, usize>>());
        let adjacency = sides.map(|s| s.mesh.adjacency());
        watch.check()?;
        let touches = |(side, v): (usize, usize), out: usize| {
            let id = sides[side].mesh.vertices()[v].id;
            adjacency[side].vertex_faces(id).iter().any(|f| faces[out].contains(&(side, index[side][f])))
        };
        let mut source = vec![None; out.positions.len()];
        for strict in [true, false] {
            for (i, p) in out.positions.iter().enumerate().filter(|(i, _)| !faces[*i].is_empty()) {
                watch.every(i)?;
                let Some(list) = at.get_mut(&key(*p)).filter(|_| source[i].is_none()) else { continue };
                if let Some(k) = list.iter().position(|s| !strict || touches(*s, i)) {
                    source[i] = Some(list.remove(k));
                }
            }
        }
        Ok(Known { source })
    }
}

fn origin(sides: [&Side<'_>; 2], tag: u32) -> Origin {
    let side = usize::from(tag >= sides[1].first_tag);
    (side, sides[side].facets[(tag - sides[side].first_tag) as usize].face)
}

fn area2(p: [DVec3; 3]) -> DVec3 {
    (p[1] - p[0]).cross(p[2] - p[0])
}

/// What the kernel left of every source face, as simple outlines of vertices of the result. `None`
/// when that did not work out; `plain` keeps all triangles.
fn polygons(
    sides: [&Side<'_>; 2],
    out: &Soup,
    known: &Known,
    position: &[DVec3],
    tolerance: f64,
    plain: bool,
    watch: &Watch,
) -> Result<Option<Polygons>, Cancelled> {
    let mut made: Polygons = BTreeMap::new();
    if plain {
        for (t, tag) in out.triangles.iter().zip(&out.tags) {
            made.entry(origin(sides, *tag)).or_default().push(t.to_vec());
        }
        return Ok(Some(made));
    }

    // A face that is not flat becomes one again only when all of it is still there.
    let mut left: HashMap<u32, f64> = HashMap::new();
    for (t, tag) in out.triangles.iter().zip(&out.tags) {
        *left.entry(*tag).or_default() += area2(t.map(|v| position[v])).length();
    }
    let mut broken: HashSet<Origin> = HashSet::new();
    for s in sides {
        for (i, f) in s.facets.iter().enumerate().filter(|(_, f)| !f.whole) {
            let outer = s.mesh.faces()[f.face].outer();
            let was = area2(f.triangles[0].map(|i| s.mesh.position(outer[i].vertex).unwrap_or_default())).length();
            let tag = s.first_tag + i as u32;
            if (left.get(&tag).copied().unwrap_or(0.0) - was).abs() > 1e-9 * was {
                broken.insert(origin(sides, tag));
            }
        }
    }
    // Triangles with the same key belong to one polygon if they are connected.
    let key = |tag: u32| {
        let o = origin(sides, tag);
        (o, if broken.contains(&o) { tag } else { 0 })
    };
    let mut half: HashMap<[usize; 2], Vec<usize>> = HashMap::new();
    for (i, t) in out.triangles.iter().enumerate() {
        watch.every(i)?;
        (0..3).for_each(|k| half.entry([t[k], t[(k + 1) % 3]]).or_default().push(i));
    }
    let across = |a: usize, b: usize| match (half.get(&[a, b])?.as_slice(), half.get(&[b, a])?.as_slice()) {
        ([_], [t]) => Some(*t),
        _ => None,
    };
    let keys: Vec<(Origin, u32)> = out.tags.iter().map(|tag| key(*tag)).collect();
    let inner = |t: usize, a: usize, b: usize| across(a, b).filter(|o| keys[*o] == keys[t]);
    let mut groups = Groups::new(out.triangles.len());
    for (i, t) in out.triangles.iter().enumerate() {
        watch.every(i)?;
        for k in 0..3 {
            if let Some(o) = inner(i, t[k], t[(k + 1) % 3]) {
                groups.join(i, o);
            }
        }
    }

    // Outlines, following the surface where a region touches itself in a point.
    let mut regions: BTreeMap<usize, Vec<Vec<usize>>> = BTreeMap::new();
    let mut walked: HashSet<(usize, usize)> = HashSet::new();
    for (i, t) in out.triangles.iter().enumerate() {
        watch.every(i)?;
        for k in 0..3 {
            if inner(i, t[k], t[(k + 1) % 3]).is_some() {
                continue;
            }
            let (mut tri, mut c, mut outline) = (i, k, Vec::new());
            while walked.insert((tri, c)) {
                outline.push(out.triangles[tri][c]);
                c = (c + 1) % 3;
                // Around the vertex to the next side that is on the rim.
                loop {
                    let (a, b) = (out.triangles[tri][c], out.triangles[tri][(c + 1) % 3]);
                    let Some(o) = inner(tri, a, b) else { break };
                    tri = o;
                    let Some(at) = out.triangles[o].iter().position(|v| *v == a) else { return Ok(None) };
                    c = at;
                }
            }
            if !outline.is_empty() {
                regions.entry(groups.root(i)).or_default().push(outline);
            }
        }
    }

    zip(&mut regions, position, known, tolerance);
    watch.check()?;

    // Vertices that only the triangles needed: two outlines pass straight through.
    let mut leaves: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for l in regions.values().flatten() {
        (0..l.len()).for_each(|i| leaves.entry(l[i]).or_default().push(l[(i + 1) % l.len()]));
    }
    let mut rim: HashSet<[usize; 2]> = leaves.iter().flat_map(|(a, l)| l.iter().map(|b| [*a, *b])).collect();
    let mut sizes: Vec<usize> = Vec::new();
    let mut member: HashMap<usize, Vec<usize>> = HashMap::new();
    for l in regions.values().flatten() {
        l.iter().for_each(|v| member.entry(*v).or_default().push(sizes.len()));
        sizes.push(l.len());
    }
    let mut before: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    leaves.iter().for_each(|(a, l)| l.iter().for_each(|b| before.entry(*b).or_default().push(*a)));
    let own_choice = |v: usize| {
        known.source[v].is_some_and(|(side, i)| {
            let mesh = sides[side].mesh;
            mesh.adjacency().vertex_edges(mesh.vertices()[i].id).len() == 2
        })
    };
    let mut gone: HashSet<usize> = HashSet::new();
    for v in 0..position.len() {
        watch.every(v)?;
        let Some([a, b]) = leaves.get(&v).and_then(|l| <[usize; 2]>::try_from(l.as_slice()).ok()) else { continue };
        let mut back = before.get(&v).cloned().unwrap_or_default();
        back.sort_unstable();
        let (u, w) = (position[v] - position[a], position[b] - position[v]);
        let off = u.cross(w).length();
        let straight = u.dot(w) > 0.0 && off <= 1e-6 * u.length() * w.length() && off <= tolerance * (u + w).length();
        let on = &member[&v];
        if a == b || back != [a.min(b), a.max(b)] || !straight || own_choice(v) {
            continue;
        }
        if rim.contains(&[a, b]) || rim.contains(&[b, a]) || on.iter().any(|l| sizes[*l] <= 3) {
            continue;
        }
        on.iter().for_each(|l| sizes[*l] -= 1);
        gone.insert(v);
        for (x, y) in [(a, b), (b, a)] {
            rim.remove(&[x, v]);
            rim.remove(&[v, x]);
            rim.insert([x, y]);
            for list in [&mut leaves, &mut before] {
                if let Some(e) = list.get_mut(&x).and_then(|l| l.iter_mut().find(|e| **e == v)) {
                    *e = y;
                }
            }
        }
    }

    for (i, (first, mut loops)) in regions.into_iter().enumerate() {
        watch.every(i)?;
        loops.iter_mut().for_each(|l| l.retain(|v| !gone.contains(v)));
        let list = made.entry(keys[first].0).or_default();
        let mut seen = HashSet::new();
        if loops.len() == 1 && loops[0].iter().all(|v| seen.insert(*v)) {
            list.append(&mut loops);
            continue;
        }
        let normal: DVec3 = (loops.iter())
            .map(|l| (1..l.len() - 1).map(|i| area2([l[0], l[i], l[i + 1]].map(|v| position[v]))).sum::<DVec3>())
            .sum();
        let Some(normal) = normal.try_normalize() else { return Ok(None) };
        let flat = Flat::new(position[loops[0][0]], normal);
        let turn = |l: &Vec<usize>| partition::loop_area(&l.iter().map(|v| flat.at(position[*v])).collect::<Vec<DVec2>>());
        loops.sort_by(|a, b| turn(b).total_cmp(&turn(a)));
        let Some(pieces) = partition::split(&loops, |v| flat.at(position[v]), tolerance) else { return Ok(None) };
        list.extend(pieces);
    }
    dissolve_slivers(&mut made, position, tolerance, watch)?;
    Ok(Some(made))
}

/// Closes folds. Where parts of the result touch along an edge, the kernel may join them by a flap without
/// thickness, which goes out along the edge and back again. The two sides of the edge are the same then.
fn zip(regions: &mut BTreeMap<usize, Vec<Vec<usize>>>, position: &[DVec3], known: &Known, tolerance: f64) {
    let mut same = Groups::new(position.len());
    let mut any = false;
    for l in regions.values_mut().flatten() {
        while let Some(i) = (0..l.len()).find(|i| {
            let (a, b) = (l[*i], l[(i + 2) % l.len()]);
            l.len() > 2 && a != b && position[a].distance(position[b]) <= tolerance
        }) {
            let (tip, end) = ((i + 1) % l.len(), (i + 2) % l.len());
            same.join(l[i], l[end]);
            any = true;
            let gone = [tip, end];
            let mut k = 0;
            l.retain(|_| {
                k += 1;
                !gone.contains(&(k - 1))
            });
        }
    }
    if !any {
        return;
    }
    // The one that is a vertex of the input stands for all of them.
    let mut best: HashMap<usize, usize> = HashMap::new();
    for v in 0..position.len() {
        let b = best.entry(same.root(v)).or_insert(v);
        if known.source[*b].is_none() && known.source[v].is_some() {
            *b = v;
        }
    }
    for list in regions.values_mut() {
        list.iter_mut().flatten().for_each(|v| *v = best[&same.root(*v)]);
        list.retain(|l| l.len() >= 3);
    }
    regions.retain(|_, l| !l.is_empty());
}

/// Dissolves polygons without area. Their corners lie on one line, along the side of another polygon.
/// That one takes the corners in, and where it had one of them already, touching itself there, it falls
/// into two.
fn dissolve_slivers(made: &mut Polygons, position: &[DVec3], tolerance: f64, watch: &Watch) -> Result<(), Cancelled> {
    let distance = |a: usize, b: usize| position[a].distance(position[b]);
    // The index of the longest side, if all other corners lie on it, one after the other.
    let flat = |l: &[usize]| -> Option<usize> {
        let n = l.len();
        let k = (0..n).max_by(|a, b| distance(l[*a], l[(a + 1) % n]).total_cmp(&distance(l[*b], l[(b + 1) % n])))?;
        let (x, y) = (position[l[k]], position[l[(k + 1) % n]]);
        let along = (y - x).normalize_or_zero();
        let mut last = f64::MAX;
        let fits = (1..=n).map(|i| position[l[(k + i) % n]] - x).all(|d| {
            let t = d.dot(along);
            let ok = (d - along * t).length() <= tolerance && t <= last + tolerance;
            last = t;
            ok
        });
        fits.then_some(k)
    };
    let mut all: Vec<(Origin, Vec<usize>)> =
        std::mem::take(made).into_iter().flat_map(|(o, list)| list.into_iter().map(move |l| (o, l))).collect();
    let mut todo: Vec<usize> = (0..all.len()).filter(|i| flat(&all[*i].1).is_some()).collect();
    while let Some(i) = todo.pop() {
        watch.check()?;
        let l = all[i].1.clone();
        let Some(k) = flat(&l).filter(|_| l.len() >= 3) else { continue };
        let n = l.len();
        let (x, y) = (l[k], l[(k + 1) % n]);
        let next = |l: &[usize], j: usize| l[(j + 1) % l.len()];
        let found = all.iter().enumerate().filter(|(j, _)| *j != i).find_map(|(j, (_, m))| {
            let at = (0..m.len()).find(|at| m[*at] == y && next(m, *at) == x)?;
            Some((j, at))
        });
        let Some((j, at)) = found else { continue };
        all[i].1.clear();
        let mut ring = std::mem::take(&mut all[j].1);
        ring.splice(at + 1..at + 1, (2..n).map(|s| l[(k + s) % n]));
        // Take out the loop between two visits of the same vertex until there are none.
        let mut parts = Vec::new();
        let mut open: Vec<usize> = Vec::new();
        for v in ring {
            if let Some(from) = open.iter().position(|u| *u == v) {
                parts.push(open.split_off(from));
            }
            open.push(v);
        }
        parts.push(open);
        parts.retain(|p| p.len() >= 3);
        for (slot, part) in std::iter::once(j).chain(all.len()..).zip(parts) {
            if slot == j {
                all[j].1 = part;
            } else {
                all.push((all[j].0, part));
            }
            if flat(&all[slot].1).is_some() {
                todo.push(slot);
            }
        }
    }
    for (o, l) in all.into_iter().filter(|(_, l)| !l.is_empty()) {
        made.entry(o).or_default().push(l);
    }
    Ok(())
}

/// The outline turned so that it begins at the first of these vertices that it has, or at its lowest
/// place, so that it does not depend on how the kernel went about it.
fn canonical(l: &mut [usize], prefer: &HashMap<usize, usize>, position: &[DVec3]) {
    let rank = |v: usize| prefer.get(&v).copied().unwrap_or(usize::MAX);
    let start = (0..l.len()).min_by(|a, b| rank(l[*a]).cmp(&rank(l[*b])).then(by_place(position[l[*a]], position[l[*b]])));
    l.rotate_left(start.unwrap_or(0));
}

fn by_place(a: DVec3, b: DVec3) -> std::cmp::Ordering {
    a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)).then(a.z.total_cmp(&b.z))
}

fn assemble(
    sides: [&Side<'_>; 2],
    known: &Known,
    position: &[DVec3],
    mut polygons: Polygons,
    tolerance: f64,
    watch: &Watch,
) -> Result<BooleanOutput, OpError> {
    let old = sides[0].mesh;
    let mut out = old.clone();
    let mut maps = [IdMap::default(), IdMap::default()];
    let mut ids: Vec<Option<VertexId>> =
        known.source.iter().map(|s| s.filter(|s| s.0 == 0).map(|s| old.vertices()[s.1].id)).collect();
    out.remove_faces(|f| old.faces().binary_search_by_key(&f.id, |f| f.id).map_or(true, |i| !polygons.contains_key(&(0, i))));

    // The source face of every new or changed face, and the source edges that new edges lie on.
    let mut from: HashMap<FaceId, Origin> = HashMap::new();
    let mut lies_on: HashMap<EdgeId, BTreeSet<(usize, EdgeId)>> = HashMap::new();
    for (i, (&(side, f), list)) in polygons.iter_mut().enumerate() {
        watch.every(i)?;
        let mesh = sides[side].mesh;
        let face = &mesh.faces()[f];
        let ring = stops(face);
        let corner_of = |v: usize| {
            let (s, i) = known.source[v].filter(|s| s.0 == side)?;
            ring.iter().position(|c| c.0 == sides[s].mesh.vertices()[i].id)
        };
        let corners: HashMap<usize, usize> = list.iter().flatten().filter_map(|v| Some((*v, corner_of(*v)?))).collect();
        list.iter_mut().for_each(|l| canonical(l, &corners, position));
        let size =
            |l: &[usize]| (1..l.len() - 1).map(|i| area2([l[0], l[i], l[i + 1]].map(|v| position[v]))).sum::<DVec3>().length();
        let mut sized: Vec<(f64, Vec<usize>)> = std::mem::take(list).into_iter().map(|l| (size(&l), l)).collect();
        let largest = sized.iter().map(|s| s.0).fold(0.0, f64::max);
        // Equal pieces in order of place, not of rounding.
        sized.sort_by(|a, b| {
            let close = (a.0 - b.0).abs() <= 1e-9 * largest;
            let order = if close { std::cmp::Ordering::Equal } else { b.0.total_cmp(&a.0) };
            order.then_with(|| by_place(position[a.1[0]], position[b.1[0]])).then(a.1.len().cmp(&b.1.len()))
        });
        let ends: Vec<(EdgeId, DVec3, DVec3)> = (face.outer().iter())
            .map(|c| {
                let at = |v| mesh.position(v).unwrap_or_default();
                let next = mesh.edge(c.edge).map_or(c.vertex, |e| e.other(c.vertex));
                (c.edge, at(c.vertex), at(next))
            })
            .collect();
        let mut parts = Vec::new();
        for (_, l) in &sized {
            // The face as it was.
            if side == 0 && l.len() == ring.len() && l.iter().enumerate().all(|(i, v)| corners.get(v) == Some(&i)) {
                parts.push(face.id);
                from.insert(face.id, (side, f));
                continue;
            }
            let mut loop_: Vec<Stop> = Vec::with_capacity(l.len());
            for v in l {
                let id = *ids[*v].get_or_insert_with(|| out.add_vertex(position[*v]));
                let uv = match corners.get(v) {
                    Some(i) => ring[*i].1,
                    None => uv_at(mesh, face, position[*v]),
                };
                loop_.push((id, uv));
            }
            let id = if side == 0 && parts.is_empty() {
                out.set_face_loop(face.id, &loop_)?;
                face.id
            } else {
                out.add_face_with(&loop_, face.material)?
            };
            parts.push(id);
            from.insert(id, (side, f));
            for (i, v) in l.iter().enumerate() {
                let w = l[(i + 1) % l.len()];
                // Straight from corner to corner, or somewhere on the way.
                let edge = match (corners.get(v), corners.get(&w)) {
                    (Some(a), Some(b)) if (a + 1) % ring.len() == *b => Some(ends[*a].0),
                    (Some(a), Some(b)) if (b + 1) % ring.len() == *a => Some(ends[*b].0),
                    _ => {
                        ends.iter().find(|e| within(position[*v], e, tolerance) && within(position[w], e, tolerance)).map(|e| e.0)
                    }
                };
                let (a, b) = (loop_[i].0, loop_[(i + 1) % l.len()].0);
                if let (Some(edge), Some(e)) = (edge, out.edge_between(a, b)) {
                    lies_on.entry(e).or_default().insert((side, edge));
                }
            }
        }
        if side == 1 || parts != [face.id] {
            maps[side].faces.insert(face.id, parts);
        }
    }
    for f in sides[1].mesh.faces() {
        maps[1].faces.entry(f.id).or_default();
    }
    out.remove_unused(|_| true);

    watch.reach(0.87)?;

    // Vertices of the second mesh; those of the first are where they were or gone.
    let mut at: HashMap<[u64; 3], VertexId> = HashMap::new();
    for (v, id) in ids.iter().enumerate().filter_map(|(v, id)| Some((v, (*id)?))) {
        if out.vertex(id).is_some() {
            at.entry(position[v].to_array().map(f64::to_bits)).or_insert(id);
            if let Some((1, i)) = known.source[v] {
                maps[1].vertices.insert(sides[1].mesh.vertices()[i].id, vec![id]);
            }
        }
    }
    for v in sides[1].mesh.vertices() {
        let same = at.get(&v.position.to_array().map(f64::to_bits)).copied();
        maps[1].vertices.entry(v.id).or_insert_with(|| same.into_iter().collect());
    }

    // Edges: a piece of an old one is as hard as that was, a new crease is hard when it is sharp.
    let adj = out.adjacency();
    watch.check()?;
    let mut hard = Vec::new();
    for (i, e) in out.edges().iter().enumerate() {
        watch.every(i)?;
        let uses: Vec<FaceId> = adj.edge_uses(e.id).iter().map(|u| u.face).collect();
        let origins: Vec<Origin> = uses.iter().filter_map(|f| from.get(f).copied()).collect();
        let sources = lies_on.get(&e.id);
        let one_side = origins.windows(2).all(|w| w[0].0 == w[1].0);
        let kept = (one_side && sources.is_none() && old.edge(e.id).is_some()).then_some((0, e.id));
        let source = kept.or_else(|| {
            let shared = |s: &&(usize, EdgeId)| {
                let adj = sides[s.0].mesh.adjacency();
                let faces: Vec<FaceId> = adj.edge_uses(s.1).iter().map(|u| u.face).collect();
                origins.iter().all(|o| o.0 == s.0 && faces.contains(&sides[o.0].mesh.faces()[o.1].id))
            };
            sources?.iter().find(shared).copied()
        });
        for (side, s) in sources.into_iter().flatten() {
            if *side == 1 || old.edge(e.id).is_none() {
                became(&mut maps[*side], *s, e.id);
            }
        }
        let inherited = source.and_then(|(side, s)| sides[side].mesh.edge(s)).map(|e| e.hard);
        let is_hard = inherited.unwrap_or_else(|| {
            let same_face = origins.windows(2).all(|w| w[0] == w[1]);
            !same_face && sharp(&out, &uses)
        });
        if is_hard != e.hard {
            hard.push((e.id, is_hard));
        }
    }
    for (e, is_hard) in hard {
        out.set_hard(e, is_hard)?;
    }
    for e in sides[1].mesh.edges() {
        maps[1].edges.entry(e.id).or_default();
    }
    maps[0].edges.retain(|e, _| out.edge(*e).is_none());
    out.check()?;
    for (map, side) in maps.iter().zip(sides) {
        debug_assert!(map.faces.keys().all(|f| side.mesh.face(*f).is_some()));
    }
    let lost = maps.iter().flat_map(|m| m.faces.values().flatten()).find(|f| out.face(**f).is_none());
    if let Some(f) = lost {
        return Err(TopoError::Missing(ComponentId::from(*f)).into());
    }
    Ok(BooleanOutput { mesh: out, maps, diagnostics: Vec::new() })
}

fn within(p: DVec3, (_, a, b): &(EdgeId, DVec3, DVec3), tolerance: f64) -> bool {
    let d = *b - *a;
    let t = ((p - *a).dot(d) / d.length_squared().max(f64::MIN_POSITIVE)).clamp(0.0, 1.0);
    p.distance(*a + d * t) <= 4.0 * tolerance
}

/// A crease of more than 30 degrees, as in [`crate::work::crease`].
fn sharp(mesh: &PolyMesh, faces: &[FaceId]) -> bool {
    let [a, b] = faces else { return true };
    let [a, b] = [a, b].map(|f| mesh.face(*f).map_or(DVec3::ZERO, |f| mesh.face_normal(f)));
    a == DVec3::ZERO || b == DVec3::ZERO || a.dot(b) < 0.75f64.sqrt() - 1e-9
}
