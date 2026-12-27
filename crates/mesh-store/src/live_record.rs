//! Live booleans in `part.v1`: what the shape is cut by, and what its polygon was made from. A reader that knows
//! nothing of this shows the polygon, which is the result.

use crate::json::{Fields, is_digest, numbers};
use crate::scene_record::{decode_matrix, matrix_values};
use mesh_core::{DAffine3, FaceId, NodeId};
use mesh_ops::{BooleanKind, PrimitiveSource};
use mesh_scene::{Cut, Document, Inputs, Live, Step};
use mesh_topology::PolyMesh;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

pub(crate) const FIELD: &str = "boolean";
pub(crate) const CUT_FACES: &str = "cut_faces";
/// Aliases of the mesh before the cuts.
pub(crate) const BASE: &str = "boolean_base";
pub(crate) const BASE_ATTRIBUTES: &str = "boolean_base_attributes";
const VERSION: u64 = 1;

/// The records of a mesh: its polygons, and what goes with them.
pub(crate) type Digests = (String, Option<String>);

/// The mesh of a cutter when the result was made, and where it was.
#[derive(Clone, Debug, PartialEq)]
struct Made {
    mesh: Digests,
    to_base: DAffine3,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LiveRecord {
    target: NodeId,
    result: Digests,
    primitive: Option<PrimitiveSource>,
    /// There are creation inputs that this version does not know.
    pub unknown_primitive: bool,
    steps: Vec<(Cut, Option<Made>)>,
}

fn digests(m: &Map<String, Value>, surface: &str, attributes: &str) -> Result<Digests, String> {
    let digest = |name: &str| {
        let d = m.text(name)?;
        if is_digest(d) { Ok(d.to_owned()) } else { Err(format!("'{name}' is not a digest")) }
    };
    let more = m.get(attributes).filter(|v| !v.is_null()).map(|_| digest(attributes)).transpose()?;
    Ok((digest(surface)?, more))
}

impl LiveRecord {
    /// `Err` also when it is of a later version.
    pub(crate) fn decode(v: &Value) -> Result<Self, String> {
        let m = v.as_object().ok_or("it is not an object")?;
        match m.field("version")?.as_u64() {
            Some(VERSION) => {}
            _ => return Err(format!("version {} is not known", m["version"])),
        }
        let mut seen = HashSet::new();
        let step = |v: &Value| {
            let m = v.as_object().ok_or("a step is not an object")?;
            let cut = Cut {
                node: m.parsed("node")?,
                kind: BooleanKind::deserialize(m.field("kind")?).map_err(|e| format!("'kind': {e}"))?,
            };
            if !seen.insert(cut.node) {
                return Err("a cutter is there twice".to_owned());
            }
            // The result may not be known to belong to this step.
            let known = m.get("surface").is_some_and(|v| !v.is_null());
            let made = known.then(|| {
                Ok::<_, String>(Made { mesh: digests(m, "surface", "attributes")?, to_base: decode_matrix(m.field("matrix")?)? })
            });
            Ok((cut, made.transpose()?))
        };
        let steps = m.field("steps")?.as_array().ok_or("'steps' is not a list")?;
        let steps = steps.iter().map(step).collect::<Result<Vec<_>, String>>()?;
        if steps.is_empty() {
            return Err("it has no steps".into());
        }
        let primitive = m.get("primitive").filter(|v| !v.is_null());
        let known = primitive.and_then(|v| PrimitiveSource::deserialize(v).ok());
        Ok(LiveRecord {
            target: m.parsed("target")?,
            result: digests(m, "result", "result_attributes")?,
            unknown_primitive: primitive.is_some() && known.is_none(),
            primitive: known,
            steps,
        })
    }

    /// Whether this is the definition. The meshes are not compared.
    pub(crate) fn describes(&self, l: &Live) -> bool {
        self.target == l.target && self.primitive == l.base_source && self.steps.iter().map(|s| s.0).eq(l.steps.iter().copied())
    }

