//! A headless i7mesh driven through the control protocol, as an outside program would do it.
#![allow(dead_code, reason = "each test program uses a part of this")]

use image::RgbaImage;
use mesh_app::{Adapter, Headless};
use mesh_control::*;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

pub struct App(pub Headless);

impl App {
    pub fn new() -> Self {
        App(Headless::new([1400.0, 880.0], 1.0, Adapter::Auto).expect("a wgpu adapter; llvmpipe is enough"))
    }

    /// One protocol line, parsed like a line from a socket.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, ControlError> {
        let line = json!({"id": 1, "method": method, "params": params}).to_string();
        let request = Request::parse(&line).map_err(|(_, e)| e)?;
        self.0.call(request.method)
    }
    #[track_caller]
    pub fn ok(&mut self, method: &str, params: Value) -> Value {
        self.call(method, params.clone()).unwrap_or_else(|e| panic!("{method} {params}: {e}"))
    }
    #[track_caller]
    pub fn get<T: DeserializeOwned>(&mut self, method: &str, params: Value) -> T {
        serde_json::from_value(self.ok(method, params)).unwrap()
    }

    #[track_caller]
    pub fn run(&mut self, command: &str, params: Value) -> Value {
        self.ok("command.run", json!({"command": command, "params": params}))
    }
    #[track_caller]
    pub fn click(&mut self, widget: &str) {
        self.pointer(json!({"action": "click", "at": {"widget": widget}}));
    }
    #[track_caller]
    pub fn pointer(&mut self, params: Value) {
        self.ok("ui.pointer", params);
    }
    #[track_caller]
    pub fn key(&mut self, key: &str, modifiers: &[&str]) {
        self.ok("ui.key", json!({"key": key, "modifiers": modifiers}));
    }
    /// Replaces the text of a field and presses Enter.
    #[track_caller]
    pub fn enter(&mut self, widget: &str, text: &str) {
        self.click(widget);
        self.key("A", &["ctrl"]);
        self.ok("ui.text", json!({"text": text}));
        self.key("Enter", &[]);
    }

    /// Clicks one widget after the other, such as a menu and its item.
    #[track_caller]
    pub fn clicks(&mut self, widgets: &[&str]) {
        for w in widgets {
            self.click(w);
        }
    }
    /// Presses the left button at one place and releases it at another.
    #[track_caller]
    pub fn drag(&mut self, at: Value, to: Value, modifiers: &[&str]) {
        self.pointer(json!({"action": "drag", "at": at, "to": to, "modifiers": modifiers}));
    }
    pub fn mesh(&mut self, node: &str) -> MeshDto {
        self.get("mesh.get", json!({"node": node}))
    }
    /// The face of a mesh that looks most in this direction, in the object's own space.
    pub fn face_towards(&mut self, node: &str, direction: [f64; 3]) -> MeshFaceDto {
        let along =
            |f: &MeshFaceDto| -> f64 { (0..3).map(|i| f.normal[i] * direction[i] + 1e-3 * f.center[i] * direction[i]).sum() };
        self.mesh(node).faces.into_iter().max_by(|a, b| along(a).total_cmp(&along(b))).unwrap()
    }
    /// Everything that is saved: the hierarchy and all geometry. Equal before an edit and after its undo.
    pub fn content(&mut self) -> (Vec<NodeDto>, Vec<MeshDto>) {
        let nodes = self.scene().nodes;
        let meshes = nodes.iter().filter(|n| n.shape.is_some()).map(|n| self.mesh(&n.id)).collect();
        (nodes, meshes)
    }

    pub fn scene(&mut self) -> SceneDto {
        self.get("scene.get", json!({}))
    }
    #[track_caller]
    pub fn node(&mut self, name: &str) -> NodeDto {
        self.scene().nodes.into_iter().find(|n| n.name == name).unwrap_or_else(|| panic!("no node {name}"))
    }
    pub fn selection(&mut self) -> SelectionDto {
        self.get("selection.get", json!({}))
    }
    pub fn history(&mut self) -> HistoryDto {
        self.get("history.get", json!({}))
    }
    pub fn ui(&mut self) -> UiDto {
        self.get("ui.state", json!({}))
    }
    pub fn pane(&mut self, id: &str) -> PaneDto {
        self.ui().panes.into_iter().find(|p| p.id == id).unwrap()
    }
    pub fn find(&mut self, widget: &str) -> Option<WidgetDto> {
        let all: Vec<WidgetDto> = self.get("ui.widgets", json!({"prefix": widget}));
        all.into_iter().find(|w| w.id == widget)
    }
    #[track_caller]
    pub fn widget(&mut self, widget: &str) -> WidgetDto {
        self.find(widget).unwrap_or_else(|| panic!("no widget {widget}"))
    }
    #[track_caller]
    pub fn screenshot(&mut self, params: Value) -> RgbaImage {
        let dto: ScreenshotDto = self.get("screenshot", params);
        let img = image::load_from_memory(&dto.decode().unwrap()).unwrap().to_rgba8();
        assert_eq!(img.dimensions(), (dto.width, dto.height));
        img
    }
}

/// Pixels that differ between two pictures of the same size.
pub fn difference(a: &RgbaImage, b: &RgbaImage) -> usize {
    assert_eq!(a.dimensions(), b.dimensions());
    a.pixels().zip(b.pixels()).filter(|(a, b)| a != b).count()
}
