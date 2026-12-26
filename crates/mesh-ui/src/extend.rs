//! A double click in a pane takes everything connected to what was clicked: the loop of an edge, the
//! shell of a face or vertex.
//!
//! With Shift the click before it says where to start. If both components are on one loop, ring or row
//! of faces, the part between them is taken; two neighbours only give the direction and all of it is
//! taken. Ctrl takes the same things away again.
//!
//! The first of the two clicks has already toggled the component when the second one comes, so with Shift
//! a second component that was picked before looks like one to drop. It is not: see [`shift_takes`].

use crate::{PaneId, Shell};
use egui::{Modifiers, Pos2};
use mesh_core::ComponentId;
use mesh_scene::{CommandOutcome, SelectOp, Selection, SelectionItem};
use mesh_topology::{PolyMesh, Span, TopoError, edge_loop, rim, row_between, shell_faces, vertices_of};
use std::collections::HashSet;

/// The component under the last click in a pane, for the double click it may become.
#[derive(Clone, Copy)]
pub(crate) struct Click {
    pub item: SelectionItem,
    pane: PaneId,
    at: Pos2,
    /// Where a row to this component would start.
    pub from: Option<Start>,
}

impl Click {
    /// This click was the first of the two that end here.
    pub fn began(&self, pane: PaneId, at: Pos2) -> bool {
        // As far apart as egui lets the clicks of a double click be.
        self.pane == pane && self.at.distance(at) <= 6.0
    }
}

/// A component that was clicked alone.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Start {
    item: SelectionItem,
    /// The click picked it rather than dropping it.
    picked: bool,
}

/// The last component clicked, for as long as nothing else changes the selection.
pub(crate) struct Anchor {
    start: Start,
    /// Where a row to `start` itself would begin, for a click on the same component again.
    before: Option<Start>,
    selection: Selection,
}

impl Shell {
    /// A click has found `item`, and what it does to the selection is still to come.
    pub(crate) fn note_click(&self, item: SelectionItem, pane: PaneId, at: Pos2) -> Option<Click> {
        item.component?;
        let sel = self.engine().selection();
        let anchor = self.anchor.as_ref().filter(|a| a.selection == *sel);
        let clicked = anchor.and_then(|a| if a.start.item == item { a.before } else { Some(a.start) });
        // Picked in another way, by a command or a marquee.
        let only = || match sel.components() {
            [(node, c)] => Some(Start { item: SelectionItem::component(*node, *c), picked: true }),
            _ => None,
        };
        let from = clicked.or_else(only).filter(|s| s.item.node == item.node && s.item != item);
        Some(Click { item, pane, at, from })
    }

    /// The next row can start at `item`. `before` is where one to `item` started.
    pub(crate) fn set_anchor(&mut self, item: SelectionItem, before: Option<Start>) {
        let selection = self.engine().selection().clone();
        let start = Start { item, picked: selection.contains(item) };
        self.anchor = item.component.map(|_| Anchor { start, before, selection });
    }

    /// After the first click of the two, which has already done what a click does.
    pub(crate) fn select_connected(&mut self, click: Click, m: Modifiers) {
        let item = click.item;
        let Some(clicked) = item.component else { return };
        let Some(mesh) = self.engine().document().mesh_of(item.node).cloned() else { return };
        self.anchor = None;
        let picked: HashSet<ComponentId> =
            self.engine().selection().components().iter().filter(|(n, _)| *n == item.node).map(|(_, c)| *c).collect();
        let start = |picks: bool| click.from.filter(|s| s.picked == picks).and_then(|s| s.item.component);
        let taken = match crate::viewport::op_of(m) {
            SelectOp::Toggle => shift_takes(&mesh, clicked, &picked, start(true), start(false)),
            op => {
                let from = if op == SelectOp::Replace { None } else { start(op == SelectOp::Add) };
                connected(&mesh, clicked, from).map(|found| (op, found))
            }
        };
        match taken {
            Ok((op, found)) => {
                let nothing_new = op == SelectOp::Add
                    && found.items.len() > 1
                    && found.items.iter().all(|c| *c == clicked || picked.contains(c));
                let of = |c: &ComponentId| SelectionItem::component(item.node, *c);
                self.select(&found.items.iter().map(of).collect::<Vec<_>>(), op);
                // Rows can be joined end to end. After a whole loop of edges the next double click
                // means another loop, even though the two may lie on one ring.
                if found.goes_on {
                    self.set_anchor(item, click.from);
                }
                let all_there = nothing_new.then_some("All of this is selected already. Ctrl + double click takes it away");
                if let Some(why) = found.note.or(all_there) {
                    self.report(&Ok(CommandOutcome::unchanged(why)));
                }
            }
            Err(e) => self.warn(e.to_string()),
        }
    }
}

