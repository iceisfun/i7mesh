use crate::StoreError;
use crate::container::{ATTRIBUTES, POLYGON};
use mesh_core::{CornerId, DVec2, DVec3, EdgeId, FaceId, VertexId};
use mesh_topology::{Corner, Edge, Face, IdMarks, PolyMesh, Vertex};
use std::collections::HashMap;

const MAGIC: &[u8; 4] = b"I7PG";
const ATTRIBUTES_MAGIC: &[u8; 4] = b"I7PA";
const VERSION: u16 = 1;
/// Leaves the allocator room above any id a file can hold.
const MAX_ID: u64 = 1 << 62;

/// The `polygon.v1` payload (docs/FORMAT.md). Elements are written in id order, so a decoded
/// fixture encodes back to the same bytes. Uvs, hard edges, materials and id marks do not fit this
/// record; the snapshot writer stores them beside it.
pub fn encode_polygon(mesh: &PolyMesh) -> Result<Vec<u8>, StoreError> {
    mesh.check()?;
    let marks = mesh.marks();
    if [marks.vertex, marks.edge, marks.face, marks.corner].iter().any(|m| *m > MAX_ID) {
        return Err(StoreError::CannotSave("the mesh has used up its component ids".into()));
    }
    let mut out = Vec::with_capacity(32 + 32 * mesh.vertices().len() + 24 * mesh.edges().len() + 112 * mesh.faces().len());
    out.extend(MAGIC);
    out.extend(VERSION.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    let int = |out: &mut Vec<u8>, n: u64| out.extend(n.to_le_bytes());
    let count = |out: &mut Vec<u8>, n: usize| {
        let n = u32::try_from(n).map_err(|_| StoreError::CannotSave("a face has too many corners".into()))?;
        out.extend(n.to_le_bytes());
        Ok::<_, StoreError>(())
    };
    for n in [mesh.vertices().len(), mesh.edges().len(), mesh.faces().len()] {
        int(&mut out, n as u64);
    }
    for v in mesh.vertices() {
        int(&mut out, v.id.0);
        out.extend(v.position.to_array().into_iter().flat_map(f64::to_le_bytes));
    }
    for e in mesh.edges() {
        [e.id.0, e.v[0].0, e.v[1].0].into_iter().for_each(|n| int(&mut out, n));
    }
    for f in mesh.faces() {
        int(&mut out, f.id.0);
        count(&mut out, f.loops.len())?;
        for l in &f.loops {
            count(&mut out, l.len())?;
            for c in l {
                [c.id.0, c.vertex.0, c.edge.0].into_iter().for_each(|n| int(&mut out, n));
            }
        }
    }
    Ok(out)
}

/// Checks counts against the payload length before allocating, and every reference.
pub fn decode_polygon(data: &[u8]) -> Result<PolyMesh, StoreError> {
    polygon(data).map_err(|e| StoreError::damaged(POLYGON, e))
}

fn polygon(data: &[u8]) -> Result<PolyMesh, String> {
    let mut r = Reader(data);
    r.head(MAGIC)?;
    let counts = [r.u64()?, r.u64()?, r.u64()?];
    let mut vertices = Vec::with_capacity(r.fits(counts[0], 32, "vertices")?);
    for _ in 0..counts[0] {
        vertices.push(Vertex { id: VertexId(r.id()?), position: DVec3::new(r.f64()?, r.f64()?, r.f64()?) });
    }
    let mut edges = Vec::with_capacity(r.fits(counts[1], 24, "edges")?);
    for _ in 0..counts[1] {
        edges.push(Edge { id: EdgeId(r.id()?), v: [VertexId(r.id()?), VertexId(r.id()?)], hard: false });
    }
    // The smallest face is a triangle: id, loop count, corner count and three corners.
    let mut faces = Vec::with_capacity(r.fits(counts[2], 88, "faces")?);
    for _ in 0..counts[2] {
        let id = FaceId(r.id()?);
        let n = r.u32()?;
        let mut loops = Vec::with_capacity(r.fits(n.into(), 76, "loops")?);
        for _ in 0..n {
            let n = r.u32()?;
            let mut ring = Vec::with_capacity(r.fits(n.into(), 24, "corners")?);
            for _ in 0..n {
                ring.push(Corner { id: CornerId(r.id()?), vertex: VertexId(r.id()?), edge: EdgeId(r.id()?), uv: None });
            }
            loops.push(ring);
        }
        faces.push(Face { id, loops, material: 0 });
    }
    r.end()?;
    PolyMesh::from_parts(vertices, edges, faces, IdMarks::default()).map_err(|e| e.to_string())
}

/// The `polygon-attributes.v1` payload: what `polygon.v1` has no place for. `None` when there is
/// nothing to say, so plain meshes have the same records as before. `surface` is the digest of the
/// polygon record it belongs to.
pub(crate) fn encode_attributes(mesh: &PolyMesh, surface: &str) -> Result<Option<Vec<u8>>, StoreError> {
    let hard: Vec<u64> = mesh.edges().iter().filter(|e| e.hard).map(|e| e.id.0).collect();
    let materials: Vec<_> = mesh.faces().iter().filter(|f| f.material != 0).map(|f| (f.id.0, f.material)).collect();
    let mut uvs: Vec<_> = mesh.faces().iter().flat_map(Face::corners).filter_map(|c| Some((c.id.0, c.uv?))).collect();
    uvs.sort_by_key(|(id, _)| *id);
    if let Some((id, _)) = uvs.iter().find(|(_, uv)| !uv.is_finite()) {
        return Err(StoreError::CannotSave(format!("the uv of corner {id} is not a finite number")));
    }
    let next = |last: Option<u64>| last.unwrap_or(0) + 1;
    let dense = IdMarks {
        vertex: next(mesh.vertices().last().map(|v| v.id.0)),
        edge: next(mesh.edges().last().map(|e| e.id.0)),
        face: next(mesh.faces().last().map(|f| f.id.0)),
        corner: next(mesh.faces().iter().flat_map(Face::corners).map(|c| c.id.0).max()),
    };
    let marks = mesh.marks();
    if marks == dense && hard.is_empty() && materials.is_empty() && uvs.is_empty() {
        return Ok(None);
    }
    let mut out = Vec::with_capacity(128 + 8 * hard.len() + 12 * materials.len() + 24 * uvs.len());
    out.extend(ATTRIBUTES_MAGIC);
    out.extend(VERSION.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out.extend(surface.as_bytes());
    for n in [marks.vertex, marks.edge, marks.face, marks.corner, hard.len() as u64, materials.len() as u64, uvs.len() as u64] {
        out.extend(n.to_le_bytes());
    }
    out.extend(hard.into_iter().flat_map(u64::to_le_bytes));
    for (id, material) in materials {
        out.extend(id.to_le_bytes());
        out.extend(material.to_le_bytes());
    }
    for (id, uv) in uvs {
        out.extend(id.to_le_bytes());
        out.extend(uv.to_array().into_iter().flat_map(f64::to_le_bytes));
    }
    Ok(Some(out))
}

/// Puts the attributes on the mesh decoded from `surface`. `Ok(None)` when the record was made for
/// another polygon record.
pub(crate) fn apply_attributes(mesh: &PolyMesh, surface: &str, data: &[u8]) -> Result<Option<PolyMesh>, StoreError> {
    attributes(mesh, surface, data).map_err(|e| StoreError::damaged(ATTRIBUTES, e))
}

fn attributes(mesh: &PolyMesh, surface: &str, data: &[u8]) -> Result<Option<PolyMesh>, String> {
    let mut r = Reader(data);
    r.head(ATTRIBUTES_MAGIC)?;
    if r.take::<64>()? != surface.as_bytes() {
        return Ok(None);
    }
    let marks = IdMarks { vertex: r.id()?, edge: r.id()?, face: r.id()?, corner: r.id()? };
    let counts = [r.u64()?, r.u64()?, r.u64()?];
    let mut edges = mesh.edges().to_vec();
    let mut faces = mesh.faces().to_vec();

    r.fits(counts[0], 8, "hard edges")?;
    let mut last = 0;
    for _ in 0..counts[0] {
        let id = r.id_after(&mut last)?;
        let i = edges.binary_search_by_key(&id, |e| e.id.0).map_err(|_| format!("hard edge {id} is not in the mesh"))?;
        edges[i].hard = true;
    }
    r.fits(counts[1], 12, "materials")?;
    last = 0;
    for _ in 0..counts[1] {
        let id = r.id_after(&mut last)?;
        let i = faces.binary_search_by_key(&id, |f| f.id.0).map_err(|_| format!("face {id} is not in the mesh"))?;
        faces[i].material = r.u32()?;
    }
    let mut uvs = HashMap::with_capacity(r.fits(counts[2], 24, "uvs")?);
    last = 0;
    for _ in 0..counts[2] {
        let id = r.id_after(&mut last)?;
        let uv = DVec2::new(r.f64()?, r.f64()?);
        if !uv.is_finite() {
            return Err(format!("the uv of corner {id} is not a finite number"));
        }
        uvs.insert(id, uv);
    }
    r.end()?;
    for c in faces.iter_mut().flat_map(|f| f.loops.iter_mut().flatten()) {
        c.uv = uvs.remove(&c.id.0);
    }
    if let Some(id) = uvs.keys().min() {
        return Err(format!("corner {id} is not in the mesh"));
    }
    let out = PolyMesh::from_parts(mesh.vertices().to_vec(), edges, faces, marks).map_err(|e| e.to_string())?;
    if out.marks() != marks {
        return Err("an id is above the recorded high-water mark".into());
    }
    Ok(Some(out))
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let (head, rest) = self.0.split_first_chunk::<N>().ok_or("it ends too early")?;
        self.0 = rest;
        Ok(*head)
    }
    fn u32(&mut self) -> Result<u32, String> {
        self.take().map(u32::from_le_bytes)
    }
    fn u64(&mut self) -> Result<u64, String> {
        self.take().map(u64::from_le_bytes)
    }
    fn f64(&mut self) -> Result<f64, String> {
        self.take().map(f64::from_le_bytes)
    }
    fn id(&mut self) -> Result<u64, String> {
        match self.u64()? {
            0 => Err("an id is zero".into()),
            id if id > MAX_ID => Err(format!("id {id} is too large")),
            id => Ok(id),
        }
    }
    fn id_after(&mut self, last: &mut u64) -> Result<u64, String> {
        let id = self.id()?;
        if id <= *last {
            return Err(format!("id {id} is repeated or out of order"));
        }
        *last = id;
        Ok(id)
    }
    fn head(&mut self, magic: &[u8; 4]) -> Result<(), String> {
        if &self.take::<4>()? != magic {
            return Err("it does not start with its signature".into());
        }
        match (self.take().map(u16::from_le_bytes)?, self.take().map(u16::from_le_bytes)?) {
            (VERSION, 0) => Ok(()),
            (VERSION, flags) => Err(format!("flags {flags:#x} are not known")),
            (v, _) => Err(format!("version {v} is not known")),
        }
    }
    /// The count, when that many elements of at least `size` bytes can still follow.
    fn fits(&self, count: u64, size: usize, what: &str) -> Result<usize, String> {
        let n = usize::try_from(count).ok().filter(|n| *n <= self.0.len() / size);
        n.ok_or_else(|| format!("{count} {what} do not fit into the record"))
    }
    fn end(&self) -> Result<(), String> {
        if self.0.is_empty() { Ok(()) } else { Err(format!("{} bytes follow the last element", self.0.len())) }
    }
}
