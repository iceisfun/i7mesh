use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use thiserror::Error;

/// A request without its id. Unknown methods and unknown parameters are errors.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params")]
pub enum Method {
    /// → [`crate::HelloDto`]
    #[serde(rename = "hello")]
    Hello(Empty),
    /// Runs a command to completion, exactly like a menu item. → command outcome:
    /// `{message, changed, created?, notes?, data?}`, and `pending: true` for one that goes on without `wait`.
    #[serde(rename = "command.run")]
    CommandRun(CommandParams),
    /// → `[`[`crate::CommandDto`]`]`
    #[serde(rename = "command.list")]
    CommandList(CommandListParams),
    /// Starts an interactive edit with a live preview. → [`crate::SessionDto`]
    #[serde(rename = "session.begin")]
    SessionBegin(CommandParams),
    /// Replaces the listed parameters (totals, not deltas). → [`crate::SessionDto`]
    #[serde(rename = "session.update")]
    SessionUpdate(SessionUpdateParams),
    /// One undo entry. → command outcome
    #[serde(rename = "session.commit")]
    SessionCommit(Empty),
    #[serde(rename = "session.cancel")]
    SessionCancel(Empty),
    /// → [`crate::SceneDto`]
    #[serde(rename = "scene.get")]
    SceneGet(Empty),
    /// → [`crate::MeshDto`]
    #[serde(rename = "mesh.get")]
    MeshGet(MeshGetParams),
    /// → [`crate::SelectionDto`]
    #[serde(rename = "selection.get")]
    SelectionGet(Empty),
    /// → [`crate::HistoryDto`]
    #[serde(rename = "history.get")]
    HistoryGet(Empty),
    /// Panes, cameras, active tool, open windows, status line. → [`crate::UiDto`]
    #[serde(rename = "ui.state")]
    UiState(Empty),
    /// Widgets shown in the last frame. → `[`[`crate::WidgetDto`]`]`
    #[serde(rename = "ui.widgets")]
    UiWidgets(WidgetsParams),
    /// Where something is on screen. → `{"x", "y"}` in points
    #[serde(rename = "ui.locate")]
    UiLocate(LocateParams),
    #[serde(rename = "ui.pointer")]
    UiPointer(PointerParams),
    #[serde(rename = "ui.scroll")]
    UiScroll(ScrollParams),
    #[serde(rename = "ui.key")]
    UiKey(KeyParams),
    /// Types text into whatever has the focus.
    #[serde(rename = "ui.text")]
    UiText(TextParams),
    /// Lets frames pass without input.
    #[serde(rename = "ui.step")]
    UiStep(StepParams),
    /// Headless only.
    #[serde(rename = "ui.resize")]
    UiResize(ResizeParams),
    /// → [`crate::ScreenshotDto`]
    #[serde(rename = "screenshot")]
    Screenshot(ScreenshotParams),
    /// Ends the program without asking about unsaved changes.
    #[serde(rename = "shutdown")]
    Shutdown(Empty),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Empty {}

/// Same shape as `mesh_scene::CommandCall`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandParams {
    pub command: String,
    #[serde(default)]
    pub params: Map<String, Value>,
    /// `{nodes, vertices?, edges?, faces?}`; the current selection when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub targets: Option<Value>,
    /// Answer when the result is there. Without it a command that takes long is answered at once, and `work` in
    /// `ui.state` says when it is done; Escape or `edit.cancel_work` stops it.
    #[serde(default = "yes")]
    pub wait: bool,
}

fn yes() -> bool {
    true
}