struct Found {
    items: Vec<ComponentId>,
    goes_on: bool,
    /// Why it is less than one might expect.
    note: Option<&'static str>,
}

/// What Shift + double click does. The click before it has toggled `clicked`, and `picked` is what is
/// selected now. `on` or `off` is the start of a row, by whether its own click picked or dropped it.
///
/// A loop or shell that was selected as a whole is taken away; otherwise things are added. In
/// particular a second component that was already picked still gives the row from the first one, and
/// other picks stay as they are.
fn shift_takes(
    mesh: &PolyMesh,
    clicked: ComponentId,
    picked: &HashSet<ComponentId>,
    on: Option<ComponentId>,
    off: Option<ComponentId>,
) -> Result<(SelectOp, Found), TopoError> {
    if picked.contains(&clicked) {
        return Ok((SelectOp::Add, connected(mesh, clicked, on)?));
    }
    if off.is_some() {
        return Ok((SelectOp::Remove, connected(mesh, clicked, off)?));
    }
    let all = connected(mesh, clicked, None)?;
    let was_whole = all.items.iter().all(|c| *c == clicked || picked.contains(c));
    let Some(on) = on else { return Ok((if was_whole { SelectOp::Remove } else { SelectOp::Add }, all)) };
    // An edge that is a loop of its own, or a loop with the start in it, says nothing about dropping.
    if was_whole && all.items.len() > 1 && !all.items.contains(&on) {
        return Ok((SelectOp::Remove, all));
    }
    Ok((SelectOp::Add, connected(mesh, clicked, Some(on))?))
}

fn connected(mesh: &PolyMesh, clicked: ComponentId, from: Option<ComponentId>) -> Result<Found, TopoError> {
    if let Some(from) = from {
        if let Some(Span { items, whole }) = row_between(mesh, from, clicked)? {
            let note = match clicked {
                ComponentId::Face(_) if items.len() == 2 && whole => {
                    Some("These two faces are the whole row: it goes on through four-sided faces only")
                }
                ComponentId::Vertex(_) if items.len() == 2 && whole => Some(SINGLE_EDGE),
                _ => None,
            };
            return Ok(Found { items, goes_on: !whole || !matches!(clicked, ComponentId::Edge(_)), note });
        }
        let found = |note| Ok(Found { items: vec![clicked], goes_on: true, note: Some(note) });
        match (from, clicked) {
            (ComponentId::Face(a), ComponentId::Face(b)) if shell_faces(mesh, a)?.contains(&b) => {
                return found("The two faces are not in one row of four-sided faces, so there is nothing between them");
            }
            (ComponentId::Vertex(_), ComponentId::Vertex(_)) if shell_of(mesh, from)?.contains(&clicked) => {
                return found("The two vertices are not on one loop, so there is nothing between them");
            }
            _ => {}
        }
    }
    let mut note = None;
    let items = match clicked {
        ComponentId::Edge(e) => {
            let edges = edge_loop(mesh, e)?;
            note = (edges.len() == 1).then(|| if rim(mesh, e).is_ok() { SINGLE_EDGE_OF_RIM } else { SINGLE_EDGE });
            edges.into_iter().map(ComponentId::Edge).collect()
        }
        _ => shell_of(mesh, clicked)?,
    };
    Ok(Found { items, goes_on: false, note })
}

const SINGLE_EDGE: &str = "This edge is a loop of its own: a loop goes on only where four edges meet in a vertex";

const SINGLE_EDGE_OF_RIM: &str = "A loop goes on only where four edges meet in a vertex. Select > Rim takes all of this rim";

/// All faces or vertices connected with this one.
fn shell_of(mesh: &PolyMesh, c: ComponentId) -> Result<Vec<ComponentId>, TopoError> {
    Ok(match c {
        ComponentId::Face(f) => shell_faces(mesh, f)?.into_iter().map(ComponentId::Face).collect(),
        ComponentId::Vertex(v) => {
            let Some(f) = mesh.adjacency().vertex_faces(v).first().copied() else { return Ok(vec![c]) };
            let faces = shell_faces(mesh, f)?;
            vertices_of(mesh, faces.into_iter().map(ComponentId::Face)).into_iter().map(ComponentId::Vertex).collect()
        }
        ComponentId::Edge(_) => vec![c],
    })
}
