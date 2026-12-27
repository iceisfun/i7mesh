use crate::container::{self, ATTRIBUTES, Objects, PART, POLYGON, PROJECT, SCENE, name_of, object_digest, parse};
use crate::json::{Fields, to_bytes};
use crate::live_record::{self as live, Digests, LiveRecord, Unlinked};
use crate::polygon::{apply_attributes, encode_attributes};
use crate::scene_record::{Kind, MAX_DEPTH, NodeRecord, decode_materials, encode_materials};
use crate::{StoreError, atomic, decode_polygon, encode_polygon};
use mesh_core::memory::{Memory, text};
use mesh_core::{LengthUnit, NodeId, ShapeId};
use mesh_ops::{FACE_BYTES, PrimitiveSource};
use mesh_scene::{Document, LiveState, Node, Payload, RawObject, SelectionItem, Shape, StoredShape};
use mesh_topology::PolyMesh;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

/// Written into `requires` when a scene has nodes without a part, which older readers cannot show.
const GROUP_NODES: &str = "group-nodes.v1";
const KNOWN_FEATURES: [&str; 2] = [GROUP_NODES, POLYGON];

/// Keys of a part record that become fields of [`Shape`]. The others are its `meta`, and so is a boolean that this
/// version cannot read.
const PART_FIELDS: [&str; 4] = ["label", "primitive", "refs", "shape_id"];

#[derive(Debug)]
pub struct LoadReport {
    pub document: Document,
    /// Things worth telling the user that did not stop the file from opening.
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveReport {
    /// Digest of the project record.
    pub root: String,
    pub objects: usize,
    pub bytes: u64,
    /// What was written differently from the document in memory.
    pub warnings: Vec<String>,
}

/// Opens read-only, verifies identity, digests, references and geometry, and rebuilds the
/// document. Records are kept in `Document::raw_objects` and `Shape::stored` so that unchanged
/// parts are written back byte for byte.
pub fn load(path: &Path) -> Result<LoadReport, StoreError> {
    let c = container::read(path)?;
    // A quad with its share of vertices and edges is about 190 bytes in a polygon record.
    let polygons: u64 = c.objects.values().filter(|o| o.kind == POLYGON).map(|o| o.data.len() as u64).sum();
    let need = polygons / 190 * FACE_BYTES;
    if let Some(left) = room_for(need).err() {
        return Err(StoreError::TooLarge(format!(
            "the scene needs about {} of memory, but only {} can be used now",
            text(need),
            text(left)
        )));
    }
    let mut warnings = Vec::new();
    if c.unreachable > 0 {
        warnings.push(format!("{} unused records are left out when the file is saved", c.unreachable));
    }
    let root = record(&c.objects, &c.root, PROJECT)?;
    let document_id = root.get(|m| m.parsed("document_id"))?;
    if c.document_id.parse() != Ok(document_id) {
        return Err(root.damaged("its document id is not the one in the header"));
    }
    for f in root.get(requirements)? {
        if !KNOWN_FEATURES.contains(&f) {
            return Err(StoreError::UnsupportedFeature(f.to_owned()));
        }
    }
    for (name, want) in [("axis", "RH_Y_UP"), ("length", "m")] {
        let have = root.get(|m| m.text(name))?;
        if have != want {
            return Err(StoreError::UnsupportedFeature(format!("{name} {have}")));
        }
    }
    let display = root.get(|m| m.text("display"))?;
    let unit = LengthUnit::ALL.into_iter().find(|u| u.symbol() == display);
    let unit = unit.ok_or_else(|| StoreError::UnsupportedFeature(format!("display unit {display}")))?;

    let active = root.get(|m| m.text("active"))?;
    let refs = root.get(|m| m.refs())?;
    let scene = record(&c.objects, root.get(|m| m.reference(active))?, SCENE)?;
    let others =
        refs.iter().filter(|(a, d)| *a != active && c.objects.get(*d).is_some_and(|o| o.kind.starts_with("scene."))).count();
    if others > 0 {
        warnings.push(format!("the file has {others} more scenes; they are kept but not shown"));
    }
    let unknown: BTreeSet<&str> = c.objects.values().map(|o| o.kind.as_str()).filter(|k| !known_kind(k)).collect();
    for kind in unknown {
        warnings.push(format!("records of the kind '{kind}' are not used by this version; they are kept"));
    }

    let mut doc = Document::new();
    doc.id = document_id;
    doc.display_unit = unit;
    doc.scene_id = scene.get(|m| m.parsed("scene_id"))?;
    if let Some(v) = scene.map.get("materials") {
        doc.materials = Arc::new(decode_materials(v).map_err(|e| scene.damaged(e))?);
    }
    read_nodes(&mut doc, &c.objects, &scene, &mut warnings)?;
    if let Some(v) = scene.map.get("sets") {
        let sets = BTreeMap::<String, Vec<SelectionItem>>::deserialize(v).map_err(|e| scene.damaged(format!("'sets': {e}")))?;
        let kept = valid_sets(&doc, &sets);
        if kept != sets {
            warnings.push("saved selections named things that are not in the scene; those were dropped".into());
        }
        doc.sets = Arc::new(kept);
    }
    doc.raw_objects = Arc::new(c.objects);
    Ok(LoadReport { document: doc, warnings })
}

fn known_kind(k: &str) -> bool {
    [PROJECT, SCENE, PART, POLYGON, ATTRIBUTES].contains(&k)
}

struct Record {
    name: String,
    map: Map<String, Value>,
}

impl Record {
    fn damaged(&self, problem: impl ToString) -> StoreError {
        StoreError::damaged(&self.name, problem)
    }
    fn get<'a, T>(&'a self, f: impl FnOnce(&'a Map<String, Value>) -> Result<T, String>) -> Result<T, StoreError> {
        f(&self.map).map_err(|e| self.damaged(e))
    }
}

/// The object with this digest, which must have this kind.
fn object<'a>(objects: &'a Objects, digest: &str, kind: &str) -> Result<&'a RawObject, StoreError> {
    let o = objects.get(digest).ok_or_else(|| StoreError::damaged(name_of(kind, digest), "it is not in the file"))?;
    let family = kind.split_once(".v").map_or(kind, |(f, _)| f);
    if o.kind == kind {
        Ok(o)
    } else if o.kind.split_once(".v").is_some_and(|(f, _)| f == family) {
        // The same thing in another version.
        Err(StoreError::UnsupportedFeature(o.kind.clone()))
    } else {
        Err(StoreError::damaged(name_of(&o.kind, digest), format!("a {kind} record is expected here")))
    }
}

