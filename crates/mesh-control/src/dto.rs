//! What the query methods return. Lengths are metres, angles degrees, screen values points.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HelloDto {
    pub protocol: u32,
    pub app: String,
    pub version: String,
    /// `headless` or `windowed`.
    pub mode: String,
    pub adapter: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CommandDto {
    pub id: String,
    pub label: String,
    pub help: String,
    /// `document` or `shell`.
    pub scope: String,
    pub params: Vec<ParamDto>,
    pub shortcuts: Vec<String>,
    pub enabled: bool,
    /// Why it is disabled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// False when it is not implemented in this build.
    pub implemented: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParamDto {
    pub name: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub help: String,
    /// `{"type": "length"}`, `{"type": "choice", "choices": [...]}`, ...
    pub kind: Value,
    pub required: bool,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub default: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionDto {
    pub active: bool,
    pub command: String,
    pub params: Value,
    /// Why the preview is not valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The preview is still being computed.
    #[serde(default)]
    pub working: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneDto {
    pub document_id: String,
    pub display_unit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    pub dirty: bool,
    /// Outliner order, parents before children.
    pub nodes: Vec<NodeDto>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NodeDto {
    pub id: String,
    pub name: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// `mesh`, `group` or `datum`.
    pub kind: String,
    pub translate: [f64; 3],
    pub rotate: [f64; 3],
    pub scale: [f64; 3],
    pub shear: [f64; 3],
    pub pivot: [f64; 3],
    /// Column-major.
    pub world_matrix: [f64; 16],
    /// The node's own switch.
    pub visible: bool,
    /// Visible through all parents.
    pub shown: bool,
    pub locked: bool,
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<ShapeDto>,
    /// For the target of a live boolean.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boolean: Option<BooleanDto>,
    /// The nodes that this one cuts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cuts: Vec<String>,
    /// World box of the subtree, `[min, max]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<[[f64; 3]; 2]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BooleanDto {
    /// `current`, `working` or `failed`. In the last two the mesh is an older result.
    pub state: String,
    /// Why it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// In the order in which they are applied.
    pub cutters: Vec<CutterDto>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CutterDto {
    pub node: String,
    /// `union`, `difference` or `intersection`.
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShapeDto {
    pub id: String,
    pub label: String,
    /// Occurrences sharing it.
    pub users: usize,
    pub vertices: usize,
    pub edges: usize,
    pub faces: usize,
    /// Creation inputs while they are editable.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub source: Value,
}

/// Geometry in shape space.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MeshDto {
    pub node: String,
    pub vertices: Vec<MeshVertexDto>,
    pub edges: Vec<MeshEdgeDto>,
    pub faces: Vec<MeshFaceDto>,
    pub closed: bool,
    pub euler: i64,
    pub shells: usize,
    pub border_edges: usize,
    /// Cubic metres.
    pub volume: f64,
    pub area: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MeshVertexDto {
    pub id: u64,
    pub position: [f64; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MeshEdgeDto {
    pub id: u64,
    pub vertices: [u64; 2],
    pub hard: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MeshFaceDto {
    pub id: u64,
    pub vertices: Vec<u64>,
    pub normal: [f64; 3],
    pub center: [f64; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SelectionDto {
    /// `object`, `vertex`, `edge` or `face`.
    pub mode: String,
    /// In a component mode, the objects being edited.
    pub objects: Vec<String>,
    pub names: Vec<String>,
    pub components: Vec<ComponentDto>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComponentDto {
    pub node: String,
    /// `vertex`, `edge` or `face`.
    pub kind: String,
    pub id: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HistoryDto {
    /// Oldest first.
    pub undo: Vec<String>,
    /// Next redo first.
    pub redo: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RectDto {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WidgetDto {
    /// Stable, e.g. `menu.create`, `menu.item.create.box`, `pane.persp`.
    pub id: String,
    pub label: String,
    /// `button`, `menu`, `checkbox`, `field`, `row`, `pane`, `window`, `label`, `handle`.
    pub kind: String,
    /// The visible part.
    pub rect: RectDto,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The widget or window that lies over its middle and would get a click there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub covered_by: Option<String>,
    /// Text of a field, state of a toggle.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub value: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UiDto {
    pub size: [f32; 2],
    pub pixels_per_point: f32,
    pub frame: u64,
    /// Command id of the active tool, e.g. `tool.select`.
    pub tool: String,
    pub active_pane: String,
    pub maximized: Option<String>,
    pub panes: Vec<PaneDto>,
    /// Ids of open windows: `options.create.box`, `tearoff.create`, `dialog.save`.
    pub windows: Vec<String>,
    pub status: StatusDto,
    /// A text field has the keyboard.
    pub text_focus: bool,
    /// What is being computed on another thread.
    #[serde(default)]
    pub work: Option<WorkDto>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkDto {
    /// Of the command.
    pub label: String,
    /// Which of its meshes, from 1.
    pub step: usize,
    pub of: usize,
    pub seconds: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaneDto {
    pub id: String,
    /// `perspective`, `top`, `front` or `side`.
    pub preset: String,
    /// Absent while another pane is maximized.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<RectDto>,
    pub eye: [f64; 3],
    pub focus: [f64; 3],
    /// World height visible at the focus.
    pub height: f64,
    pub orthographic: bool,
    pub display: Value,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StatusDto {
    /// `info`, `warning` or `error`.
    pub level: String,
    pub message: String,
    /// The help line for what is under the pointer.
    pub help: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScreenshotDto {
    /// Pixels.
    pub width: u32,
    pub height: u32,
    /// Base64, unless a path was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub png: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

impl ScreenshotDto {
    pub fn encode(width: u32, height: u32, png: &[u8]) -> Self {
        use base64::Engine;
        let png = base64::engine::general_purpose::STANDARD.encode(png);
        ScreenshotDto { width, height, png: Some(png), path: None }
    }
    pub fn decode(&self) -> Option<Vec<u8>> {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.decode(self.png.as_ref()?).ok()
    }
}
