//! What an edit will need in memory, found before it starts. A program that gets no memory ends at once and
//! takes the work with it, so an edit that would not fit is refused with the numbers instead.

use crate::{CommandError, DocState, Document, Inputs, Params};
use mesh_core::memory::{Memory, text};
use mesh_core::{ComponentId, NodeId};
use mesh_ops::{FACE_BYTES as FACE, subdivided_faces};
use mesh_topology::PolyMesh;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// An object without its mesh, in the document, the outliner and the undo history.
const OBJECT: u64 = 4096;
/// Less than this is not worth asking the system.
const SMALL: u64 = 64 << 20;

struct Need {
    bytes: u64,
    /// For the message: "about 25 million faces".
    faces: Option<u64>,
}

/// Refuses the command when it would need more than there is. An estimate that is unknown lets it run.
pub(crate) fn check(id: &str, p: &Params, s: &DocState, memory: fn() -> Option<Memory>) -> Result<(), CommandError> {
    let advice = match id {
        "mesh.smooth" => "Use fewer levels, or smooth fewer objects at a time",
        _ => ADVICE,
    };
    check_need(&need(id, p, s), &s.doc, advice, memory)
}

/// The same for a boolean, right before it starts. The kernel works on triangles, with the last result and the next
/// at the same time.
pub(crate) fn check_solve(i: &Inputs, doc: &Document, memory: fn() -> Option<Memory>) -> Result<(), CommandError> {
    check_need(&Need { bytes: i.faces() as u64 * 3 * FACE, faces: None }, doc, ADVICE, memory)
}

const ADVICE: &str = "Work on less at a time, or close other programs";

fn check_need(need: &Need, doc: &Document, advice: &str, memory: fn() -> Option<Memory>) -> Result<(), CommandError> {
    if need.bytes < SMALL {
        return Ok(());
    }
    // Whatever happens, the scene can still be saved.
    let left = memory().map(|m| m.to_spend().saturating_sub(doc.bytes_to_save()));
    let Some(left) = left.filter(|left| need.bytes > *left) else { return Ok(()) };
    let what = need.faces.map_or(String::new(), |n| format!("would make about {} faces and ", count(n)));
    let what = if what.is_empty() { "would need".to_owned() } else { format!("{what}need") };
    Err(CommandError::TooMuch(format!(
        "This {what} about {} of memory, but only {} can be used now. Nothing was changed. {advice}",
        text(need.bytes),
        text(left)
    )))
}

/// `850000`, `25 million`.
fn count(n: u64) -> String {
    if n < 1_000_000 { n.to_string() } else { format!("{:.1} million", n as f64 / 1e6).replace(".0 ", " ") }
}

/// The meshes that the command works on, each once however many objects share it, with the components
/// picked in it.
fn worked_on(s: &DocState) -> Vec<(Arc<PolyMesh>, Vec<ComponentId>)> {
    let mut at: HashMap<*const PolyMesh, usize> = HashMap::new();
    let mut out: Vec<(Arc<PolyMesh>, Vec<ComponentId>)> = Vec::new();
    let mut picked: HashMap<NodeId, Vec<ComponentId>> = s.selection.by_node().into_iter().collect();
    for n in s.selection.objects() {
        let Some(mesh) = s.doc.mesh_of(*n) else { continue };
        let comps = picked.remove(n).unwrap_or_default();
        let i = *at.entry(Arc::as_ptr(mesh)).or_insert_with(|| {
            out.push((mesh.clone(), Vec::new()));
            out.len() - 1
        });
        // The same mesh with other components picked becomes another mesh.
        if out[i].1.is_empty() {
            out[i].1 = comps;
        } else if out[i].1 != comps {
            out.push((mesh.clone(), comps));
        }
    }
    out
}

fn need(id: &str, p: &Params, s: &DocState) -> Need {
    let of_faces = |n: u64| Need { bytes: n.saturating_mul(FACE), faces: Some(n) };
    let int = |name: &str| p.get(name).and_then(serde_json::Value::as_u64);
    if id.starts_with("create.") {
        if let Some(n) = int("subdivisions") {
            return of_faces(20 << (2 * n.min(20)));
        }
        let names = ["segments", "rings", "sides", "sub_width", "sub_height", "sub_depth", "cap_rings"];
        let mut along: Vec<u64> = names.iter().filter_map(|n| int(n)).collect();
        along.sort_unstable_by(|a, b| b.cmp(a));
        let [a, b] = [0, 1].map(|i| along.get(i).copied().unwrap_or(1));
        return of_faces(a * b * if id == "create.box" { 6 } else { 2 });
    }
    if id.starts_with("edit.duplicate") {
        let nodes: usize = s.selection.top_objects(&s.doc).into_iter().map(|n| s.doc.subtree(n).len()).sum();
        return Need { bytes: nodes as u64 * int("copies").unwrap_or(1) * OBJECT, faces: None };
    }
    let edits_mesh = id.starts_with("mesh.") || id.starts_with("edit_mesh.");
    let moves_parts = id.starts_with("transform.") && !s.selection.components().is_empty();
    if !(edits_mesh || moves_parts || matches!(id, "modify.freeze" | "modify.bake_in_place" | "edit.delete"))
        || id == "mesh.validate"
    {
        return Need { bytes: 0, faces: None };
    }
    let mut work = worked_on(s);
    match id {
        "mesh.smooth" => {
            of_faces(work.iter().map(|(m, _)| subdivided_faces(m, p.count("levels")) as u64).fold(0, u64::saturating_add))
        }
        "mesh.combine" => {
            // One mesh of all of them, also of those that share theirs.
            let all = s.selection.objects().iter().filter_map(|n| s.doc.mesh_of(*n));
            Need { bytes: all.map(|m| m.faces().len() as u64 * FACE).sum(), faces: None }
        }
        _ => {
            let parts = ["divisions", "segments", "count"].iter().filter_map(|n| int(n)).max().unwrap_or(1);
            let together = p.opt_flag("keep_together").unwrap_or(false);
            let mut bytes = 0u64;
            for (mesh, comps) in work.drain(..) {
                let new = match id {
                    "edit_mesh.insert_loop" => mesh.edges().len().min(comps.len().max(1) * mesh.faces().len()) as u64 / 2 * parts,
                    "edit_mesh.extrude" | "edit_mesh.inset" if together => comps.len() as u64 + rim(&mesh, &comps) * parts,
                    _ => comps.len() as u64 * 4 * parts,
                };
                // Moving vertices leaves everything else shared.
                let old = if moves_parts { mesh.vertices().len() as u64 * 400 } else { mesh.faces().len() as u64 * FACE };
                bytes = bytes.saturating_add(old).saturating_add(if moves_parts { 0 } else { new.saturating_mul(FACE) });
            }
            Need { bytes, faces: None }
        }
    }
}

/// The number of edges around the picked faces.
fn rim(mesh: &PolyMesh, faces: &[ComponentId]) -> u64 {
    let mut once = HashSet::new();
    for c in faces {
        let ComponentId::Face(f) = c else { continue };
        for corner in mesh.face(*f).into_iter().flat_map(|f| f.corners()) {
            if !once.insert(corner.edge) {
                once.remove(&corner.edge);
            }
        }
    }
    once.len() as u64
}
