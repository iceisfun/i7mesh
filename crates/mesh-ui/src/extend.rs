//! A double click in a pane takes everything connected to what was clicked: the loop of an edge, the
//! shell of a face or vertex. Shift + double click on an edge across the quads from the only edge
//! selected takes the ring between them.

use crate::Shell;
use egui::Modifiers;
use mesh_core::ComponentId;
use mesh_scene::{SelectOp, SelectionItem};
use mesh_topology::{PolyMesh, TopoError, edge_loop, edge_ring, shell_faces, vertices_of};

impl Shell {
    /// After the first click of the two, which has already been selected in the plain way.
    pub(crate) fn select_connected(&mut self, item: SelectionItem, m: Modifiers) {
        let Some(clicked) = item.component else { return };
        let Some(mesh) = self.engine().document().mesh_of(item.node).cloned() else { return };
        let sel = self.engine().selection();
        // Shift has toggled the clicked one: its new state holds for all of them.
        let op = match crate::viewport::op_of(m) {
            SelectOp::Toggle if sel.contains(item) => SelectOp::Add,
            SelectOp::Toggle => SelectOp::Remove,
            op => op,
        };
        let edges: Vec<_> = sel.components().iter().filter(|(n, _)| *n == item.node).map(|(_, c)| *c).collect();
        let from = match edges[..] {
            [a, b] if m.shift && op == SelectOp::Add && b == clicked => Some(a),
            _ => None,
        };
        match connected(&mesh, clicked, from) {
            Ok(all) => {
                let items: Vec<_> = all.into_iter().map(|c| SelectionItem { node: item.node, component: Some(c) }).collect();
                self.select(&items, op);
            }
            Err(e) => self.warn(e.to_string()),
        }
    }
}

fn connected(mesh: &PolyMesh, clicked: ComponentId, from: Option<ComponentId>) -> Result<Vec<ComponentId>, TopoError> {
    Ok(match clicked {
        ComponentId::Edge(e) => {
            if let Some(ComponentId::Edge(first)) = from {
                let ring = edge_ring(mesh, first)?;
                if ring.contains(&e) {
                    return Ok(ring.into_iter().map(ComponentId::Edge).collect());
                }
            }
            edge_loop(mesh, e)?.into_iter().map(ComponentId::Edge).collect()
        }
        ComponentId::Face(f) => shell_faces(mesh, f)?.into_iter().map(ComponentId::Face).collect(),
        ComponentId::Vertex(v) => {
            let Some(f) = mesh.adjacency().vertex_faces(v).first().copied() else { return Ok(vec![clicked]) };
            let faces = shell_faces(mesh, f)?;
            vertices_of(mesh, faces.into_iter().map(ComponentId::Face)).into_iter().map(ComponentId::Vertex).collect()
        }
    })
}
