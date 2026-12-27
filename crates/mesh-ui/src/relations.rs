//! Which objects are the targets and cutters of live booleans, for the outliner, the channel box and the protocol.

use mesh_core::NodeId;
use mesh_ops::BooleanKind;
use mesh_scene::{Cut, Document, LiveState};
use std::collections::HashMap;

pub(crate) const KINDS: [BooleanKind; 3] = [BooleanKind::Union, BooleanKind::Difference, BooleanKind::Intersection];

/// As parameters and the protocol name it.
pub(crate) fn kind_id(kind: BooleanKind) -> &'static str {
    match kind {
        BooleanKind::Union => "union",
        BooleanKind::Difference => "difference",
        BooleanKind::Intersection => "intersection",
    }
}

pub(crate) fn name(doc: &Document, n: NodeId) -> &str {
    doc.node(n).map_or("", |n| n.name.as_str())
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Target {
    pub state: LiveState,
    pub cutters: Vec<Cut>,
}

impl Target {
    pub fn state_id(&self) -> &'static str {
        match self.state {
            LiveState::Current => "current",
            LiveState::Working => "working",
            LiveState::Failed(_) => "failed",
        }
    }

    pub fn reason(&self) -> Option<&str> {
        if let LiveState::Failed(why) = &self.state { Some(why) } else { None }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Relations {
    pub targets: HashMap<NodeId, Target>,
    /// What a cutter cuts, and how.
    pub cuts: HashMap<NodeId, Vec<Cut>>,
}

impl Relations {
    /// In words, for a tooltip.
    pub fn target_text(&self, doc: &Document, n: NodeId) -> Option<String> {
        let t = self.targets.get(&n)?;
        let names: Vec<&str> = t.cutters.iter().take(4).map(|c| name(doc, c.node)).collect();
        let more = if t.cutters.len() > 4 { format!(" and {} more", t.cutters.len() - 4) } else { String::new() };
        let text = format!("Live boolean with {}{more}", names.join(", "));
        Some(match &t.state {
            LiveState::Current => text,
            LiveState::Working => format!("{text}. Being computed; this is the last result"),
            LiveState::Failed(why) => format!("{text}. This is the last result: {why}"),
        })
    }

    pub fn cutter_text(&self, doc: &Document, n: NodeId) -> Option<String> {
        let list: Vec<_> = self.cuts.get(&n)?.iter().map(|c| format!("{} ({})", name(doc, c.node), kind_id(c.kind))).collect();
        Some(format!("Cutter of {}", list.join(", ")))
    }

    pub fn of(doc: &Document) -> Self {
        let mut out = Relations::default();
        for r in doc.live_report() {
            let Some(l) = doc.live_of(r.target) else { continue };
            for c in &l.steps {
                out.cuts.entry(c.node).or_default().push(Cut { node: r.target, kind: c.kind });
            }
            out.targets.insert(r.target, Target { state: r.state, cutters: l.steps.clone() });
        }
        out
    }
}
