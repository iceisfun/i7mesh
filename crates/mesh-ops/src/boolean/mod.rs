//! Union, difference and intersection of closed meshes.
//!
//! The kernel ([`kernel`]) works on triangles. Around it: checks with a reason that helps
//! ([`not_solid`]), alignment of planes that only rounding keeps apart ([`align`]), and the way back to
//! polygons with their ids, uvs and hard edges ([`rebuild`], [`partition`]).

mod align;
mod kernel;
mod partition;
mod rebuild;
mod shared;

use crate::work::refuse;
use crate::{Diagnostic, IdMap, OpError};
use align::Plane;
use kernel::{Engine, Failure, InsideOut, Solved, Soup};
use mesh_core::{ComponentId, DAffine3, DVec3, EdgeId};
use mesh_topology::PolyMesh;
use rebuild::{Side, rebuild};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BooleanKind {
    Union,
    /// The first without the second.
    Difference,
    Intersection,
}

#[derive(Clone, Debug)]
pub struct BooleanOutput {
    pub mesh: PolyMesh,
    /// What became of the components of `a` and of `b`.
    pub maps: [IdMap; 2],
    pub diagnostics: Vec<Diagnostic>,
}

/// Coordinates closer than this, times the size of both meshes together, are taken as equal. A tenth
/// of a nanometre on a part of 10 mm.
const TOLERANCE: f64 = 1e-8;

/// With more triangles than this in both meshes together, the exact engine would keep the interface waiting for
/// many seconds just to keep the edges of the first in a surface that both have.
const EXACT_LIMIT: usize = 20_000;

/// Why this mesh encloses no volume, if it does not: the text continues a sentence that begins with
/// the name of the mesh. Meshes that touch or cross themselves are fine.
pub fn not_solid(mesh: &PolyMesh) -> Option<Diagnostic> {
    let bad = |message: String, at: Vec<EdgeId>| Some(Diagnostic::warning(message, crate::work::at(&at)));
    if mesh.faces().is_empty() {
        return bad("has no faces".into(), Vec::new());
    }
    if let Some(f) = mesh.faces().iter().find(|f| f.loops.len() != 1) {
        return Some(Diagnostic::warning("has faces with inner loops, which are not supported", vec![f.id.into()]));
    }
    let adj = mesh.adjacency();
    let used = || mesh.edges().iter().map(|e| (e.id, adj.edge_uses(e.id)));
    let count = |n: usize| if n == 1 { "1 edge".to_owned() } else { format!("{n} edges") };
    let open: Vec<EdgeId> = used().filter(|(_, u)| u.len() == 1).map(|u| u.0).collect();
    if !open.is_empty() {
        let n = open.len();
        return bad(format!("is not closed: {} with a face on one side only. Mesh > Fill Holes closes gaps", count(n)), open);
    }
    let clash = |u: &&(EdgeId, &[mesh_topology::EdgeUse])| 2 * u.1.iter().filter(|u| u.forward).count() != u.1.len();
    let clashing: Vec<EdgeId> = used().filter(|u| clash(&u)).map(|u| u.0).collect();
    if !clashing.is_empty() {
        let n = clashing.len();
        return bad(format!("has no clear outside: the faces at {} disagree. Reverse the wrong ones", count(n)), clashing);
    }
    None
}

