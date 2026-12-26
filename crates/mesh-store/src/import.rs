use crate::StoreError;
use mesh_core::{DVec2, DVec3, EdgeId, LengthUnit, NodeId, VertexId};
use mesh_scene::{Document, Material, Node, Payload, Shape};
use mesh_topology::PolyMesh;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

const MAX_BYTES: u64 = 2 << 30;
/// Longer outlines are left out: triangulating one takes time that grows with the cube of its size.
const MAX_CORNERS: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObjImportOptions {
    /// What one unit in the file means; OBJ does not say.
    pub unit: LengthUnit,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImportedObject {
    pub name: String,
    /// `Face::material` is 0 for none, else 1 + the index into [`ObjImport::materials`].
    pub mesh: PolyMesh,
}

/// The content of a file, not yet part of a document.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ObjImport {
    pub objects: Vec<ImportedObject>,
    pub materials: Vec<String>,
    pub warnings: Vec<String>,
}

impl ObjImport {
    /// Adds the objects at the top of the scene and their materials to the palette. Materials the
    /// document has by that name are used as they are.
    pub fn insert_into(self, doc: &mut Document) -> Result<Vec<NodeId>, StoreError> {
        let mut list = (*doc.materials).clone();
        let slots: Vec<u32> = self
            .materials
            .into_iter()
            .map(|name| {
                if let Some(m) = list.iter().find(|m| m.name == name) {
                    return m.slot;
                }
                let slot = list.iter().map(|m| m.slot).max().map_or(0, |s| s.saturating_add(1)).max(1);
                list.push(Material { slot, name, color: [0.62, 0.64, 0.67] });
                slot
            })
            .collect();
        if list != *doc.materials {
            doc.materials = Arc::new(list);
        }
        let mut out = Vec::with_capacity(self.objects.len());
        for o in self.objects {
            let (wanted, mut mesh) = (mesh_scene::clean_name(&o.name, "Object"), o.mesh);
            let moved: Vec<_> = mesh
                .faces()
                .iter()
                .filter(|f| f.material != 0)
                .map(|f| (f.id, slots.get(f.material as usize - 1).copied().unwrap_or(0)))
                .collect();
            for (f, slot) in moved {
                mesh.set_material(f, slot)?;
            }
            let taken = doc.nodes().any(|n| n.name == wanted);
            let name = if taken { doc.unique_name(&wanted) } else { wanted };
            let shape = doc.insert_shape(Shape::new(name.clone(), mesh));
            out.push(doc.insert_node(Node::new(name, Payload::Mesh(shape)))?);
        }
        Ok(out)
    }
}

/// Reads polygons, uvs, material names and, from the normals, hard edges. Changes nothing.
///
/// Objects are the `o` groups. A file without them is divided by its `g` groups, except that groups
/// which share vertices stay one connected object.
pub fn import_obj(path: &Path, o: &ObjImportOptions) -> Result<ObjImport, StoreError> {
    let err = StoreError::io(path);
    let meta = std::fs::metadata(path).map_err(&err)?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        let why = if meta.is_file() { "the file is larger than 2 GiB" } else { "this is not a regular file" };
        return Err(err(std::io::Error::other(why)));
    }
    let data = std::fs::read(path).map_err(&err)?;
    let stem = path.file_stem().map_or_else(|| "Object".into(), |s| s.to_string_lossy().into_owned());
    parse(&data, o.unit, &stem)
}

fn to_metres(unit: LengthUnit, x: f64) -> f64 {
    // Dividing by a whole number gives the nearest double: 20.1 mm is 0.0201 m.
    match unit {
        LengthUnit::Mm => x / 1000.0,
        LengthUnit::Cm => x / 100.0,
        _ => x * unit.metres(),
    }
}

#[derive(Clone, Copy)]
struct FaceCorner {
    v: usize,
    t: Option<usize>,
    n: Option<usize>,
}

#[derive(Default)]
struct Group {
    name: String,
    /// Started by `o`, as opposed to `g`.
    object: bool,
    faces: Vec<(Vec<FaceCorner>, u32)>,
    lines: Vec<[usize; 2]>,
}

#[derive(Default)]
struct Skipped {
    /// By keyword.
    statements: BTreeMap<String, usize>,
    faces: usize,
    long_faces: usize,
}

