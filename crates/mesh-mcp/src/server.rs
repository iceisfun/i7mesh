use crate::tools::{Plan, TOOLS, Tool, check};
use mesh_control::{Client, ClientError, HelloDto, Method, PROTOCOL_VERSION, SceneDto, ScreenshotDto, WidgetDto};
use serde_json::{Map, Value, json};
use std::path::PathBuf;
use std::time::Duration;

/// Newest first.
const VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "Drives the i7mesh polygon modeler. The first tool call starts a private headless copy; launch \
chooses its size or file, attach joins one the user runs. run_command does what a menu item does; list_commands shows what \
exists, what it takes and what is not implemented yet. To test the interface itself use find_widgets, click_widget, set_field, \
pointer, key and type_text, which send real input. screenshot shows the window or one widget; look at it after a change. Numbers \
are metres and degrees; text such as \"25 mm\" also works. The scene lives as long as this server: save_scene keeps it.";

/// Longer than any single request should take. Without it a program that hangs would hang the agent.
const PATIENCE: Duration = Duration::from_secs(180);

/// Where the program comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Launch {
    /// A private headless copy, started at the first tool call.
    Spawn { program: PathBuf, args: Vec<String> },
    /// One that runs already with `--control unix:PATH`.
    Connect(PathBuf),
}

pub struct Server {
    /// What it was started with. This is what comes after `close_app`, or when what an agent chose
    /// cannot be started again.
    home: Launch,
    /// What the next connection is.
    launch: Launch,
    /// For `launch`, with the options from the command line.
    program: PathBuf,
    options: Vec<String>,
    client: Option<Client>,
}