impl Default for CommandParams {
    fn default() -> Self {
        CommandParams { command: String::new(), params: Map::new(), targets: None, wait: true }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct CommandListParams {
    /// Only ids starting with this.
    pub prefix: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionUpdateParams {
    pub params: Map<String, Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeshGetParams {
    /// Id, unique name or path.
    pub node: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct WidgetsParams {
    /// Only ids starting with this.
    pub prefix: String,
    /// Only labels containing this, ignoring case.
    pub label: String,
}

/// A place on screen. Exactly one form:
/// `{x, y}` in points from the window's top-left; `{widget, anchor?}`; or a scene point seen in a
/// pane: `{pane?, world}` or `{pane?, node, vertex|edge|face?}`. `pane` defaults to the active one.
/// A node alone means its pivot.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Place {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widget: Option<String>,
    /// Fraction of the widget's size; the middle by default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchor: Option<[f32; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    /// Metres.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub world: Option<[f64; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vertex: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edge: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face: Option<u64>,
    /// Added to the result, in points.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f32; 2]>,
}

impl Place {
    pub fn at(x: f32, y: f32) -> Self {
        Place { x: Some(x), y: Some(y), ..Self::default() }
    }
    pub fn widget(id: impl Into<String>) -> Self {
        Place { widget: Some(id.into()), ..Self::default() }
    }
    pub fn world(pane: impl Into<String>, p: [f64; 3]) -> Self {
        Place { pane: Some(pane.into()), world: Some(p), ..Self::default() }
    }
    pub fn node(pane: impl Into<String>, node: impl Into<String>) -> Self {
        Place { pane: Some(pane.into()), node: Some(node.into()), ..Self::default() }
    }
    #[must_use]
    pub fn moved(self, dx: f32, dy: f32) -> Self {
        let [x, y] = self.offset.unwrap_or_default();
        Place { offset: Some([x + dx, y + dy]), ..self }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocateParams {
    pub at: Place,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerAction {
    #[default]
    Move,
    Press,
    Release,
    Click,
    DoubleClick,
    /// Press at `at`, move to `to` in `steps`, release.
    Drag,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Button {
    #[default]
    Left,
    Middle,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Modifier {
    Ctrl,
    Shift,
    Alt,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct PointerParams {
    pub action: PointerAction,
    /// Stays where the pointer is when left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<Place>,
    /// End of a drag.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<Place>,
    pub button: Button,
    /// Held for this action only, in addition to keys held with `ui.key`.
    pub modifiers: Vec<Modifier>,
    /// Moves of a drag; 10 when 0.
    pub steps: u32,
    /// Seconds to wait before a press. Long enough by default that it never makes a double click with
    /// the click before it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pause: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ScrollParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<Place>,
    /// Wheel lines, positive y away from the user.
    pub lines: [f32; 2],
    pub modifiers: Vec<Modifier>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyAction {
    #[default]
    Tap,
    Press,
    Release,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyParams {
    /// A key name such as `W`, `F8`, `Space`, `Enter`, `Escape`, `ArrowUp`, or `Ctrl`, `Shift`,
    /// `Alt` to hold a modifier.
    pub key: String,
    #[serde(default)]
    pub action: KeyAction,
    #[serde(default)]
    pub modifiers: Vec<Modifier>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextParams {
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct StepParams {
    pub frames: u32,
    /// Time each frame takes.
    pub seconds: f64,
}

impl Default for StepParams {
    fn default() -> Self {
        StepParams { frames: 1, seconds: 1.0 / 60.0 }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResizeParams {
    /// Points.
    pub width: f32,
    pub height: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixels_per_point: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ScreenshotParams {
    /// Crop to this widget; a pane is the widget `pane.<id>`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widget: Option<String>,
    /// Write a PNG file here instead of returning the data.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Request {
    pub id: Value,
    #[serde(flatten)]
    pub method: Method,
}

impl Request {
    /// Parses one line. The id is returned even when the rest is wrong, so the error can be matched
    /// to the request.
    pub fn parse(line: &str) -> Result<Request, (Value, ControlError)> {
        let mut v: Value = serde_json::from_str(line)
            .map_err(|e| (Value::Null, ControlError::new("parse", format!("not a JSON request: {e}"))))?;
        let id = v.get("id").cloned().unwrap_or(Value::Null);
        let Some(map) = v.as_object_mut() else {
            return Err((id, ControlError::new("parse", "a request is a JSON object")));
        };
        map.remove("id");
        if map.get("params").is_none_or(Value::is_null) {
            map.insert("params".into(), Value::Object(Map::new()));
        }
        let name = map.get("method").and_then(Value::as_str).unwrap_or_default().to_owned();
        match serde_json::from_value(v) {
            Ok(method) => Ok(Request { id, method }),
            Err(e) if e.to_string().starts_with("unknown variant") => {
                Err((id, ControlError::new("unknown_method", format!("there is no method '{name}'"))))
            }
            Err(e) => Err((id, ControlError::new("bad_params", format!("{name}: {e}")))),
        }
    }
}

/// The next line of a request stream, `None` at its end. A line that is not text is a mistake of the
/// other side, not the end of the conversation: it comes as an inner error to answer.
pub fn read_line(input: &mut impl std::io::BufRead) -> std::io::Result<Option<Result<String, String>>> {
    let mut bytes = Vec::new();
    if input.read_until(b'\n', &mut bytes)? == 0 {
        return Ok(None);
    }
    let line = String::from_utf8(bytes).map_err(|e| format!("not UTF-8 text at byte {}", e.utf8_error().valid_up_to()));
    Ok(Some(line.map(|l| l.trim_end_matches(['\r', '\n']).to_owned())))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Error)]
#[error("{code}: {message}")]
pub struct ControlError {
    /// `parse`, `unknown_method`, `bad_params`, `not_found`, `not_visible`, `unsupported`,
    /// `internal`, or a command error: `unknown_command`, `unavailable`, `bad_parameter`,
    /// `needs_selection`, `busy`, `scene`, `operation`, `io`, `too_much`, `cancelled`, `failed`.
    pub code: String,
    pub message: String,
}

impl ControlError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        ControlError { code: code.to_owned(), message: message.into() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ControlError>,
}

impl Response {
    pub fn new(id: Value, r: Result<Value, ControlError>) -> Self {
        match r {
            Ok(v) => Response { id, result: Some(v), error: None },
            Err(e) => Response { id, result: None, error: Some(e) },
        }
    }
    pub fn into_result(self) -> Result<Value, ControlError> {
        match self.error {
            Some(e) => Err(e),
            None => Ok(self.result.unwrap_or(Value::Null)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn requests_parse_with_and_without_params() {
        let r = Request::parse(r#"{"id": 7, "method": "scene.get"}"#).unwrap();
        assert_eq!((r.id, r.method), (json!(7), Method::SceneGet(Empty {})));
        let line = r#"{"id": 1, "method": "ui.pointer", "params": {"action": "drag", "at": {"widget": "a"}, "to": {"x": 1, "y": 2}, "modifiers": ["alt"]}}"#;
        let r = Request::parse(line).unwrap();
        let again = Request::parse(&serde_json::to_string(&r).unwrap()).unwrap();
        assert_eq!(r, again);
    }

    #[test]
    fn mistakes_keep_the_id() {
        let code = |line: &str| {
            let (id, e) = Request::parse(line).unwrap_err();
            (id, e.code)
        };
        assert_eq!(code(r#"{"id": 3, "method": "nope"}"#), (json!(3), "unknown_method".into()));
        assert_eq!(code(r#"{"id": 3, "method": "ui.text"}"#), (json!(3), "bad_params".into()));
        assert_eq!(code(r#"{"id": 3, "method": "scene.get", "params": {"x": 1}}"#), (json!(3), "bad_params".into()));
        assert_eq!(code("GET / HTTP/1.1"), (Value::Null, "parse".into()));
    }
}