/// `a` op `b`, with `b_to_a` carrying the second operand into the space of the first, where the result
/// is. Both must be closed ([`not_solid`]). Works on what the meshes enclose: they may touch, share
/// faces, lie in one another, consist of several parts or run through themselves.
///
/// Ids: what is left of `a` keeps its ids. Of a face that was cut the largest piece keeps the id, and an
/// edge that was shortened is a new one. Everything else, all of `b` included, gets new ids in the order
/// of the faces it lies on, those of `a` first. The same input gives the same ids.
///
/// Every face lies in one source face and has its material and uvs; new edges are hard where the
/// surface turns by more than 30 degrees. Faces that end up in one plane stay separate.
pub fn boolean(a: &PolyMesh, b: &PolyMesh, b_to_a: &DAffine3, kind: BooleanKind) -> Result<BooleanOutput, OpError> {
    let size = b_to_a.matrix3.determinant();
    if !b_to_a.is_finite() || !size.is_finite() || size == 0.0 {
        return Err(OpError::bad("transform", "flattens a mesh or is not finite"));
    }
    for (mesh, name) in [(a, "The first mesh"), (b, "The second mesh")] {
        if let Some(d) = not_solid(mesh) {
            // Only components of the first can be shown: that is the mesh being edited.
            return refuse(format!("{name} {}", d.message), if name == "The first mesh" { d.at } else { Vec::new() });
        }
    }
    let mut moved = b.clone();
    moved.transform(b_to_a);

    let bounds = a.bounds().union(moved.bounds());
    let tolerance = TOLERANCE * bounds.size().length();
    let first = Side::new(a, 0);
    let second = Side::new(&moved, first.facets.len() as u32);
    // Turned the right way before anything looks at which way the faces of the operands face.
    let place = |s: &Side<'_>| s.mesh.vertices().iter().map(|v| v.position).collect::<Vec<_>>();
    let mut wrong = [InsideOut::default(), InsideOut::default()];
    for (i, side) in [&first, &second].into_iter().enumerate() {
        wrong[i] = kernel::inside_out(&soup(side, place(side), &HashSet::new()), i).map_err(|f| explain(&f))?;
    }
    let contacts = align::contacts(&planes(&first, &wrong[0].tags), &planes(&second, &wrong[1].tags), tolerance);
    let frame = contacts.frame;
    let back = frame.transpose();
    // About the middle, where numbers are small and rounding is least.
    let middle = if frame == mesh_core::DMat3::IDENTITY { DVec3::ZERO } else { bounds.center() };
    let turn = |s: &Side<'_>| -> Vec<DVec3> { place(s).into_iter().map(|p| back * (p - middle)).collect() };
    let (mut p, mut q) = (turn(&first), turn(&second));
    align::snap(&mut p, &mut q, tolerance);
    let soups = [soup(&first, p, &wrong[0].tags), soup(&second, q, &wrong[1].tags)];
    // Where the operands have a piece of surface in common that stays in the result, it is the first one's.
    let shared = match kind {
        BooleanKind::Union => contacts.flush,
        BooleanKind::Difference => contacts.back_to_back,
        BooleanKind::Intersection => false,
    };
    let (solved, intact) = solve([&first, &second], &soups, kind, shared, tolerance).map_err(|f| explain(&f))?;
    if solved.soup.triangles.is_empty() {
        let why = match kind {
            BooleanKind::Union => "The union encloses nothing",
            BooleanKind::Difference => "Nothing would be left: the first mesh lies inside what is cut away",
            BooleanKind::Intersection => "Nothing would be left: the meshes share no volume",
        };
        return refuse(why, Vec::new());
    }
    let place = |p: DVec3| if frame == mesh_core::DMat3::IDENTITY { p } else { frame * p + middle };
    let mut out = rebuild([&first, &second], &soups, &solved, tolerance, place)?;
    out.diagnostics.extend(remarks(&solved, wrong.map(|w| w.matters), &out, a, kind));
    if !intact {
        let text = "Where the meshes share a surface, the faces of the second mesh replace some of the first mesh";
        out.diagnostics.push(Diagnostic { warning: true, ..Diagnostic::note(text, Vec::<ComponentId>::new()) });
    }
    Ok(out)
}

