//! Rows: edges along a loop or across a ring, vertices along a loop, faces along a strip of quads.
//! Two components of one row say which row is meant, and which part of it.

use crate::{PolyMesh, TopoError, edge_path, ring_quads};
use mesh_core::{ComponentId, ComponentKind, EdgeId, FaceId, VertexId};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;

struct Row {
    items: Vec<ComponentId>,
    /// The last item is followed by the first.
    closed: bool,
    /// What belongs to the row. A strip of quads can end at larger or smaller faces: they are in
    /// `items`, so that a row can be asked for from there, but not in it.
    own: Range<usize>,
}

impl Row {
    fn new(items: Vec<ComponentId>, closed: bool) -> Self {
        let own = 0..items.len();
        Row { items, closed, own }
    }

    /// Edges along the loop of an edge.
    fn along(mesh: &PolyMesh, seed: EdgeId) -> Result<Self, TopoError> {
        let path = edge_path(mesh, seed)?;
        Ok(Self::new(path.ids().into_iter().map(ComponentId::Edge).collect(), path.closed))
    }

    /// Edges across the ring of an edge.
    fn across(mesh: &PolyMesh, seed: EdgeId) -> Result<Self, TopoError> {
        let ring = ring_quads(mesh, seed)?;
        Ok(Self::new(ring.edges.into_iter().map(|e| ComponentId::Edge(e.0)).collect(), ring.closed))
    }

    /// Vertices along the loop of an edge.
    fn vertices(mesh: &PolyMesh, seed: EdgeId) -> Result<Self, TopoError> {
        let path = edge_path(mesh, seed)?;
        Ok(Self::new(path.vertices().into_iter().map(ComponentId::Vertex).collect(), path.closed))
    }

    /// Faces between the edges of the ring of an edge.
    fn faces(mesh: &PolyMesh, seed: EdgeId) -> Result<Self, TopoError> {
        let ring = ring_quads(mesh, seed)?;
        let own: HashSet<FaceId> = ring.faces.iter().copied().collect();
        // The face beyond an end of the strip.
        let adj = mesh.adjacency();
        let mut met = own.clone();
        let mut beyond = |edge: Option<&(EdgeId, [VertexId; 2])>| -> Option<FaceId> {
            let uses = adj.edge_uses(edge.filter(|_| !ring.closed)?.0);
            uses.iter().map(|u| u.face).find(|f| uses.len() == 2 && met.insert(*f))
        };
        let (before, after) = (beyond(ring.edges.first()), beyond(ring.edges.last()));
        let start = usize::from(before.is_some());
        let range = start..start + ring.faces.len();
        let items = before.into_iter().chain(ring.faces).chain(after).map(ComponentId::Face).collect();
        Ok(Row { items, closed: ring.closed, own: range })
    }

    fn whole(&self) -> &[ComponentId] {
        &self.items[self.own.clone()]
    }

    /// The items from `a` to `b` the shorter way, both included.
    fn between(&self, a: ComponentId, b: ComponentId) -> Option<Vec<ComponentId>> {
        let n = self.items.len();
        let at = |c| self.items.iter().enumerate().filter(move |(_, x)| **x == c).map(|(i, _)| i);
        let mut best: Option<(usize, usize, bool)> = None;
        for (i, j) in at(a).flat_map(|i| at(b).map(move |j| (i, j))) {
            let (ahead, back) =
                if self.closed { (Some((j + n - i) % n), Some((i + n - j) % n)) } else { (j.checked_sub(i), i.checked_sub(j)) };
            for (steps, forward) in [(ahead, true), (back, false)] {
                if let Some(steps) = steps.filter(|s| best.is_none_or(|(least, ..)| *s < least)) {
                    best = Some((steps, i, forward));
                }
            }
        }
        let (steps, i, forward) = best?;
        Some((0..=steps).map(|k| self.items[if forward { i + k } else { i + n - k } % n]).collect())
    }

    /// The places before and after place `i` that belong to the row.
    fn beside(&self, i: usize) -> [Option<usize>; 2] {
        let n = self.items.len();
        let around = if self.closed { [Some((i + n - 1) % n), Some((i + 1) % n)] } else { [i.checked_sub(1), Some(i + 1)] };
        around.map(|j| j.filter(|j| self.own.contains(j) && *j != i))
    }
}

/// What two components of one row ask for.
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    /// Without repeats; a part begins at the first component and ends at the second.
    pub items: Vec<ComponentId>,
    /// The two are neighbours: they give the direction and the span is the whole row. Otherwise it is
    /// the part between them, the shorter way around if there are two.
    pub whole: bool,
}