fn record(objects: &Objects, digest: &str, kind: &str) -> Result<Record, StoreError> {
    let o = object(objects, digest, kind)?;
    Ok(Record { name: name_of(kind, digest), map: parse(o, digest)? })
}

fn requirements(m: &Map<String, Value>) -> Result<Vec<&str>, String> {
    let list = m.field("requires")?.as_array().ok_or("'requires' is not a list")?;
    list.iter().map(|v| v.as_str().ok_or_else(|| "'requires' has an entry that is not text".to_owned())).collect()
}

fn read_nodes(doc: &mut Document, objects: &Objects, scene: &Record, warnings: &mut Vec<String>) -> Result<(), StoreError> {
    let list = scene.get(|m| m.field("nodes")?.as_array().ok_or_else(|| "'nodes' is not a list".to_owned()))?;
    let mut nodes = Vec::with_capacity(list.len());
    let mut children: HashMap<Option<NodeId>, Vec<usize>> = HashMap::new();
    let mut ids = HashMap::with_capacity(list.len());
    for (i, v) in list.iter().enumerate() {
        let n = NodeRecord::decode(v).map_err(|e| scene.damaged(e))?;
        if ids.insert(n.id, i).is_some() {
            return Err(scene.damaged(format!("two nodes have the id {}", n.id)));
        }
        children.entry(n.parent).or_default().push(i);
        nodes.push(n);
    }
    if let Some(n) = nodes.iter().find(|n| n.parent.is_some_and(|p| !ids.contains_key(&p))) {
        return Err(scene.damaged(format!("the parent of node {} is not in the scene", n.id)));
    }

    // Parents first, brothers and sisters in list order.
    let refs: HashMap<&str, &str> = scene.get(|m| m.refs())?.into_iter().collect();
    let mut parts = Parts {
        objects,
        loaded: HashMap::new(),
        meshes: HashMap::new(),
        finished: HashMap::new(),
        digests: HashMap::new(),
        live: Vec::new(),
        unread: Vec::new(),
    };
    let mut open: Vec<(usize, usize)> = children.get(&None).into_iter().flatten().rev().map(|i| (0, *i)).collect();
    while let Some((depth, i)) = open.pop() {
        let n = &nodes[i];
        if depth >= MAX_DEPTH {
            return Err(scene.damaged(format!("nodes are nested deeper than {MAX_DEPTH}")));
        }
        let payload = match (&n.part, n.kind) {
            (Some(alias), _) => {
                let digest = refs.get(alias.as_str()).copied();
                let digest = digest.ok_or_else(|| scene.damaged(format!("node {} uses the unknown part '{alias}'", n.id)))?;
                if n.pin.as_ref().is_some_and(|p| p.revision != digest) {
                    return Err(scene.damaged(format!("node {} is pinned to another revision than its part", n.id)));
                }
                Payload::Mesh(parts.shape(doc, digest, warnings)?)
            }
            (None, Kind::Datum) => Payload::Datum,
            (None, _) => Payload::Group,
        };
        if n.channels_ignored {
            warnings.push(format!("the channels of '{}' did not fit its matrix and were recomputed", n.name));
        }
        doc.insert_node(Node {
            id: n.id,
            parent: n.parent,
            transform: n.transform,
            visible: n.visible,
            locked: n.locked,
            pin: n.pin.clone(),
            ..Node::new(n.name.clone(), payload)
        })?;
        open.extend(children.get(&Some(n.id)).into_iter().flatten().rev().map(|c| (depth + 1, *c)));
    }
    if doc.node_count() != nodes.len() {
        return Err(scene.damaged("some nodes are their own ancestors"));
    }
    for (shape, why) in parts.unread {
        let name = doc.users_of(shape).next().map_or("", |n| n.name.as_str());
        warnings.push(format!("the live boolean of '{name}' cannot be read, so it is an ordinary mesh: {why}"));
    }
    live::link(doc, parts.live, &parts.digests, warnings);
    Ok(())
}