fn parse(data: &[u8], unit: LengthUnit, stem: &str) -> Result<ObjImport, StoreError> {
    // Names may be in any old encoding; the rest is ASCII.
    let text = String::from_utf8_lossy(data);
    let (mut v, mut t, mut n) = (Vec::<DVec3>::new(), Vec::<DVec2>::new(), Vec::<DVec3>::new());
    let mut groups = vec![Group { name: stem.to_owned(), ..Group::default() }];
    let mut materials: Vec<String> = Vec::new();
    let mut material = 0u32;
    let mut skipped = Skipped::default();

    let mut lines = text.lines().enumerate();
    while let Some((at, first)) = lines.next() {
        let line = at + 1;
        // A backslash at the end continues the statement.
        let mut joined;
        let mut whole = first;
        if first.trim_end().ends_with('\\') {
            joined = first.trim_end().trim_end_matches('\\').to_owned();
            for (_, more) in lines.by_ref() {
                let more = more.trim_end();
                joined.push(' ');
                joined.push_str(more.trim_end_matches('\\'));
                if !more.ends_with('\\') {
                    break;
                }
            }
            whole = &joined;
        }
        let whole = whole.split('#').next().unwrap_or_default().trim();
        let (word, rest) = whole.split_once(char::is_whitespace).unwrap_or((whole, ""));
        let rest = rest.trim();
        let bad = |problem: String| StoreError::BadInput { line, problem };
        match word {
            "" => {}
            "v" => {
                let p = numbers::<3>(rest).map_err(bad)?;
                let p = DVec3::from_array(p.map(|x| to_metres(unit, x)));
                v.push(p);
            }
            "vt" => {
                // The second coordinate is optional.
                let uv = if rest.split_whitespace().count() == 1 {
                    [numbers::<1>(rest).map_err(bad)?[0], 0.0]
                } else {
                    numbers::<2>(rest).map_err(bad)?
                };
                t.push(DVec2::from_array(uv));
            }
            "vn" => n.push(DVec3::from_array(numbers::<3>(rest).map_err(bad)?)),
            "f" => {
                let corners =
                    rest.split_whitespace().map(|w| corner(w, v.len(), t.len(), n.len())).collect::<Result<Vec<_>, _>>();
                if let Some(g) = groups.last_mut() {
                    g.faces.push((corners.map_err(bad)?, material));
                }
            }
            "l" => {
                let ends = rest.split_whitespace().map(|w| corner(w, v.len(), t.len(), n.len()).map(|c| c.v));
                let ends = ends.collect::<Result<Vec<_>, _>>().map_err(bad)?;
                if let Some(g) = groups.last_mut() {
                    g.lines.extend(ends.windows(2).map(|w| [w[0], w[1]]));
                }
            }
            "o" | "g" => {
                let name = if rest.is_empty() { stem } else { rest };
                groups.push(Group { name: name.to_owned(), object: word == "o", ..Group::default() });
            }
            "usemtl" if rest.is_empty() => material = 0,
            "usemtl" => {
                let i = materials.iter().position(|m| m == rest).unwrap_or_else(|| {
                    materials.push(rest.to_owned());
                    materials.len() - 1
                });
                material = i as u32 + 1;
            }
            // The library has only colors, which are reported below; smoothing comes from normals.
            "mtllib" | "s" => {}
            other => *skipped.statements.entry(other.chars().take(20).collect()).or_default() += 1,
        }
    }

    let groups = merge(groups, v.len());
    let mut out = ObjImport { materials, ..ObjImport::default() };
    let mut used = vec![false; v.len()];
    for g in groups {
        let mesh = build(&g, [&v, &n], &t, &mut used, &mut skipped)?;
        if !mesh.is_empty() {
            out.objects.push(ImportedObject { name: g.name, mesh });
        }
    }
    let w = &mut out.warnings;
    if skipped.faces > 0 {
        w.push(format!("{} faces with repeated or missing corners were left out", skipped.faces));
    }
    if skipped.long_faces > 0 {
        w.push(format!("{} faces with more than {MAX_CORNERS} corners were left out", skipped.long_faces));
    }
    let loose = used.iter().filter(|u| !**u).count();
    if loose > 0 {
        w.push(format!("{loose} vertices without a face were left out"));
    }
    for (word, count) in &skipped.statements {
        w.push(format!("'{word}' is not supported; {count} lines were ignored"));
    }
    if !out.materials.is_empty() {
        w.push("materials were read by name only, without colors".into());
    }
    if out.objects.is_empty() {
        return Err(StoreError::NothingToImport("the file has no faces".into()));
    }
    Ok(out)
}

fn numbers<const N: usize>(rest: &str) -> Result<[f64; N], String> {
    let mut out = [0.0; N];
    let mut words = rest.split_whitespace();
    for x in &mut out {
        let w = words.next().ok_or_else(|| format!("{N} numbers are needed"))?;
        *x = w.parse().ok().filter(|x: &f64| x.is_finite()).ok_or_else(|| format!("'{w}' is not a finite number"))?;
    }
    Ok(out)
}

/// `7`, `7/2`, `7//3` or `7/2/3`. Counting starts at 1; negative numbers count back from the last one.
fn corner(word: &str, v: usize, t: usize, n: usize) -> Result<FaceCorner, String> {
    let index = |s: &str, len: usize, what: &str| {
        let i: i64 = s.parse().map_err(|_| format!("'{word}' is not a corner"))?;
        let at = if i > 0 {
            usize::try_from(i - 1).ok()
        } else {
            usize::try_from(i.unsigned_abs()).ok().filter(|k| *k > 0).and_then(|k| len.checked_sub(k))
        };
        at.filter(|k| *k < len).ok_or_else(|| format!("there is no {what} {i}"))
    };
    let mut parts = word.split('/');
    let mut next = |len, what| parts.next().filter(|s| !s.is_empty()).map(|s| index(s, len, what)).transpose();
    let c = (next(v, "vertex")?, next(t, "texture coordinate")?, next(n, "normal")?);
    match (c, parts.next()) {
        ((Some(v), t, n), None) => Ok(FaceCorner { v, t, n }),
        _ => Err(format!("'{word}' is not a corner")),
    }
}