/// The row through two components of the same kind. Edges can be on one loop or on one ring,
/// vertices on one loop and faces in one strip of quads; of several the one that joins them in the
/// fewest steps counts. `None` when they have no row in common.
pub fn row_between(mesh: &PolyMesh, from: ComponentId, to: ComponentId) -> Result<Option<Span>, TopoError> {
    mesh.require([from, to])?;
    let rows: Vec<Row> = match (from, to) {
        _ if from == to => return Ok(None),
        (ComponentId::Edge(e), ComponentId::Edge(_)) => vec![Row::along(mesh, e)?, Row::across(mesh, e)?],
        (ComponentId::Vertex(v), ComponentId::Vertex(_)) => {
            mesh.adjacency().vertex_edges(v).iter().map(|e| Row::vertices(mesh, *e)).collect::<Result<_, _>>()?
        }
        (ComponentId::Face(f), ComponentId::Face(_)) => {
            let edges: BTreeSet<EdgeId> = mesh.face(f).into_iter().flat_map(|f| f.corners()).map(|c| c.edge).collect();
            edges.into_iter().map(|e| Row::faces(mesh, e)).collect::<Result<_, _>>()?
        }
        _ => return Err(TopoError::NoResult("A row has components of one kind".into())),
    };
    let found = rows.iter().filter_map(|r| Some((r, r.between(from, to)?)));
    let Some((row, part)) = found.min_by_key(|(_, part)| part.len()) else { return Ok(None) };
    let whole = part.len() == 2;
    // The two may be beyond the ends of a strip.
    let all = if whole { [from].iter().chain(row.whole()).chain(&[to]).copied().collect() } else { part };
    let mut seen = HashSet::new();
    Ok(Some(Span { items: all.into_iter().filter(|c| seen.insert(*c)).collect(), whole }))
}

/// The faces between the edges of the rings through `seeds`, each once.
pub fn face_loops(mesh: &PolyMesh, seeds: &[EdgeId]) -> Result<Vec<FaceId>, TopoError> {
    let (mut done, mut seen, mut out) = (HashSet::new(), HashSet::new(), Vec::new());
    for seed in seeds {
        if !done.contains(seed) {
            let ring = ring_quads(mesh, *seed)?;
            done.extend(ring.edges.iter().map(|e| e.0));
            out.extend(ring.faces.into_iter().filter(|f| seen.insert(*f)));
        }
    }
    Ok(out)
}

/// The vertices of the loops through `seeds`, each once.
pub fn vertex_loops(mesh: &PolyMesh, seeds: &[EdgeId]) -> Result<Vec<VertexId>, TopoError> {
    let (mut done, mut seen, mut out) = (HashSet::new(), HashSet::new(), Vec::new());
    for seed in seeds {
        if !done.contains(seed) {
            let path = edge_path(mesh, *seed)?;
            done.extend(path.ids());
            out.extend(path.vertices().into_iter().filter(|v| seen.insert(*v)));
        }
    }
    Ok(out)
}

/// The rows a selection stands for. For edges these are their loops; faces and vertices are in more
/// than one row each.
fn rows_of(mesh: &PolyMesh, set: &[ComponentId]) -> Result<Vec<Row>, TopoError> {
    let mut done: HashSet<(ComponentKind, EdgeId)> = HashSet::new();
    let mut rows = Vec::new();
    for c in set {
        match *c {
            ComponentId::Edge(e) => {
                if done.insert((c.kind(), e)) {
                    let row = Row::along(mesh, e)?;
                    done.extend(row.items.iter().map(|i| (c.kind(), EdgeId(i.raw()))));
                    rows.push(row);
                }
            }
            ComponentId::Vertex(v) => {
                for e in mesh.adjacency().vertex_edges(v) {
                    if done.insert((c.kind(), *e)) {
                        done.extend(edge_path(mesh, *e)?.ids().into_iter().map(|e| (c.kind(), e)));
                        rows.push(Row::vertices(mesh, *e)?);
                    }
                }
            }
            ComponentId::Face(f) => {
                for corner in mesh.face(f).into_iter().flat_map(|f| f.corners()) {
                    if done.insert((c.kind(), corner.edge)) {
                        done.extend(ring_quads(mesh, corner.edge)?.edges.into_iter().map(|e| (c.kind(), e.0)));
                        rows.push(Row::faces(mesh, corner.edge)?);
                    }
                }
            }
        }
    }
    Ok(rows)
}

/// A row and places in it.
type Marked = (Row, Vec<usize>);