/// Asks the kernel, one engine after the other, until the result can be trusted. With `shared` it also has to
/// have the faces of the first operand wherever both have the same surface; the flag says whether it does.
fn solve(
    sides: [&Side<'_>; 2],
    soups: &[Soup; 2],
    kind: BooleanKind,
    shared: bool,
    tolerance: f64,
) -> Result<(Solved, bool), Failure> {
    let engines: &[Engine] =
        if shared { &[Engine::Fast, Engine::FastMirrored, Engine::Exact] } else { &[Engine::Fast, Engine::Exact] };
    let large = soups.iter().map(|s| s.triangles.len()).sum::<usize>() > EXACT_LIMIT;
    let mut usable: Option<Solved> = None;
    let mut failed = Failure::Broken("wrong surface".into());
    for engine in engines {
        if *engine == Engine::Exact && large && usable.is_some() {
            return usable.map(|s| (s, false)).ok_or(failed);
        }
        match kernel::solve(&soups[0], &soups[1], kind, *engine) {
            // Seen about once in ten thousand tries with needle-thin faces.
            Ok(s) if !rebuild::is_faithful(sides, soups, &s.soup, tolerance) => {}
            Ok(mut s) => {
                if !shared || shared::give_back(&soups[0], sides[1].first_tag, &mut s.soup, tolerance) {
                    return Ok((s, true));
                }
                usable = Some(s);
            }
            Err(f @ Failure::Broken(_)) => failed = f,
            Err(f) => return usable.map(|s| (s, true)).ok_or(f),
        }
    }
    usable.map(|s| (s, true)).ok_or(failed)
}

fn planes(side: &Side<'_>, turned: &HashSet<u32>) -> Vec<Plane> {
    let at = |v| side.mesh.position(v).unwrap_or_default();
    (side.facets.iter().zip(side.first_tag..))
        .map(|(f, tag)| {
            let face = &side.mesh.faces()[f.face];
            let [a, b, c] = f.triangles[0].map(|i| at(face.outer()[i].vertex));
            let n = if f.whole { side.mesh.face_area_vector(face) } else { (b - a).cross(c - a) * 0.5 };
            let n = if turned.contains(&tag) { -n } else { n };
            Plane { normal: n.normalize_or_zero(), point: a, area: n.length(), along: (b - a).normalize_or_zero() }
        })
        .collect()
}

/// The triangles of an operand, with those of some facets turned over.
fn soup(side: &Side<'_>, positions: Vec<DVec3>, turned: &HashSet<u32>) -> Soup {
    let mut s = Soup { positions, ..Soup::default() };
    let index: HashMap<_, _> = side.mesh.vertices().iter().enumerate().map(|(i, v)| (v.id, i)).collect();
    for (f, tag) in side.facets.iter().zip(side.first_tag..) {
        let outer = side.mesh.faces()[f.face].outer();
        for t in &f.triangles {
            let [a, b, c] = t.map(|i| index[&outer[i].vertex]);
            s.triangles.push(if turned.contains(&tag) { [a, c, b] } else { [a, b, c] });
            s.tags.push(tag);
        }
    }
    s
}

fn explain(f: &Failure) -> OpError {
    let message = match f {
        Failure::NotClosed(0) => "The first mesh is not closed".to_owned(),
        Failure::NotClosed(_) => "The second mesh is not closed".to_owned(),
        Failure::TooSlow => "This takes too long: the meshes are too dense or cross themselves too often".to_owned(),
        Failure::Broken(why) => format!("The solid kernel cannot do this ({why}). Moving a mesh a little may help"),
    };
    OpError::Unsupported { message, at: Vec::new() }
}

fn remarks(solved: &Solved, turned: [bool; 2], out: &BooleanOutput, a: &PolyMesh, kind: BooleanKind) -> Vec<Diagnostic> {
    let mut notes = Vec::new();
    let mut say = |text: &str, warning: bool| {
        notes.push(Diagnostic { warning, ..Diagnostic::note(text, Vec::<ComponentId>::new()) });
    };
    for (i, name) in ["first", "second"].iter().enumerate() {
        if turned[i] {
            say(&format!("The {name} mesh was inside out and was taken as solid"), true);
        }
        if solved.crossed[i] {
            say(&format!("The {name} mesh runs through itself; the overlaps were joined"), false);
        }
    }
    let same = out.mesh.faces().iter().filter(|f| a.face(f.id) == Some(*f)).count();
    if same == a.faces().len() && !turned[0] {
        match kind {
            BooleanKind::Difference if same == out.mesh.faces().len() => {
                say("Nothing was cut away: the meshes do not overlap", true);
            }
            BooleanKind::Union if same < out.mesh.faces().len() => {
                say("The meshes share no volume; the result has separate parts", true);
            }
            BooleanKind::Union => say("Nothing was added: the second mesh lies inside the first mesh", true),
            _ => {}
        }
    }
    notes
}