/// The i7mesh in the directory of this program.
pub(crate) fn beside() -> PathBuf {
    let name = format!("i7mesh{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe().map_or_else(|_| PathBuf::from(&name), |p| p.with_file_name(&name))
}

struct RpcError(i64, String);

impl Server {
    pub fn new(launch: Launch) -> Self {
        let (program, options) = match &launch {
            Launch::Spawn { program, args } => (program.clone(), args.clone()),
            Launch::Connect(_) => (beside(), Vec::new()),
        };
        Server { home: launch.clone(), launch, program, options, client: None }
    }

    /// Handles one message, or a batch of them. Notifications have no answer.
    pub fn handle(&mut self, line: &str) -> Option<String> {
        match serde_json::from_str::<Value>(line) {
            Ok(Value::Array(batch)) if !batch.is_empty() => {
                let answers: Vec<Value> = batch.into_iter().filter_map(|m| self.message(Ok(m))).collect();
                (!answers.is_empty()).then(|| Value::Array(answers).to_string())
            }
            m => self.message(m).map(|v| v.to_string()),
        }
    }

    /// The answer to a line that could not even be read as text.
    pub(crate) fn unreadable(problem: &str) -> String {
        json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": problem}}).to_string()
    }

    fn message(&mut self, m: serde_json::Result<Value>) -> Option<Value> {
        let (id, result) = match m {
            Err(e) => (Value::Null, Err(RpcError(-32700, format!("not JSON: {e}")))),
            Ok(m) => {
                let method = m.get("method").and_then(Value::as_str);
                match (m.get("id").cloned(), method) {
                    (None, Some(_)) => return None,
                    // A response to something this server never asked.
                    (Some(_), None) if m.get("result").is_some() || m.get("error").is_some() => return None,
                    (id, None) => (id.unwrap_or_default(), Err(RpcError(-32600, "not a request".into()))),
                    (Some(id), Some(method)) => (id, self.request(method, m.get("params").unwrap_or(&Value::Null))),
                }
            }
        };
        Some(match result {
            Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
            Err(RpcError(code, message)) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}),
        })
    }

    fn request(&mut self, method: &str, params: &Value) -> Result<Value, RpcError> {
        match method {
            "initialize" => {
                let asked = params.get("protocolVersion").and_then(Value::as_str);
                let version = VERSIONS.iter().find(|v| Some(**v) == asked).unwrap_or(&VERSIONS[0]);
                Ok(json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "i7mesh", "version": env!("CARGO_PKG_VERSION")},
                    "instructions": INSTRUCTIONS,
                }))
            }
            "ping" => Ok(json!({})),
            "tools/list" => {
                let list: Vec<Value> = TOOLS
                    .iter()
                    .map(|t| {
                        json!({
                            "name": t.name,
                            "description": t.description,
                            "inputSchema": (t.schema)(),
                            "annotations": {"readOnlyHint": t.read_only, "openWorldHint": false},
                        })
                    })
                    .collect();
                Ok(json!({"tools": list}))
            }
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or_default();
                let tool =
                    TOOLS.iter().find(|t| t.name == name).ok_or_else(|| RpcError(-32602, format!("unknown tool '{name}'")))?;
                let args = match params.get("arguments") {
                    None | Some(Value::Null) => Map::new(),
                    Some(Value::Object(m)) => m.clone(),
                    Some(_) => return Err(RpcError(-32602, "arguments must be an object".into())),
                };
                Ok(match self.call(tool, args) {
                    Ok(content) => json!({"content": content}),
                    Err(message) => json!({"content": [{"type": "text", "text": message}], "isError": true}),
                })
            }
            _ => Err(RpcError(-32601, format!("there is no method '{method}'"))),
        }
    }

    fn call(&mut self, tool: &Tool, mut args: Map<String, Value>) -> Result<Vec<Value>, String> {
        args.retain(|_, v| !v.is_null());
        check(&(tool.schema)(), &args)?;
        let result = match (tool.plan)(args)? {
            Plan::Call("screenshot", a) => {
                let v = self.ask("screenshot", a)?;
                return Ok(match serde_json::from_value(v.clone()) {
                    Ok(ScreenshotDto { png: Some(png), width, height, .. }) => vec![
                        json!({"type": "image", "data": png, "mimeType": "image/png"}),
                        json!({"type": "text", "text": format!("{width} x {height} pixels")}),
                    ],
                    _ => vec![json!({"type": "text", "text": v.to_string()})],
                });
            }
            Plan::Call(method, a) => self.ask(method, a)?,
            Plan::Shorter(method, a, shorten) => shorten(self.ask(method, a)?),
            Plan::ClickWidget(id, a) => self.click(&id, a)?,
            Plan::SetField { widget, text } => self.set_field(&widget, &text)?,
            Plan::File(command, params) => self.file(command, params)?,
            Plan::Save { path: Some(path), overwrite } => {
                self.file("file.save_as", object([("path", path.into()), ("overwrite", overwrite.into())]))?
            }
            Plan::Save { path: None, overwrite } => {
                if self.scene()?.file.is_none() {
                    return Err("the scene has no file yet; give a path".into());
                }
                self.file("file.save", object([("overwrite", overwrite.into())]))?
            }
            Plan::Launch { args, discard } => {
                let args = self.options.iter().cloned().chain(args).collect();
                self.change_to(Launch::Spawn { program: self.program.clone(), args }, discard)?
            }
            Plan::Attach { socket, discard } => self.change_to(Launch::Connect(socket.into()), discard)?,
            Plan::Close { discard } => {
                self.may_leave(discard)?;
                self.client = None;
                self.launch = self.home.clone();
                self.status(false)?
            }
            Plan::Status => self.status(false)?,
        };
        Ok(vec![json!({"type": "text", "text": result.to_string()})])
    }

    /// One protocol request, to a program that is started or joined first if need be.
    fn ask(&mut self, method: &str, params: Map<String, Value>) -> Result<Value, String> {
        let request: Method = serde_json::from_value(json!({"method": method, "params": params})).map_err(|e| e.to_string())?;
        let client = match &mut self.client {
            Some(c) => c,
            none => match self.launch.start() {
                Ok(c) => none.insert(c),
                Err(e) => return Err(self.cannot_go_on(e)),
            },
        };
        let e = match client.call(request) {
            Ok(v) => return Ok(v),
            Err(e @ ClientError::Remote(_)) => return Err(e.to_string()),
            Err(e) => e,
        };
        let why = if matches!(e, ClientError::Timeout(_)) { None } else { client.last_words() };
        let e = why.map_or_else(|| e.to_string(), |why| format!("{e}: {why}"));
        // The next call starts over.
        self.client = None;
        Err(match self.launch {
            Launch::Spawn { .. } => format!("i7mesh is gone and its unsaved scene is lost: {e}"),
            Launch::Connect(_) => format!("the connection to the running i7mesh is lost: {e}"),
        })
    }

    fn scene(&mut self) -> Result<SceneDto, String> {
        serde_json::from_value(self.ask("scene.get", Map::new())?).map_err(|e| e.to_string())
    }

    /// What was chosen with `launch` or `attach` worked once and no longer does. A private copy is
    /// replaced by the usual one; what was the user's program is not, or an agent could take one for
    /// the other.
    fn cannot_go_on(&mut self, why: String) -> String {
        if self.launch == self.home {
            why
        } else if matches!(self.launch, Launch::Spawn { .. }) {
            self.launch = self.home.clone();
            format!("{why}; the next call starts over with the default settings")
        } else {
            format!("{why}; close_app gives it up, launch starts a private one")
        }
    }

    /// Puts another program in the place of the one in use, which stays when the other does not start.
    fn change_to(&mut self, to: Launch, discard: bool) -> Result<Value, String> {
        self.may_leave(discard)?;
        let kept = if self.client.is_some() { "; the one in use goes on" } else { "" };
        let mut client = to.start().map_err(|e| format!("{e}{kept}"))?;
        if self.client.is_some() && to.settings().is_some() && to.settings() == self.launch.settings() {
            // The old one writes the settings when it ends, and the new one has to read those.
            drop(client);
            self.client = None;
            client = to.start()?;
        }
        self.client = Some(client);
        self.launch = to;
        self.status(true)
    }

    /// Refuses to drop unsaved work.
    fn may_leave(&mut self, discard: bool) -> Result<(), String> {
        if self.client.is_some() && matches!(self.launch, Launch::Spawn { .. }) && !discard {
            // One that no longer answers has nothing left to lose.
            if self.scene().is_ok_and(|s| s.dirty) {
                return Err("the scene has unsaved changes; use save_scene, or pass discard: true".into());
            }
        }
        Ok(())
    }

    fn status(&mut self, start: bool) -> Result<Value, String> {
        let (kind, socket) = match &self.launch {
            Launch::Spawn { .. } => ("private", Value::Null),
            Launch::Connect(p) => ("attached", json!(p)),
        };
        if self.client.is_none() && !start {
            return Ok(json!({"connected": false, "next": kind, "socket": socket}));
        }
        let app = self.ask("hello", Map::new())?;
        let s = self.scene()?;
        Ok(json!({
            "connected": true, "kind": kind, "socket": socket, "app": app,
            "file": s.file, "dirty": s.dirty, "objects": s.nodes.len(),
        }))
    }

    fn widget(&mut self, id: &str) -> Result<Option<WidgetDto>, String> {
        let all = self.ask("ui.widgets", object([("prefix", id.into())]))?;
        let all: Vec<WidgetDto> = serde_json::from_value(all).map_err(|e| e.to_string())?;
        Ok(all.into_iter().find(|w| w.id == id))
    }

    fn click(&mut self, id: &str, mut params: Map<String, Value>) -> Result<Value, String> {
        let w = self.widget(id)?.ok_or_else(|| format!("there is no widget '{id}' on screen; find_widgets lists them"))?;
        // These open the options of a button, which also exist while its command cannot run.
        let opens = params.get("action") == Some(&json!("double_click")) || params.get("button") == Some(&json!("right"));
        if !w.enabled && !(opens && ["shelf.", "tool."].iter().any(|p| id.starts_with(p))) {
            return Err(format!("'{id}' is disabled: {}", w.reason.as_deref().unwrap_or("it gives no reason")));
        }
        params.insert("at".into(), json!({"widget": id}));
        self.ask("ui.pointer", params)
    }

    fn set_field(&mut self, id: &str, text: &str) -> Result<Value, String> {
        if self.widget(id)?.is_some_and(|w| w.kind != "field") {
            return Err(format!("'{id}' is not a text field"));
        }
        self.click(id, object([("action", "click".into())]))?;
        self.ask("ui.key", object([("key", "A".into()), ("modifiers", json!(["ctrl"]))]))?;
        if text.is_empty() {
            self.ask("ui.key", object([("key", "Delete".into())]))?;
        } else {
            self.ask("ui.text", object([("text", text.into())]))?;
        }
        let mut r = self.ask("ui.key", object([("key", "Enter".into())]))?;
        // As it reads now: "2.5 cm" becomes "25 mm", and a refused text the old value.
        r["value"] = self.widget(id)?.map_or(Value::Null, |w| w.value);
        // An option box keeps the text and says what is wrong with it below the fields.
        if let Some((window, _)) = id.split_once(".field.")
            && let Some(e) = self.widget(&format!("{window}.error"))?
        {
            r["problem"] = e.label.into();
        }
        Ok(r)
    }

    fn file(&mut self, command: &str, params: Map<String, Value>) -> Result<Value, String> {
        let r = self.ask("command.run", object([("command", command.into()), ("params", params.into())]))?;
        let Some(dialog) = r["data"]["dialog"].as_str() else { return Ok(r) };
        self.click(&format!("dialog.{dialog}.cancel"), object([("action", "click".into())]))?;
        Err(match dialog {
            "unsaved" => "the scene has unsaved changes; use save_scene, or pass discard: true".into(),
            "changed" => "another program has changed the file since it was opened; overwrite: true replaces it".into(),
            _ => format!("{command} asked a question ({dialog}) and was cancelled"),
        })
    }
}