/// The places in each row that hold selected components with a direction, and those components. An edge
/// has the direction of its loop. Faces and vertices need a selected neighbour to have one.
fn directed(mesh: &PolyMesh, set: &[ComponentId]) -> Result<(Vec<Marked>, HashSet<ComponentId>), TopoError> {
    let all: HashSet<ComponentId> = set.iter().copied().collect();
    let mut found = Vec::new();
    let mut with = HashSet::new();
    for row in rows_of(mesh, set)? {
        let places: Vec<usize> = (row.own.clone())
            .filter(|i| all.contains(&row.items[*i]))
            .filter(|i| {
                let next_to = || row.beside(*i).into_iter().flatten().any(|j| all.contains(&row.items[j]));
                row.items[*i].kind() == ComponentKind::Edge || next_to()
            })
            .collect();
        with.extend(places.iter().map(|i| row.items[*i]));
        found.push((row, places));
    }
    Ok((found, with))
}

const NO_DIRECTION: &str = "Select two neighbours of one row, to say which way it goes";

/// Adds the next component at both ends of every selected part of a row. Edges grow along their
/// loops. The old elements come first, in their order.
pub fn grow_row(mesh: &PolyMesh, set: &[ComponentId]) -> Result<Vec<ComponentId>, TopoError> {
    mesh.require(set.iter().copied())?;
    let (mut rows, with) = directed(mesh, set)?;
    // Without a neighbour, another selected one farther along the row gives the direction as well.
    let all: HashSet<ComponentId> = set.iter().copied().collect();
    let alone: HashSet<ComponentId> = all.difference(&with).copied().collect();
    for (row, places) in &mut rows {
        let selected: Vec<usize> = row.own.clone().filter(|i| all.contains(&row.items[*i])).collect();
        if !alone.is_empty() && selected.len() > 1 {
            places.extend(selected.into_iter().filter(|i| alone.contains(&row.items[*i])));
        }
    }
    if rows.iter().all(|(_, places)| places.is_empty()) {
        return Err(TopoError::NoResult(NO_DIRECTION.into()));
    }
    let new = rows.iter().flat_map(|(row, places)| places.iter().flat_map(|i| row.beside(*i)).flatten().map(|i| row.items[i]));
    let mut seen = HashSet::new();
    Ok(set.iter().copied().chain(new).filter(|c| seen.insert(*c)).collect())
}

/// Removes the components at both ends of every selected part of a row. A closed row that is
/// selected all around has no ends and stays.
pub fn shrink_row(mesh: &PolyMesh, set: &[ComponentId]) -> Result<Vec<ComponentId>, TopoError> {
    mesh.require(set.iter().copied())?;
    let all: HashSet<ComponentId> = set.iter().copied().collect();
    let (rows, with) = directed(mesh, set)?;
    if with.is_empty() {
        return Err(TopoError::NoResult(NO_DIRECTION.into()));
    }
    let mut ends = HashSet::new();
    for (row, places) in &rows {
        let inside = |i: usize| row.beside(i).iter().all(|j| j.is_some_and(|j| all.contains(&row.items[j])));
        ends.extend(places.iter().filter(|i| !inside(**i)).map(|i| row.items[*i]));
    }
    let mut seen = HashSet::new();
    Ok(set.iter().copied().filter(|c| seen.insert(*c) && !ends.contains(c)).collect())
}

/// The edges that say which way the rows of a selection go: those between two selected neighbours, or
/// all of them when no two are neighbours. Selected edges stand for themselves.
pub fn row_seeds(mesh: &PolyMesh, set: &[ComponentId]) -> Result<Vec<EdgeId>, TopoError> {
    mesh.require(set.iter().copied())?;
    let mut touched: HashMap<EdgeId, usize> = HashMap::new();
    let mut order = Vec::new();
    let mut touch = |e: EdgeId| {
        let n = touched.entry(e).or_default();
        *n += 1;
        if *n == 1 {
            order.push(e);
        }
    };
    let mut edges = Vec::new();
    for c in set.iter().copied().collect::<BTreeSet<_>>() {
        match c {
            ComponentId::Edge(e) => edges.push(e),
            ComponentId::Vertex(v) => mesh.adjacency().vertex_edges(v).iter().copied().for_each(&mut touch),
            ComponentId::Face(f) => mesh.face(f).into_iter().flat_map(|f| f.corners()).for_each(|c| touch(c.edge)),
        }
    }
    let shared: Vec<EdgeId> = order.iter().copied().filter(|e| touched[e] > 1).collect();
    edges.extend(if shared.is_empty() { order } else { shared });
    Ok(edges)
}