/// Loads every part and polygon record once.
struct Parts<'a> {
    objects: &'a Objects,
    loaded: HashMap<String, ShapeId>,
    meshes: HashMap<String, PolyMesh>,
    /// By the records of the surface and of the attributes. Copies share their mesh again, as they did when
    /// they were saved.
    finished: HashMap<Digests, Arc<PolyMesh>>,
    /// The records of the mesh of every shape.
    digests: HashMap<ShapeId, Digests>,
    live: Vec<Unlinked>,
    /// Shapes with something that should be a live boolean, and what is wrong with it.
    unread: Vec<(ShapeId, String)>,
}

impl Parts<'_> {
    fn shape(&mut self, doc: &mut Document, digest: &str, warnings: &mut Vec<String>) -> Result<ShapeId, StoreError> {
        if let Some(id) = self.loaded.get(digest) {
            return Ok(*id);
        }
        let part = record(self.objects, digest, PART)?;
        let fields = PartFields::decode(&part.map).map_err(|e| part.damaged(e))?;
        if fields.source.is_none() && part.map.get("primitive").is_some_and(|v| !v.is_null()) {
            warnings.push(format!("the creation inputs of '{}' are not known to this version", fields.label));
        }
        let surface = part.get(|m| m.reference("surface"))?;
        let attributes = part.get(|m| m.refs())?.into_iter().find(|(a, _)| *a == "attributes").map(|(_, d)| d);
        let (mesh, fits) = self.mesh(surface, attributes, &fields.label, warnings)?;
        if mesh.faces().iter().any(|f| f.loops.len() > 1) {
            warnings.push(format!("'{}' has faces with inner loops, which this version cannot draw or export", fields.label));
        }
        let mut id: ShapeId = part.get(|m| m.parsed("shape_id"))?;
        if doc.shape(id).is_some() {
            // Two revisions of one published part in the same scene.
            id = ShapeId::new();
        }
        let mut meta = fields.meta;
        let cut_faces = meta.get(live::CUT_FACES).and_then(|v| live::decode_faces(v, &mesh));
        if cut_faces.is_some() {
            meta.remove(live::CUT_FACES);
        }
        // Without attributes that fit, it is not the mesh that the records describe.
        self.digests.insert(id, (surface.to_owned(), attributes.map(|a| if fits { a.to_owned() } else { String::new() })));
        let stored = Some(StoredShape { part: digest.to_owned(), surface: surface.to_owned() });
        if let Some(record) = fields.live {
            let refs: HashMap<&str, &str> = part.get(|m| m.refs())?.into_iter().collect();
            let base = part.get(|m| m.reference(live::BASE))?;
            match self.mesh(base, refs.get(live::BASE_ATTRIBUTES).copied(), &fields.label, warnings) {
                Ok((base, _)) => {
                    if record.unknown_primitive {
                        warnings.push(format!("the creation inputs of '{}' are not known to this version", fields.label));
                    }
                    self.live.push(Unlinked { shape: id, record, base });
                }
                Err(e @ StoreError::TooLarge(_)) => return Err(e),
                Err(e) => {
                    self.unread.push((id, e.to_string()));
                    // What cannot be read stays as it is.
                    meta = PartFields::plain(&part.map).map_err(|e| part.damaged(e))?.meta;
                }
            }
        } else if let Some(e) = fields.unread {
            self.unread.push((id, e));
        }
        doc.insert_shape(Shape {
            id,
            stored,
            source: fields.source,
            meta,
            cut_faces: Arc::new(cut_faces.unwrap_or_default()),
            ..Shape::new(fields.label, mesh)
        });
        self.loaded.insert(digest.to_owned(), id);
        Ok(id)
    }

    /// The mesh of two records, and whether the attributes belong to it.
    fn mesh(
        &mut self,
        surface: &str,
        attributes: Option<&str>,
        label: &str,
        warnings: &mut Vec<String>,
    ) -> Result<(Arc<PolyMesh>, bool), StoreError> {
        let mut mesh = self.surface(surface)?;
        let key = (surface.to_owned(), attributes.map(str::to_owned));
        let known = self.finished.get(&key).cloned();
        let mut fits = true;
        if let Some(a) = attributes.filter(|_| known.is_none()) {
            let o = self.objects.get(a).filter(|o| o.kind == ATTRIBUTES);
            // Another version was reported with the unknown kinds.
            if let Some(o) = o {
                let done = apply_attributes(&mesh, surface, &o.data).map_err(|e| rename(e, name_of(ATTRIBUTES, a)))?;
                match done {
                    Some(m) => mesh = m,
                    None => {
                        fits = false;
                        warnings.push(format!(
                            "the uvs, hard edges and materials of '{label}' belong to other geometry and were dropped"
                        ));
                    }
                }
            }
        }
        let mesh = known.unwrap_or_else(|| Arc::new(mesh));
        if fits {
            // One that does not fit is reported for every part.
            self.finished.insert(key, mesh.clone());
        }
        Ok((mesh, fits))
    }

    fn surface(&mut self, digest: &str) -> Result<PolyMesh, StoreError> {
        if let Some(m) = self.meshes.get(digest) {
            return Ok(m.clone());
        }
        let o = object(self.objects, digest, POLYGON)?;
        let mesh = decode_polygon(&o.data).map_err(|e| rename(e, name_of(POLYGON, digest)))?;
        self.meshes.insert(digest.to_owned(), mesh.clone());
        Ok(mesh)
    }
}

