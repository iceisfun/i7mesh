//! Cameras, the viewport renderer, picking and manipulator geometry.
//!
//! Draws into textures and knows nothing about egui widgets or windows, so tests render offscreen
//! with the same code. wgpu is always the re-export of `egui-wgpu`: [`wgpu`].
//!
//! Screen positions are logical points from the top-left corner of the pane, y down. World values
//! stay `f64`; the camera origin is subtracted before anything becomes `f32`.
//!
//! What a pane does with it:
//!
//! - Hover and click: [`pick_at`] with a [`PickFilter`]. Set `wireframe` when the pane shows no
//!   surfaces, `cull_backfaces` when it filters them, `through` for Select Through. Marquee:
//!   [`pick_rect`] with the same filter.
//! - Manipulator: [`Gizmo::hit_test`], [`Gizmo::begin_drag`], then [`Drag::update`] for every move.
//!   Draw [`Drag::guide`] and [`Gizmo::geometry`] as the overlay.
//! - Snapping: steps and grid are plain numbers in [`SnapSettings`]. For vertices and edges call
//!   [`snap_at`] with the committed document and selection for every move, put
//!   [`SnapHit::world`] into [`SnapSettings::to_point`] and draw [`SnapHit::marker`].

mod camera;
mod display;
mod gizmo;
mod index;
mod marks;
mod normals;
mod overlay;
mod pick;
mod region;
mod render;
mod snap;
mod target;
mod text;
mod upload;

pub use camera::{Camera, Projected, Projection, View, ViewPreset};
pub use display::{DisplaySettings, GridSettings, Palette, Shading, SmoothPreview};
pub use egui_wgpu::wgpu;
pub use gizmo::{Drag, Gizmo, GizmoDelta, GizmoError, GizmoKind, Handle, SnapSettings};
pub use overlay::OverlayPrim;
pub use pick::{Hit, PickFilter, pick_at};
pub use region::{PickError, pick_rect};
pub use render::{FrameInput, RenderStats, ViewportRenderer};
pub use snap::{SnapHit, SnapKind, snap_at};
pub use target::{ReadbackError, ViewTarget, read_rgba};

use mesh_core::Support;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Feature {
    Gizmo(GizmoKind),
    /// Marquee selection.
    RegionPick,
    Xray,
    BackfaceCull,
    SmoothShading,
    Textures,
    SmoothPreview,
    GridLabels,
    AdaptiveGrid,
    /// `snap_at`, and grid, point and step snapping in `Drag::update`.
    Snapping,
}

/// What works in this build. Flip an entry when it is done and tested; tools and menus follow.
pub const fn support(feature: Feature) -> Support {
    use Support::{Planned, Ready};
    match feature {
        Feature::Gizmo(_) | Feature::RegionPick | Feature::Xray | Feature::BackfaceCull | Feature::SmoothShading => Ready,
        Feature::GridLabels | Feature::Snapping => Ready,
        Feature::Textures => Planned("Textured display is not implemented yet"),
        // Drawn here, computed there.
        Feature::SmoothPreview => mesh_ops::support(mesh_ops::Op::Subdivide),
        Feature::AdaptiveGrid => Planned("The adaptive grid is not implemented yet"),
    }
}
