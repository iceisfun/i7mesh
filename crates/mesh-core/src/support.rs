use serde::Serialize;

/// Whether a feature works in this build.
///
/// The crate that implements a feature is the one that reports it: `mesh_ops::support`,
/// `mesh_topology::support`, `mesh_store::support`, `mesh_view::support`. Command availability is
/// derived from these, so finishing an operation and flipping its entry to `Ready` enables the menu
/// item, the shelf button, the hotkey and the control command together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", content = "reason", rename_all = "snake_case")]
pub enum Support {
    Ready,
    /// Not implemented. The text is shown to the user as the reason the control is disabled.
    Planned(&'static str),
}

impl Support {
    pub const fn is_ready(self) -> bool {
        matches!(self, Support::Ready)
    }

    pub const fn reason(self) -> Option<&'static str> {
        match self {
            Support::Ready => None,
            Support::Planned(why) => Some(why),
        }
    }

    /// `Ready` only when both are; otherwise the first missing reason.
    pub const fn and(self, other: Support) -> Support {
        match self {
            Support::Ready => other,
            missing => missing,
        }
    }
}