/// The same finding with the record it was found in.
fn rename(e: StoreError, record: String) -> StoreError {
    match e {
        StoreError::Damaged { problem, .. } => StoreError::Damaged { record, problem },
        e => e,
    }
}

/// What a part record says apart from its geometry and id.
struct PartFields {
    label: String,
    source: Option<PrimitiveSource>,
    live: Option<LiveRecord>,
    /// Why there is no `live` although the record has something of that name.
    unread: Option<String>,
    /// Including, under `refs`, the references this version does not know.
    meta: Map<String, Value>,
}

impl PartFields {
    fn decode(m: &Map<String, Value>) -> Result<Self, String> {
        let mut out = PartFields::plain(m)?;
        let Some(v) = m.get(live::FIELD) else { return Ok(out) };
        match LiveRecord::decode(v).and_then(|l| m.reference(live::BASE).map(|_| l)) {
            Err(e) => out.unread = Some(e),
            Ok(l) => {
                out.live = Some(l);
                out.source = None;
                out.meta.remove(live::FIELD);
                let mut refs = out.meta.remove("refs").and_then(|v| v.as_object().cloned()).unwrap_or_default();
                refs.retain(|a, _| a != live::BASE && a != live::BASE_ATTRIBUTES);
                if !refs.is_empty() {
                    out.meta.insert("refs".into(), refs.into());
                }
            }
        }
        Ok(out)
    }

    /// Whether a record with these fields says what the shape is. Its meshes are not compared.
    fn describe(mut self, shape: &Shape) -> bool {
        if let Some(faces) = self.meta.get(live::CUT_FACES).and_then(|v| live::decode_faces(v, &shape.mesh)) {
            self.meta.remove(live::CUT_FACES);
            if faces != *shape.cut_faces {
                return false;
            }
        } else if !shape.cut_faces.is_empty() {
            return false;
        }
        let live = match (&self.live, shape.live.as_deref()) {
            (None, None) => true,
            (Some(r), Some(l)) => r.describes(l),
            _ => false,
        };
        live && self.label == shape.label && self.source == shape.source && self.meta == shape.meta
    }