    /// `encoded` gives the records of a mesh.
    pub(crate) fn encode<E>(
        l: &Live,
        result: &Digests,
        mut encoded: impl FnMut(&Arc<PolyMesh>) -> Result<Digests, E>,
    ) -> Result<Value, E> {
        // Steps that were changed since the result was made are written without what it was made of.
        let made = l.made_of.as_ref().filter(|i| {
            let same = |(c, s): (&Cut, &Step)| c.kind == s.kind;
            Arc::ptr_eq(&i.base, &l.base) && i.steps.len() == l.steps.len() && l.steps.iter().zip(&i.steps).all(same)
        });
        let mut steps = Vec::with_capacity(l.steps.len());
        for (k, c) in l.steps.iter().enumerate() {
            let mut m = json!({"node": c.node, "kind": c.kind});
            if let Some(s) = made.map(|i| &i.steps[k]) {
                let (surface, attributes) = encoded(&s.mesh)?;
                m["surface"] = surface.into();
                m["attributes"] = json!(attributes);
                m["matrix"] = numbers(matrix_values(&s.to_base));
            }
            steps.push(m);
        }
        Ok(json!({
            "version": VERSION,
            "target": l.target,
            "result": result.0,
            "result_attributes": result.1,
            "primitive": l.base_source,
            "steps": steps,
        }))
    }
}

/// A part with a live boolean, before the nodes it names are known.
pub(crate) struct Unlinked {
    pub shape: mesh_core::ShapeId,
    pub record: LiveRecord,
    pub base: Arc<PolyMesh>,
}

/// Makes the relations. One that no longer holds ends, and the shape keeps the result as an ordinary mesh.
/// `known` has the records that the meshes in the document were loaded from.
pub(crate) fn link(
    doc: &mut Document,
    list: Vec<Unlinked>,
    known: &HashMap<mesh_core::ShapeId, Digests>,
    warnings: &mut Vec<String>,
) {
    let mut linked = Vec::new();
    for Unlinked { shape, record, base } in list {
        let target = record.target;
        let end = |doc: &mut Document| {
            if let Some(mut s) = doc.shape(shape).cloned() {
                s.stored = None;
                doc.insert_shape(s);
            }
        };
        let name = doc.node(target).map(|n| n.name.clone()).unwrap_or_default();
        if doc.node(target).and_then(|n| n.shape()) != Some(shape) {
            // A program that knows nothing of this has copied the part or deleted the target.
            end(doc);
            continue;
        }
        if known.get(&shape) != Some(&record.result) {
            warnings.push(format!("another program has edited '{name}'; its live boolean has ended"));
            end(doc);
            continue;
        }
        if record.steps.iter().any(|(c, _)| doc.mesh_of(c.node).is_none()) {
            warnings.push(format!("a cutter of '{name}' is gone; its live boolean has ended and the cut stays"));
            end(doc);
            continue;
        }
        let made = |(c, m): &(Cut, Option<Made>)| {
            let m = m.as_ref()?;
            let node = doc.node(c.node)?;
            // Of another mesh than the one it has now, the result has to be made anew.
            let same = known.get(&node.shape()?) == Some(&m.mesh);
            let mesh = doc.mesh_of(c.node).filter(|_| same)?.clone();
            Some(Step { mesh, to_base: m.to_base, kind: c.kind })
        };
        let steps: Option<Vec<Step>> = record.steps.iter().map(made).collect();
        let mut live = Live::new(target, base.clone(), record.primitive, record.steps.iter().map(|s| s.0).collect());
        live.made_of = steps.map(|steps| Arc::new(Inputs { base, steps }));
        if let Some(mut s) = doc.shape(shape).cloned() {
            s.live = Some(Arc::new(live));
            s.source = None;
            // It is still what its record says.
            doc.insert_shape(s);
        }
        linked.push((shape, name));
    }
    for shape in doc.live_rings() {
        doc.set_live(shape, None);
        let name = linked.iter().find(|l| l.0 == shape).map_or("", |l| l.1.as_str());
        warnings.push(format!("'{name}' is cut by itself in the end; its live boolean has ended"));
    }
    let report = doc.live_report();
    let old = report.iter().filter(|r| r.state != mesh_scene::LiveState::Current);
    for name in old.filter_map(|r| linked.iter().find(|l| l.0 == r.shape)).map(|l| &l.1) {
        warnings.push(format!("the live boolean of '{name}' is out of date and is computed again"));
    }
}

/// Rows of consecutive ids, first and last.
pub(crate) fn encode_faces(faces: &BTreeSet<FaceId>) -> Value {
    let mut rows: Vec<[u64; 2]> = Vec::new();
    for f in faces {
        match rows.last_mut() {
            Some(r) if r[1] + 1 == f.0 => r[1] = f.0,
            _ => rows.push([f.0, f.0]),
        }
    }
    json!(rows)
}

/// The faces of the mesh that are in the rows. `None` when these are not in order.
pub(crate) fn decode_faces(v: &Value, mesh: &PolyMesh) -> Option<BTreeSet<FaceId>> {
    let rows = Vec::<[u64; 2]>::deserialize(v).ok()?;
    if rows.iter().any(|r| r[0] > r[1]) || rows.windows(2).any(|w| w[0][1] >= w[1][0]) {
        return None;
    }
    let within = |f: u64| {
        let i = rows.partition_point(|r| r[1] < f);
        rows.get(i).is_some_and(|r| r[0] <= f)
    };
    Some(mesh.faces().iter().map(|f| f.id).filter(|f| within(f.0)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faces_are_written_as_rows() {
        let faces: BTreeSet<FaceId> = [1, 2, 3, 7, 9, 10].map(FaceId).into();
        let v = encode_faces(&faces);
        assert_eq!(v, json!([[1, 3], [7, 7], [9, 10]]));
        let p = |x: u32| mesh_core::DVec3::new(f64::from(x % 4), f64::from(x / 4), 0.0);
        let points: Vec<_> = (0..20).map(p).collect();
        let quads: Vec<Vec<usize>> = (0..12).map(|i| i + i / 3).map(|i| vec![i, i + 1, i + 5, i + 4]).collect();
        let mesh = PolyMesh::from_polygons(&points, &quads).unwrap();
        assert_eq!(decode_faces(&v, &mesh), Some(faces));
        for bad in [json!([[3, 1]]), json!([[1, 2], [2, 3]]), json!([[1, 2, 3]]), json!("x"), json!([[-1, 2]])] {
            assert_eq!(decode_faces(&bad, &mesh), None, "{bad}");
        }
        assert_eq!(decode_faces(&json!([[5, u64::MAX]]), &mesh).unwrap().len(), 8);
    }
}
