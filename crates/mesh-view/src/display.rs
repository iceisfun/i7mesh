use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shading {
    Wireframe,
    #[default]
    Solid,
    Textured,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmoothPreview {
    #[default]
    Off,
    CageAndSmooth,
    Smooth,
}

/// Per-pane appearance. The toggles are independent of each other.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DisplaySettings {
    pub shading: Shading,
    pub wire_overlay: bool,
    pub xray: bool,
    pub backface_cull: bool,
    pub smooth_preview: SmoothPreview,
    /// The grid lines of this pane; drawn only when the shared grid switch is on as well.
    pub show_grid: bool,
    /// The coloured lines through the origin and their names; also needs the shared grid switch and
    /// [`GridSettings::show_axes`]. Without them an ordinary grid line runs there.
    pub show_axis_lines: bool,
    pub show_statistics: bool,
    /// The small three-axis mark at the world origin.
    pub show_origin: bool,
    /// The axes in the corner of the pane.
    pub show_view_axes: bool,
}

impl Default for DisplaySettings {
    fn default() -> Self {
        DisplaySettings {
            shading: Shading::Solid,
            wire_overlay: false,
            xray: false,
            backface_cull: false,
            smooth_preview: SmoothPreview::Off,
            show_grid: true,
            show_axis_lines: true,
            show_statistics: false,
            show_origin: true,
            show_view_axes: true,
        }
    }
}

/// The grid shared by all panes. Lengths in metres.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GridSettings {
    pub visible: bool,
    /// Half-width from the origin.
    pub extent: f64,
    pub major_every: f64,
    /// Cells per major interval.
    pub subdivisions: u32,
    pub show_axes: bool,
    pub show_minor: bool,
    /// Distances from the origin at the major lines, in the display unit of the document.
    pub show_labels: bool,
}

impl Default for GridSettings {
    fn default() -> Self {
        GridSettings {
            visible: true,
            extent: 0.12,
            major_every: 0.01,
            subdivisions: 5,
            show_axes: true,
            show_minor: true,
            show_labels: false,
        }
    }
}

impl GridSettings {
    /// Lines beyond this many are not drawn, so a tiny spacing cannot stall a frame.
    pub const MAX_LINES: usize = 4000;

    /// Snap spacing that follows the subdivisions.
    pub fn minor_step(&self) -> f64 {
        self.major_every / f64::from(self.subdivisions.max(1))
    }
}

/// sRGB colours, straight alpha.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub background: [f32; 3],
    pub grid_minor: [f32; 4],
    pub grid_major: [f32; 4],
    pub axis_x: [f32; 4],
    pub axis_y: [f32; 4],
    pub axis_z: [f32; 4],
    pub wire: [f32; 4],
    pub cage: [f32; 4],
    pub selected: [f32; 4],
    pub active: [f32; 4],
    pub hover: [f32; 4],
    pub vertex: [f32; 4],
    pub selected_face: [f32; 4],
    /// Text at the grid.
    pub label: [f32; 4],
}

impl Default for Palette {
    fn default() -> Self {
        Palette {
            background: [0.205, 0.22, 0.24],
            grid_minor: [0.30, 0.32, 0.345, 1.0],
            grid_major: [0.39, 0.41, 0.44, 1.0],
            axis_x: [0.80, 0.30, 0.32, 1.0],
            axis_y: [0.45, 0.72, 0.33, 1.0],
            axis_z: [0.32, 0.50, 0.86, 1.0],
            wire: [0.08, 0.10, 0.12, 1.0],
            cage: [0.12, 0.16, 0.20, 1.0],
            selected: [0.98, 0.66, 0.20, 1.0],
            active: [1.0, 0.86, 0.50, 1.0],
            hover: [0.45, 0.85, 0.95, 1.0],
            vertex: [0.10, 0.12, 0.15, 1.0],
            selected_face: [0.98, 0.60, 0.15, 0.45],
            label: [0.66, 0.69, 0.73, 1.0],
        }
    }
}