    /// Without the live boolean, which stays among the unknown fields.
    fn plain(m: &Map<String, Value>) -> Result<Self, String> {
        let mut meta: Map<String, Value> =
            m.iter().filter(|(k, _)| !PART_FIELDS.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
        let refs: Map<String, Value> = m
            .refs()?
            .into_iter()
            .filter(|(a, _)| !["surface", "attributes"].contains(a))
            .map(|(a, d)| (a.to_owned(), d.into()))
            .collect();
        if !refs.is_empty() {
            meta.insert("refs".into(), refs.into());
        }
        let source = m.get("primitive").and_then(|v| PrimitiveSource::deserialize(v).ok());
        Ok(PartFields { label: m.text("label")?.to_owned(), source, live: None, unread: None, meta })
    }
}

/// Without the items that point at nothing.
fn valid_sets(doc: &Document, sets: &BTreeMap<String, Vec<SelectionItem>>) -> BTreeMap<String, Vec<SelectionItem>> {
    let ok = |i: &SelectionItem| match i.component {
        None => doc.node(i.node).is_some(),
        Some(c) => doc.mesh_of(i.node).is_some_and(|m| m.contains(c)),
    };
    sets.iter().map(|(name, items)| (name.clone(), items.iter().copied().filter(ok).collect())).collect()
}

/// Writes a sibling temporary file, reopens and verifies it, then replaces `path` atomically. The
/// old file survives any failure.
pub fn save(doc: &Document, path: &Path) -> Result<SaveReport, StoreError> {
    write(doc, path, true)
}

/// Like [`save`], for a copy that must not cost much: of the new file only the digests are checked, so the
/// scene is not in memory a second time.
pub fn save_copy(doc: &Document, path: &Path) -> Result<SaveReport, StoreError> {
    write(doc, path, false)
}

fn write(doc: &Document, path: &Path, compare: bool) -> Result<SaveReport, StoreError> {
    container::refuse_open_database(path)?;
    let need = doc.bytes_to_save();
    if let Some(left) = room_for(need).err() {
        return Err(StoreError::CannotSave(format!(
            "that takes about {} of memory, but only {} can be used now; close other programs and try again",
            text(need),
            text(left)
        )));
    }
    let mut w = Writer {
        doc,
        old: &doc.raw_objects,
        new: Objects::new(),
        encoded: HashMap::new(),
        kept: HashMap::new(),
        warnings: Vec::new(),
    };
    // Such a mesh is computed again on opening. A program that knows nothing of live booleans takes it for the final one.
    for r in doc.live_report() {
        let why = match r.state {
            LiveState::Current => continue,
            LiveState::Working => "is still being cut".to_owned(),
            LiveState::Failed(why) => format!("does not show its present cutters ({why})"),
        };
        let name = doc.node(r.target).map_or("", |n| n.name.as_str());
        let old = "which i7mesh 0.1.6 and older show as if it were the present one";
        w.warnings.push(format!("'{name}' {why}; the file has its last result, {old}"));
    }
    let root = w.project()?;
    let Writer { new, mut warnings, .. } = w;
    let objects = container::closure(&root, |d| Ok(new.get(d).or_else(|| doc.raw_objects.get(d)).cloned()))?;
    drop(new);
    let count = objects.len();
    let bytes = atomic::replace(path, |tmp| {
        container::write(tmp, &doc.id.to_string(), &root, &objects)?;
        // The check needs the room.
        drop(objects);
        let failed = |e| StoreError::CannotSave(format!("the new file did not pass its check: {e}"));
        let size = || Ok(std::fs::metadata(tmp).map_err(StoreError::io(tmp))?.len());
        if !compare {
            container::read(tmp).map_err(failed)?;
            return size();
        }
        let back = match load(tmp) {
            Ok(b) => b,
            // Work must not be lost for want of memory. The digests of all records are still compared.
            Err(StoreError::TooLarge(_)) => {
                container::read(tmp).map_err(failed)?;
                warnings
                    .push("there was not enough memory to compare the geometry in the new file; only its digests were".into());
                return size();
            }
            Err(e) => return Err(failed(e)),
        };
        if let Some(what) = difference(doc, &back.document) {
            return Err(StoreError::CannotSave(format!("the new file did not pass its check: {what} came back different")));
        }
        size()
    })?;
    Ok(SaveReport { root, objects: count, bytes, warnings })
}

/// How much there is instead when the memory is not enough for this.
fn room_for(bytes: u64) -> Result<(), u64> {
    if bytes < 64 << 20 {
        return Ok(());
    }
    match Memory::now().map(Memory::to_spend) {
        Some(left) if left < bytes => Err(left),
        _ => Ok(()),
    }
}

/// The first thing in which a file read back differs from what was to be saved.
fn difference(want: &Document, have: &Document) -> Option<String> {
    if want.id != have.id || want.scene_id != have.scene_id || want.display_unit != have.display_unit {
        return Some("the document settings".into());
    }
    if want.materials != have.materials {
        return Some("the material list".into());
    }
    if valid_sets(want, &want.sets) != *have.sets {
        return Some("a saved selection".into());
    }
    let (a, b) = (want.walk(), have.walk());
    if a.len() != b.len() {
        return Some("the number of nodes".into());
    }
    // Copies share their mesh. Every pair is compared once.
    let mut equal: HashSet<(*const PolyMesh, *const PolyMesh)> = HashSet::new();
    let mut same_mesh = |x: &Arc<PolyMesh>, y: &Arc<PolyMesh>| {
        let pair = (Arc::as_ptr(x), Arc::as_ptr(y));
        equal.contains(&pair) || (x == y && equal.insert(pair))
    };
    for ((_, a), (_, b)) in a.into_iter().zip(b) {
        let node = |n: &Node| NodeRecord::new(n, None, None);
        if node(a) != node(b) {
            return Some(format!("the node '{}'", a.name));
        }
        let same = match (want.shape_of(a.id), have.shape_of(b.id)) {
            (Some(x), Some(y)) => {
                let live = match (x.live.as_deref(), y.live.as_deref()) {
                    (None, None) => true,
                    (Some(a), Some(b)) => {
                        (a.target, a.base_source, &a.steps) == (b.target, b.base_source, &b.steps) && same_mesh(&a.base, &b.base)
                    }
                    _ => false,
                };
                live && x.label == y.label && x.source == y.source && x.cut_faces == y.cut_faces && same_mesh(&x.mesh, &y.mesh)
            }
            (None, None) => true,
            _ => false,
        };
        if !same {
            return Some(format!("the shape of '{}'", a.name));
        }
    }
    None
}

struct Writer<'a> {
    doc: &'a Document,
    /// Records of the file the document came from.
    old: &'a Objects,
    new: Objects,
    /// The surface record and the attributes record of every mesh written so far.
    encoded: HashMap<*const PolyMesh, Digests>,
    /// The same for meshes in part records that were taken over from the old file.
    kept: HashMap<*const PolyMesh, Digests>,
    warnings: Vec<String>,
}