fn object<const N: usize>(entries: [(&str, Value); N]) -> Map<String, Value> {
    entries.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

impl Launch {
    /// The settings file that the program reads at its start and writes at its end.
    fn settings(&self) -> Option<&str> {
        let Launch::Spawn { args, .. } = self else { return None };
        let at = args.iter().rposition(|a| a == "--profile")?;
        args.get(at + 1).map(String::as_str).filter(|p| *p != "none")
    }

    fn start(&self) -> Result<Client, String> {
        let (client, what) = match self {
            Launch::Spawn { program, args } => (Client::spawn(program, args), format!("{} did not start", program.display())),
            #[cfg(unix)]
            Launch::Connect(path) => (Client::connect(path), format!("no i7mesh answers at {}", path.display())),
            #[cfg(not(unix))]
            Launch::Connect(_) => return Err("joining a running i7mesh needs a Unix system".into()),
        };
        let mut client = client.map_err(|e| format!("{what}: {e}"))?.with_timeout(PATIENCE);
        let hello: HelloDto = client.get(Method::Hello(Default::default())).map_err(|e| {
            let ended = matches!(e, ClientError::Closed | ClientError::Io(_));
            let why = if ended { client.last_words() } else { None };
            format!("{what}: {}", why.unwrap_or_else(|| e.to_string()))
        })?;
        if hello.protocol != PROTOCOL_VERSION {
            return Err(format!("{what}: it speaks protocol {}, this server {PROTOCOL_VERSION}", hello.protocol));
        }
        Ok(client)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server() -> Server {
        Server::new(Launch::Spawn { program: "/nonexistent/i7mesh".into(), args: Vec::new() })
    }
    fn ask(s: &mut Server, m: Value) -> Value {
        serde_json::from_str(&s.handle(&m.to_string()).unwrap()).unwrap()
    }

    #[test]
    fn handshake_and_errors() {
        let mut s = server();
        let hello = |v: &str| json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": v}});
        assert_eq!(ask(&mut s, hello("2025-06-18"))["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(ask(&mut s, hello("1999-01-01"))["result"]["protocolVersion"], VERSIONS[0]);
        assert!(s.handle(r#"{"jsonrpc": "2.0", "method": "notifications/initialized"}"#).is_none());
        assert_eq!(ask(&mut s, json!({"id": "x", "method": "resources/list"}))["error"]["code"], -32601);
        assert_eq!(serde_json::from_str::<Value>(&s.handle("{").unwrap()).unwrap()["error"]["code"], -32700);
        let r = ask(&mut s, json!({"id": 2, "method": "tools/call", "params": {"name": "get_scene"}}));
        assert_eq!(r["result"]["isError"], true, "a missing program is a tool error, not a crash");
    }

    #[test]
    fn batches_are_answered_together() {
        let mut s = server();
        let batch = json!([{"id": 1, "method": "ping"}, {"method": "notifications/initialized"}, {"id": 2, "method": "ping"}]);
        assert_eq!(ask(&mut s, batch).as_array().unwrap().len(), 2);
        assert!(s.handle(r#"[{"method": "notifications/initialized"}]"#).is_none());
        assert_eq!(ask(&mut s, json!([]))["error"]["code"], -32600);
    }

    #[test]
    fn the_status_starts_nothing() {
        let r = ask(&mut server(), json!({"id": 1, "method": "tools/call", "params": {"name": "get_status"}}));
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert_eq!(serde_json::from_str::<Value>(text).unwrap()["connected"], false);
    }

    #[test]
    fn schemas_name_exactly_what_the_protocol_takes() {
        for t in TOOLS {
            let schema = (t.schema)();
            assert_eq!((&schema["type"], &schema["additionalProperties"]), (&json!("object"), &json!(false)), "{}", t.name);
            let unknown = Map::from_iter([("no_such_argument".to_owned(), json!(1))]);
            assert!(check(&schema, &unknown).is_err(), "{}", t.name);
            // Every argument of a plain call is one the protocol knows.
            for name in schema["properties"].as_object().unwrap().keys() {
                let args = Map::from_iter([(name.clone(), Value::Null), ("action".to_owned(), json!("begin"))]);
                if let Ok(Plan::Call(method, a) | Plan::Shorter(method, a, _)) = (t.plan)(args)
                    && let Err(e) = serde_json::from_value::<Method>(json!({"method": method, "params": a}))
                {
                    let known = !e.to_string().contains(&format!("unknown field `{name}`"));
                    assert!(known, "{}: {e}", t.name);
                }
            }
        }
        let mut names: Vec<_> = TOOLS.iter().map(|t| t.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), TOOLS.len());
    }

    #[test]
    fn values_are_checked_before_anything_happens() {
        let mut s = server();
        for (tool, arguments, why) in [
            ("launch", json!({"scale": "abc"}), "scale must be a number"),
            ("launch", json!({"width": 800.5, "height": 600}), "width must be a whole number"),
            ("launch", json!({"adapter": "bogus"}), "adapter must be one of auto, software, hardware"),
            ("launch", json!({"file": 5}), "file must be text"),
            ("attach", json!({"socket": null}), "'socket' is missing"),
            ("scroll", json!({"lines": 3}), "lines must be a list"),
            ("get_mesh", json!({"node": "A", "summary": 1}), "summary must be true or false"),
        ] {
            let r = ask(&mut s, json!({"id": 1, "method": "tools/call", "params": {"name": tool, "arguments": arguments}}));
            assert_eq!((&r["result"]["isError"], &r["result"]["content"][0]["text"]), (&json!(true), &json!(why)));
        }
    }

    #[test]
    fn missing_arguments_are_named() {
        let mut s = server();
        let r = ask(&mut s, json!({"id": 1, "method": "tools/call", "params": {"name": "open_scene", "arguments": {}}}));
        assert_eq!(r["result"]["content"][0]["text"], "'path' is missing");
    }
}