/// With `o` statements, those are the objects and `g` only continues the current one. Otherwise
/// groups are joined when they share a vertex.
fn merge(groups: Vec<Group>, vertices: usize) -> Vec<Group> {
    let by_object = groups.iter().any(|g| g.object);
    let mut target: Vec<usize> = (0..groups.len()).collect();
    if by_object {
        for i in 1..groups.len() {
            if !groups[i].object {
                target[i] = target[i - 1];
            }
        }
    } else {
        fn root(t: &mut [usize], mut i: usize) -> usize {
            while t[i] != i {
                t[i] = t[t[i]];
                i = t[i];
            }
            i
        }
        let mut owner = vec![usize::MAX; vertices];
        for (i, g) in groups.iter().enumerate() {
            for v in g.faces.iter().flat_map(|(f, _)| f.iter().map(|c| c.v)).chain(g.lines.iter().flatten().copied()) {
                if owner[v] == usize::MAX {
                    owner[v] = i;
                } else {
                    let (a, b) = (root(&mut target, owner[v]), root(&mut target, i));
                    target[a.max(b)] = a.min(b);
                }
            }
        }
        for i in 0..target.len() {
            target[i] = root(&mut target, i);
        }
    }
    let mut out: BTreeMap<usize, Group> = BTreeMap::new();
    for (g, t) in groups.into_iter().zip(target) {
        match out.entry(t) {
            std::collections::btree_map::Entry::Vacant(e) => {
                e.insert(g);
            }
            std::collections::btree_map::Entry::Occupied(mut e) => {
                e.get_mut().faces.extend(g.faces);
                e.get_mut().lines.extend(g.lines);
            }
        }
    }
    out.into_values().filter(|g| !g.faces.is_empty() || !g.lines.is_empty()).collect()
}

fn build(
    g: &Group,
    [v, n]: [&[DVec3]; 2],
    t: &[DVec2],
    used: &mut [bool],
    skipped: &mut Skipped,
) -> Result<PolyMesh, StoreError> {
    // Faces first, to know which vertices are needed; those keep the order of the file.
    let mut faces = Vec::with_capacity(g.faces.len());
    let mut wanted: Vec<usize> = Vec::new();
    for (corners, material) in &g.faces {
        let mut ring = corners.clone();
        ring.dedup_by_key(|c| c.v);
        while ring.len() > 1 && ring[0].v == ring[ring.len() - 1].v {
            ring.pop();
        }
        if ring.len() > MAX_CORNERS {
            skipped.long_faces += 1;
            continue;
        }
        let mut seen = HashSet::new();
        if ring.len() < 3 || !ring.iter().all(|c| seen.insert(c.v)) {
            skipped.faces += 1;
            continue;
        }
        wanted.extend(ring.iter().map(|c| c.v));
        faces.push((ring, *material));
    }
    let lines: Vec<_> = g.lines.iter().filter(|[a, b]| a != b).collect();
    wanted.extend(lines.iter().copied().flatten());
    wanted.sort_unstable();
    wanted.dedup();

    let mut mesh = PolyMesh::new();
    let mut ids: HashMap<usize, VertexId> = HashMap::with_capacity(wanted.len());
    for i in wanted {
        used[i] = true;
        ids.insert(i, mesh.add_vertex(v[i]));
    }
    // Normals at the two ends of an edge, per face that has them.
    let mut at_edge: HashMap<EdgeId, Vec<[Option<DVec3>; 2]>> = HashMap::new();
    for (ring, material) in &faces {
        let corners: Vec<_> = ring.iter().map(|c| (ids[&c.v], c.t.map(|t0| t[t0]))).collect();
        mesh.add_face_with(&corners, *material)?;
        for (i, c) in ring.iter().enumerate() {
            let d = &ring[(i + 1) % ring.len()];
            let (Some(a), Some(b)) = (c.n, d.n) else { continue };
            let (a, b, va, vb) = (n[a].try_normalize(), n[b].try_normalize(), ids[&c.v], ids[&d.v]);
            if let Some(e) = mesh.edge_between(va, vb) {
                at_edge.entry(e).or_default().push(if va < vb { [a, b] } else { [b, a] });
            }
        }
    }
    for [a, b] in lines {
        mesh.ensure_edge(ids[a], ids[b])?;
    }
    for (e, ends) in at_edge {
        if let [x, y] = ends[..] {
            let split = |k: usize| matches!((x[k], y[k]), (Some(a), Some(b)) if a.dot(b) < 1.0 - 1e-6);
            if split(0) || split(1) {
                mesh.set_hard(e, true)?;
            }
        }
    }
    Ok(mesh)
}
