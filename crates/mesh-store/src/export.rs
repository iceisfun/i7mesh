use crate::{StoreError, atomic};
use mesh_core::{CornerId, DAffine3, DMat3, DVec2, DVec3, EdgeId, LengthUnit, NodeId, VertexId};
use mesh_scene::{Document, LiveState};
use mesh_topology::{Face, PolyMesh, triangulate_face};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub enum ExportScope {
    /// Everything shown.
    Scene,
    /// These nodes, hidden or not, and what is shown below them.
    Nodes(Vec<NodeId>),
}

/// Which axis of the file points up. The scene is turned to match, so that a part stands as it did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UpAxis {
    /// As in the scene; usual for games and animation.
    #[default]
    Y,
    /// Usual for slicers and CAD programs.
    Z,
}

impl UpAxis {
    pub fn from_word(word: &str) -> Option<Self> {
        match word {
            "y" => Some(UpAxis::Y),
            "z" => Some(UpAxis::Z),
            _ => None,
        }
    }
    const fn letter(self) -> char {
        match self {
            UpAxis::Y => 'Y',
            UpAxis::Z => 'Z',
        }
    }
    /// From the scene to the file: a turn about X, never a mirror.
    fn turn(self) -> DAffine3 {
        match self {
            UpAxis::Y => DAffine3::IDENTITY,
            UpAxis::Z => DAffine3::from_mat3(DMat3::from_cols(DVec3::X, DVec3::Z, DVec3::NEG_Y)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObjOptions {
    pub unit: LengthUnit,
    pub up: UpAxis,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StlOptions {
    pub unit: LengthUnit,
    pub up: UpAxis,
    /// Binary when false.
    pub ascii: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExportReport {
    pub objects: usize,
    pub vertices: usize,
    /// Polygons in OBJ, triangles in STL.
    pub faces: usize,
    pub bytes: u64,
    /// What the format could not carry: hierarchy, materials, open meshes.
    pub warnings: Vec<String>,
}

/// One mesh to write, with its placement.
struct Item<'a> {
    /// Without spaces, unique in the file.
    name: String,
    label: &'a str,
    mesh: &'a PolyMesh,
    world: DAffine3,
    /// The placement mirrors, so the winding must be reversed to keep the outside out.
    mirrored: bool,
}

fn collect<'a>(doc: &'a Document, scope: &ExportScope, up: UpAxis, r: &mut ExportReport) -> Result<Vec<Item<'a>>, StoreError> {
    let mut wanted = HashSet::new();
    let mut hidden = 0;
    match scope {
        ExportScope::Scene => wanted.extend(doc.nodes().map(|n| n.id).filter(|n| doc.is_shown(*n))),
        ExportScope::Nodes(list) => {
            for top in list {
                doc.require(*top)?;
                let mut open = vec![*top];
                while let Some(id) = open.pop() {
                    let Some(n) = doc.node(id) else { continue };
                    if !n.visible && id != *top && !list.contains(&id) {
                        hidden += doc.subtree(id).iter().filter(|n| doc.mesh_of(**n).is_some()).count();
                        continue;
                    }
                    wanted.insert(id);
                    open.extend(&n.children);
                }
            }
        }
    }
    if hidden > 0 {
        r.warnings.push(format!("{hidden} hidden objects below the chosen ones were left out"));
    }
    // They are in the result already.
    let cutters = doc.cutters();
    let meshes = wanted.len();
    wanted.retain(|n| !cutters.contains(n));
    let left_out = meshes - wanted.len();
    if left_out > 0 {
        let what =
            if left_out == 1 { "1 cutter of a live boolean was" } else { &format!("{left_out} cutters of live booleans were") };
        r.warnings.push(format!("{what} left out"));
    }
    let live: HashMap<_, _> = doc.live_report().into_iter().map(|r| (r.shape, r.state)).collect();
    let mut names = HashSet::new();
    let mut out = Vec::new();
    let mut nested = false;
    for (depth, n) in doc.walk() {
        let Some(mesh) = doc.mesh_of(n.id).filter(|m| wanted.contains(&n.id) && !m.faces().is_empty()) else { continue };
        let why = match n.shape().and_then(|s| live.get(&s)) {
            None | Some(LiveState::Current) => None,
            Some(LiveState::Working) => Some("it is still being cut".to_owned()),
            Some(LiveState::Failed(why)) => {
                Some(format!("it does not show its present cutters ({why}); correct that or bake it"))
            }
        };
        if let Some(why) = why {
            return Err(StoreError::CannotExport(format!("'{}': {why}", n.name)));
        }
        nested |= depth > 0;
        let world = up.turn() * doc.world_matrix(n.id);
        let det = world.matrix3.determinant();
        if !world.is_finite() || det == 0.0 {
            return Err(StoreError::CannotExport(format!("'{}' has a singular placement", n.name)));
        }
        if let Some(f) = mesh.faces().iter().find(|f| f.loops.len() != 1) {
            return Err(StoreError::CannotExport(format!(
                "face {} of '{}' has inner loops; split it into plain faces first",
                f.id, n.name
            )));
        }
        let word = if n.name.is_empty() { "object".to_owned() } else { one_word(&n.name) };
        let name = std::iter::once(word.clone()).chain((2..).map(|i| format!("{word}_{i}"))).find(|n| !names.contains(n));
        let name = name.unwrap_or(word);
        names.insert(name.clone());
        out.push(Item { name, label: &n.name, mesh, world, mirrored: det < 0.0 });
    }
    if out.is_empty() {
        return Err(StoreError::NothingToExport(match scope {
            _ if left_out > 0 => "there are only cutters of live booleans; choose what they cut, or bake it first".into(),
            ExportScope::Scene => "no mesh is shown".into(),
            ExportScope::Nodes(_) => "there is no mesh in the selection".into(),
        }));
    }
    if nested {
        r.warnings.push("the hierarchy is not kept; every object is written in world space".into());
    }
    r.objects = out.len();
    Ok(out)
}

/// Millimetres and centimetres multiply by a whole number, which avoids results like
/// 20.099999999999998.
fn from_metres(unit: LengthUnit, x: f64) -> f64 {
    match unit {
        LengthUnit::Mm => x * 1000.0,
        LengthUnit::Cm => x * 100.0,
        _ => x / unit.metres(),
    }
}

/// Plain decimal with at most nine places, which is finer than a nanometre in every unit but metres.
fn decimal(x: f64) -> String {
    let s = format!("{x:.9}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

fn write_file(path: &Path, r: &mut ExportReport, body: impl FnOnce(&mut dyn Write) -> io::Result<()>) -> Result<(), StoreError> {
    r.bytes = atomic::replace(path, |tmp| {
        let run = || {
            let mut w = BufWriter::new(File::create(tmp)?);
            body(&mut w)?;
            w.flush()?;
            Ok(std::fs::metadata(tmp)?.len())
        };
        run().map_err(StoreError::io(path))
    })?;
    Ok(())
}

/// World-space polygons with uvs, one `o` group per object. Faces are not triangulated.
///
/// Normals are written for shapes that have hard edges; elsewhere the reader's own shading is as
/// good. Edges without a face become `l` lines.
pub fn export_obj(doc: &Document, scope: &ExportScope, path: &Path, o: &ObjOptions) -> Result<ExportReport, StoreError> {
    let mut r = ExportReport::default();
    let items = collect(doc, scope, o.up, &mut r)?;
    r.vertices = items.iter().map(|i| i.mesh.vertices().len()).sum();
    r.faces = items.iter().map(|i| i.mesh.faces().len()).sum();
    let slots: BTreeSet<u32> = items.iter().flat_map(|i| i.mesh.faces()).map(|f| f.material).collect();
    let materials: BTreeMap<u32, String> = slots.iter().map(|s| (*s, material_name(doc, *s))).collect();
    let with_materials = slots.iter().any(|s| *s != 0);
    if with_materials {
        r.warnings.push("materials are written by name only, without colors".into());
    }
    write_file(path, &mut r, |w| {
        writeln!(w, "# i7mesh\n# 1 unit = 1 {}, {} up", o.unit.symbol(), o.up.letter())?;
        let (mut v0, mut t0, mut n0) = (1, 1, 1);
        for item in &items {
            writeln!(w, "o {}", item.name)?;
            for v in item.mesh.vertices() {
                let p = item.world.transform_point3(v.position).to_array().map(|x| decimal(from_metres(o.unit, x)));
                writeln!(w, "v {} {} {}", p[0], p[1], p[2])?;
            }
            let mut uvs = Pool::default();
            let mut normals = Pool::default();
            let smooth = item.mesh.edges().iter().any(|e| e.hard).then(|| corner_normals(item.mesh));
            // The inverse transpose keeps outward normals outward, also through a mirror.
            let to_world = item.world.matrix3.inverse().transpose();
            let mut lines = Vec::with_capacity(item.mesh.faces().len());
            for f in item.mesh.faces() {
                let mut words: Vec<String> = Vec::with_capacity(f.outer().len());
                for c in f.outer() {
                    let v = v0 + index_of(item.mesh, c.vertex);
                    let t = c.uv.map(|DVec2 { x, y }| t0 + uvs.add(format!("{} {}", decimal(x), decimal(y))));
                    let n = smooth.as_ref().and_then(|s| s.get(&c.id)).map(|n| {
                        let n = (to_world * *n).normalize_or_zero();
                        n0 + normals.add(format!("{} {} {}", decimal(n.x), decimal(n.y), decimal(n.z)))
                    });
                    words.push(match (t, n) {
                        (None, None) => format!("{v}"),
                        (Some(t), None) => format!("{v}/{t}"),
                        (None, Some(n)) => format!("{v}//{n}"),
                        (Some(t), Some(n)) => format!("{v}/{t}/{n}"),
                    });
                }
                if item.mirrored {
                    words.reverse();
                }
                lines.push((f.material, words.join(" ")));
            }
            uvs.lines.iter().try_for_each(|l| writeln!(w, "vt {l}"))?;
            normals.lines.iter().try_for_each(|l| writeln!(w, "vn {l}"))?;
            let mut current = None;
            for (material, line) in lines {
                if with_materials && current != Some(material) {
                    writeln!(w, "usemtl {}", materials[&material])?;
                    current = Some(material);
                }
                writeln!(w, "f {line}")?;
            }
            let adjacency = item.mesh.adjacency();
            for e in item.mesh.edges().iter().filter(|e| adjacency.edge_uses(e.id).is_empty()) {
                writeln!(w, "l {} {}", v0 + index_of(item.mesh, e.v[0]), v0 + index_of(item.mesh, e.v[1]))?;
            }
            v0 += item.mesh.vertices().len();
            t0 += uvs.lines.len();
            n0 += normals.lines.len();
        }
        Ok(())
    })?;
    Ok(r)
}

fn material_name(doc: &Document, slot: u32) -> String {
    let name = doc.materials.iter().find(|m| m.slot == slot).map(|m| m.name.trim()).filter(|n| !n.is_empty());
    let name = name.map_or_else(|| format!("material{slot}"), str::to_owned);
    one_word(&name)
}

/// Readers split at spaces, take `#` for a comment and a final backslash for a continued line.
fn one_word(name: &str) -> String {
    name.chars().map(|c| if c.is_whitespace() || c.is_control() || matches!(c, '#' | '\\') { '_' } else { c }).collect()
}

fn index_of(mesh: &PolyMesh, id: VertexId) -> usize {
    // `PolyMesh` keeps vertices sorted and faces only refer to existing ones.
    mesh.vertices().binary_search_by_key(&id, |v| v.id).unwrap_or_default()
}

/// Distinct lines in order of first use.
#[derive(Default)]
struct Pool {
    lines: Vec<String>,
    index: HashMap<String, usize>,
}

impl Pool {
    fn add(&mut self, line: String) -> usize {
        *self.index.entry(line).or_insert_with_key(|l| {
            self.lines.push(l.clone());
            self.lines.len() - 1
        })
    }
}

/// Area-weighted normals in shape space, blended around a vertex up to hard and open edges.
fn corner_normals(mesh: &PolyMesh) -> HashMap<CornerId, DVec3> {
    let mut group: Vec<usize> = Vec::new();
    let mut area: Vec<DVec3> = Vec::new();
    let mut ids: Vec<CornerId> = Vec::new();
    // Corner at each end of each face side: (edge, vertex) meets the same pair of the other face.
    let mut at_edge: HashMap<(EdgeId, VertexId), Vec<usize>> = HashMap::new();
    for f in mesh.faces() {
        let n = mesh.face_area_vector(f);
        let ring = f.outer();
        for (i, c) in ring.iter().enumerate() {
            let k = ids.len();
            ids.push(c.id);
            area.push(n);
            group.push(k);
            let before = ring[(i + ring.len() - 1) % ring.len()].edge;
            at_edge.entry((c.edge, c.vertex)).or_default().push(k);
            at_edge.entry((before, c.vertex)).or_default().push(k);
        }
    }
    fn root(group: &mut [usize], mut k: usize) -> usize {
        while group[k] != k {
            group[k] = group[group[k]];
            k = group[k];
        }
        k
    }
    for ((edge, _), corners) in &at_edge {
        if let [a, b] = corners[..]
            && mesh.edge(*edge).is_some_and(|e| !e.hard)
        {
            let (a, b) = (root(&mut group, a), root(&mut group, b));
            group[a.max(b)] = a.min(b);
        }
    }
    let mut sum = vec![DVec3::ZERO; ids.len()];
    for (k, n) in area.iter().enumerate() {
        sum[root(&mut group, k)] += *n;
    }
    (0..ids.len()).map(|k| (ids[k], sum[root(&mut group, k)].normalize_or_zero())).collect()
}

/// World-space triangles with outward normals, also under a mirrored placement.
pub fn export_stl(doc: &Document, scope: &ExportScope, path: &Path, o: &StlOptions) -> Result<ExportReport, StoreError> {
    let mut r = ExportReport::default();
    let items = collect(doc, scope, o.up, &mut r)?;
    let mut triangles: Vec<[[f32; 3]; 3]> = Vec::new();
    let mut flat = 0;
    for item in &items {
        let stats = item.mesh.stats();
        if !stats.closed {
            let borders = stats.border_edges;
            let why = if borders > 0 { format!("{borders} open edges") } else { "faces that do not join properly".into() };
            r.warnings.push(format!("'{}' is not a closed solid: it has {why}", item.label));
        } else if stats.signed_volume < 0.0 {
            r.warnings.push(format!("'{}' is inside out; use Mesh > Reverse", item.label));
        }
        // Converted once per vertex, so neighbours meet in exactly the same numbers.
        let mut points = Vec::with_capacity(item.mesh.vertices().len());
        for v in item.mesh.vertices() {
            let p = item.world.transform_point3(v.position).to_array().map(|x| from_metres(o.unit, x) as f32);
            if !p.iter().all(|x| x.is_finite()) {
                return Err(StoreError::CannotExport(format!("'{}' is too large for STL", item.label)));
            }
            points.push(p);
        }
        for f in item.mesh.faces() {
            for mut t in face_triangles(item.mesh, f) {
                if item.mirrored {
                    t.reverse();
                }
                let t = t.map(|v| points[index_of(item.mesh, v)]);
                flat += usize::from(normal(&t) == [0.0; 3]);
                triangles.push(t);
            }
        }
        r.vertices += points.len();
        let far = points.iter().flatten().fold(0.0f32, |a, x| a.max(x.abs()));
        let step = f64::from(far.next_up() - far) * o.unit.metres();
        if step > 1e-6 {
            let step = LengthUnit::Mm.format(step);
            r.warnings.push(format!("'{}' is so far from the origin that STL rounds it to steps of {step}", item.label));
        }
    }
    if flat > 0 {
        r.warnings.push(format!("{flat} triangles have no area"));
    }
    r.faces = triangles.len();
    let count =
        u32::try_from(triangles.len()).map_err(|_| StoreError::CannotExport("there are too many triangles for STL".into()))?;
    let title = format!("i7mesh 1 unit = 1 {}", o.unit.symbol());
    write_file(path, &mut r, |w| {
        if o.ascii {
            writeln!(w, "solid {title}")?;
            for t in &triangles {
                let [x, y, z] = normal(t);
                writeln!(w, "facet normal {x:e} {y:e} {z:e}\n outer loop")?;
                t.iter().try_for_each(|[x, y, z]| writeln!(w, "  vertex {x:e} {y:e} {z:e}"))?;
                writeln!(w, " endloop\nendfacet")?;
            }
            return writeln!(w, "endsolid {title}");
        }
        // Must not begin with "solid", which marks the text format.
        let mut head = [b' '; 80];
        head[..title.len()].copy_from_slice(title.as_bytes());
        w.write_all(&head)?;
        w.write_all(&count.to_le_bytes())?;
        for t in &triangles {
            for x in normal(t).iter().chain(t.iter().flatten()) {
                w.write_all(&x.to_le_bytes())?;
            }
            w.write_all(&[0, 0])?;
        }
        Ok(())
    })?;
    Ok(r)
}

fn face_triangles(mesh: &PolyMesh, f: &Face) -> impl Iterator<Item = [VertexId; 3]> {
    triangulate_face(mesh, f).into_iter().map(|t| t.map(|i| f.outer()[i].vertex))
}

/// Of the rounded points, so that it agrees with what the file says.
fn normal(t: &[[f32; 3]; 3]) -> [f32; 3] {
    let [a, b, c] = t.map(|p| DVec3::from_array(p.map(f64::from)));
    (b - a).cross(c - a).normalize_or_zero().to_array().map(|x| x as f32)
}