impl Writer<'_> {
    fn put(&mut self, kind: &str, data: Vec<u8>) -> String {
        let digest = object_digest(kind, &data);
        self.new.insert(digest.clone(), RawObject { kind: kind.to_owned(), data: data.into() });
        digest
    }

    /// Reuses the old record when the content is the same, although this writer would spell it
    /// differently.
    fn put_json(&mut self, kind: &str, old: Option<(&str, &Map<String, Value>)>, map: Map<String, Value>) -> String {
        match old {
            Some((digest, before)) if *before == map => digest.to_owned(),
            _ => self.put(kind, to_bytes(&Value::Object(map))),
        }
    }

    fn project(&mut self) -> Result<String, StoreError> {
        let old = container::root_of(self.old);
        let old = old.map(|d| Ok::<_, StoreError>((parse(&self.old[&d], &d)?, d))).transpose()?;
        let mut m = old.as_ref().map(|(m, _)| m.clone()).unwrap_or_default();
        let active = m.text("active").unwrap_or("main").to_owned();
        let old_scene = m.reference(&active).ok().map(str::to_owned);
        let scene = self.scene(old_scene.as_deref())?;

        let mut requires: BTreeSet<String> =
            requirements(&m).unwrap_or_default().into_iter().map(str::to_owned).chain([POLYGON.to_owned()]).collect();
        if self.doc.nodes().any(|n| n.shape().is_none()) {
            requires.insert(GROUP_NODES.into());
        }
        // The order in an old record has no meaning; keep it.
        if requirements(&m).unwrap_or_default().len() != requires.len() {
            m.insert("requires".into(), json!(requires));
        }
        let mut refs = m.get("refs").and_then(Value::as_object).cloned().unwrap_or_default();
        refs.insert(active.clone(), scene.into());
        m.insert("refs".into(), refs.into());
        m.insert("active".into(), active.into());
        m.insert("axis".into(), "RH_Y_UP".into());
        m.insert("length".into(), "m".into());
        m.insert("display".into(), self.doc.display_unit.symbol().into());
        if m.parsed("document_id") != Ok(self.doc.id) {
            m.insert("document_id".into(), json!(self.doc.id));
        }
        Ok(self.put_json(PROJECT, old.as_ref().map(|(m, d)| (d.as_str(), m)), m))
    }

    fn scene(&mut self, old: Option<&str>) -> Result<String, StoreError> {
        let doc = self.doc;
        let before = old.map(|d| record(self.old, d, SCENE)).transpose()?;
        let mut m = before.as_ref().map(|r| r.map.clone()).unwrap_or_default();
        let old_refs: BTreeMap<String, String> =
            m.refs().unwrap_or_default().into_iter().map(|(a, d)| (a.to_owned(), d.to_owned())).collect();
        let old_nodes: HashMap<NodeId, &Value> = before
            .iter()
            .filter_map(|r| r.map.get("nodes")?.as_array())
            .flatten()
            .filter_map(|v| Some((v.as_object()?.parsed("id").ok()?, v)))
            .collect();
        let old_alias = |v: Option<&&Value>| v.and_then(|v| v.get("part")).and_then(Value::as_str).map(str::to_owned);

        // References no node used were there for another reason and stay. The others are collected
        // from the nodes again.
        let used: BTreeSet<String> = old_nodes.values().filter_map(|v| old_alias(Some(v))).collect();
        let mut refs = old_refs.clone();
        refs.retain(|a, _| !used.contains(a));

        let parts = self.parts()?;
        let mut nodes = Vec::with_capacity(doc.node_count());
        for (_, n) in doc.walk() {
            let old_node = old_nodes.get(&n.id);
            let mut pin = n.pin.clone();
            let alias = match n.shape() {
                None => None,
                Some(id) => {
                    let digest = parts.get(&id).ok_or(mesh_scene::SceneError::MissingShape(id))?.clone();
                    if pin.as_ref().is_some_and(|p| p.revision != digest) {
                        // Its geometry was changed through another object that shares the shape.
                        pin = None;
                        self.warnings.push(format!(
                            "'{}' no longer has the geometry it was pinned to; it was saved without the pin",
                            n.name
                        ));
                    }
                    let holds = |a: &String| old_refs.get(a) == Some(&digest);
                    let alias = old_alias(old_node)
                        .filter(holds)
                        .or_else(|| old_refs.iter().find(|(a, d)| **d == digest && used.contains(*a)).map(|(a, _)| a.clone()))
                        .unwrap_or_else(|| {
                            let taken = |a: &String| refs.get(a).is_some_and(|d| *d != digest);
                            std::iter::once(id.to_string())
                                .chain((2..).map(|i| format!("{id}-{i}")))
                                .find(|a| !taken(a))
                                .unwrap_or_default()
                        });
                    refs.insert(alias.clone(), digest);
                    Some(alias)
                }
            };
            if !n.transform.is_finite() || !n.transform.to_affine().is_finite() {
                return Err(StoreError::CannotSave(format!("the placement of '{}' is not finite", n.name)));
            }
            nodes.push(NodeRecord::new(n, alias, pin).encode(old_node.copied()));
        }
        m.insert("refs".into(), json!(refs));
        if !reordered_only_across_parents(m.get("nodes"), &nodes) {
            m.insert("nodes".into(), nodes.into());
        }
        if m.parsed("scene_id") != Ok(doc.scene_id) {
            m.insert("scene_id".into(), json!(doc.scene_id));
        }

        let old_materials = m.get("materials").and_then(|v| decode_materials(v).ok());
        let default = Document::new().materials;
        if old_materials.as_ref().unwrap_or(&default) != &*doc.materials {
            m.insert("materials".into(), encode_materials(&doc.materials));
        }
        let sets = valid_sets(doc, &doc.sets);
        if sets.is_empty() {
            m.remove("sets");
        } else {
            m.insert("sets".into(), json!(sets));
        }
        let old = old.zip(before.as_ref().map(|r| &r.map));
        Ok(self.put_json(SCENE, old, m))
    }

    /// The part records of all shapes in the scene. Cutters come before what they cut, which names their records.
    fn parts(&mut self) -> Result<HashMap<ShapeId, String>, StoreError> {
        let doc = self.doc;
        let live: HashMap<ShapeId, usize> = doc.live_report().into_iter().enumerate().map(|(i, r)| (r.shape, i + 1)).collect();
        let mut nodes: Vec<(ShapeId, &Node)> = doc.walk().into_iter().filter_map(|(_, n)| Some((n.shape()?, n))).collect();
        nodes.sort_by_key(|(s, _)| live.get(s));
        let mut out = HashMap::new();
        for (id, n) in nodes {
            if out.contains_key(&id) {
                continue;
            }
            let shape = doc.shape(id).ok_or(mesh_scene::SceneError::MissingShape(id))?;
            let digest = self.part(shape).map_err(|e| match e {
                StoreError::CannotSave(e) => StoreError::CannotSave(format!("'{}': {e}", n.name)),
                e => e,
            })?;
            out.insert(id, digest);
        }
        Ok(out)
    }

    fn mesh(&mut self, mesh: &Arc<PolyMesh>) -> Result<Digests, StoreError> {
        if let Some(known) = self.encoded.get(&Arc::as_ptr(mesh)) {
            return Ok(known.clone());
        }
        let surface = self.put(POLYGON, encode_polygon(mesh)?);
        let attributes = encode_attributes(mesh, &surface)?.map(|data| self.put(ATTRIBUTES, data));
        self.encoded.insert(Arc::as_ptr(mesh), (surface.clone(), attributes.clone()));
        Ok((surface, attributes))
    }

    fn part(&mut self, shape: &Shape) -> Result<String, StoreError> {
        if let Some(s) = &shape.stored
            && let Some(o) = self.old.get(&s.part)
        {
            let old = parse(o, &s.part)?;
            if PartFields::decode(&old).is_ok_and(|f| f.describe(shape)) {
                if let Ok(surface) = old.reference("surface") {
                    let attributes = old.reference("attributes").ok().map(str::to_owned);
                    self.kept.insert(Arc::as_ptr(&shape.mesh), (surface.to_owned(), attributes));
                }
                return Ok(s.part.clone());
            }
        }
        let (surface, attributes) = self.mesh(&shape.mesh)?;
        let mut m = shape.meta.clone();
        let mut refs = m.remove("refs").and_then(|v| v.as_object().cloned()).unwrap_or_default();
        if let Some(l) = shape.live.as_deref() {
            let (base, more) = self.mesh(&l.base)?;
            refs.insert(live::BASE.into(), base.into());
            refs.remove(live::BASE_ATTRIBUTES);
            if let Some(a) = more {
                refs.insert(live::BASE_ATTRIBUTES.into(), a.into());
            }
            let result = (surface.clone(), attributes.clone());
            let record = LiveRecord::encode(l, &result, |m| match self.kept.get(&Arc::as_ptr(m)) {
                Some(known) => Ok(known.clone()),
                None => self.mesh(m),
            })?;
            m.insert(live::FIELD.into(), record);
        }
        if !shape.cut_faces.is_empty() {
            m.insert(live::CUT_FACES.into(), live::encode_faces(&shape.cut_faces));
        }
        if let Some(a) = attributes {
            refs.insert("attributes".into(), a.into());
        }
        refs.insert("surface".into(), surface.into());
        m.insert("refs".into(), refs.into());
        m.insert("label".into(), shape.label.clone().into());
        m.insert("shape_id".into(), json!(shape.id));
        m.entry("source").or_insert_with(|| "baked".into());
        if let Some(s) = shape.source {
            m.insert("primitive".into(), json!(s));
        }
        Ok(self.put(PART, to_bytes(&Value::Object(m))))
    }
}

/// The list in the old record may name children before their parent. That is the same scene as long
/// as the nodes and the order under each parent agree.
fn reordered_only_across_parents(old: Option<&Value>, new: &[Value]) -> bool {
    let by_parent = |list: &[Value]| {
        let mut m: HashMap<String, Vec<Value>> = HashMap::new();
        for v in list {
            m.entry(v.get("parent").map(Value::to_string).unwrap_or_default()).or_default().push(v.clone());
        }
        m
    };
    old.and_then(Value::as_array).is_some_and(|old| old == new || (old.len() == new.len() && by_parent(old) == by_parent(new)))
}
