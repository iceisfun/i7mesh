use serde_json::{Map, Value, json};

type Args = Map<String, Value>;

/// What a tool call does.
#[derive(Debug)]
pub(crate) enum Plan {
    /// One protocol method.
    Call(&'static str, Args),
    /// The same, with an answer made shorter for the reader.
    Shorter(&'static str, Args, fn(Value) -> Value),
    /// Clicks an enabled widget; the arguments are those of `ui.pointer` without the place.
    ClickWidget(String, Args),
    SetField {
        widget: String,
        text: String,
    },
    /// A command that replaces or writes the scene. A dialog it opens is dismissed and reported.
    File(&'static str, Args),
    Save {
        path: Option<String>,
        overwrite: bool,
    },
    Launch {
        args: Vec<String>,
        discard: bool,
    },
    Attach {
        socket: String,
        discard: bool,
    },
    Close {
        discard: bool,
    },
    Status,
}

pub(crate) struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    pub read_only: bool,
    pub schema: fn() -> Value,
    pub plan: fn(Args) -> Result<Plan, String>,
}

/// Refuses arguments that the schema does not name, values it does not allow, and missing ones. Clients
/// are not obliged to check.
pub(crate) fn check(schema: &Value, args: &Args) -> Result<(), String> {
    let known = schema["properties"].as_object();
    if let Some(k) = args.keys().find(|k| !known.is_some_and(|p| p.contains_key(*k))) {
        let names: Vec<&str> = known.into_iter().flatten().map(|(k, _)| k.as_str()).collect();
        return Err(format!("there is no argument '{k}'; known: {}", names.join(", ")));
    }
    for (name, v) in args {
        let schema = &schema["properties"][name];
        if let Some(of) = schema["enum"].as_array().filter(|of| !of.contains(v)) {
            let of: Vec<&str> = of.iter().filter_map(Value::as_str).collect();
            return Err(format!("{name} must be one of {}", of.join(", ")));
        }
        let (fits, what) = match schema["type"].as_str() {
            Some("string") => (v.is_string(), "text"),
            Some("boolean") => (v.is_boolean(), "true or false"),
            Some("number") => (v.is_number(), "a number"),
            Some("integer") => (v.as_f64().is_some_and(|x| x.fract() == 0.0), "a whole number"),
            Some("array") => (v.is_array(), "a list"),
            Some("object") => (v.is_object(), "an object"),
            _ => continue,
        };
        if !fits {
            return Err(format!("{name} must be {what}"));
        }
    }
    let missing = schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str).find(|r| !args.contains_key(*r));
    missing.map_or(Ok(()), |m| Err(format!("'{m}' is missing")))
}

fn take_text(a: &mut Args, name: &str) -> Result<Option<String>, String> {
    match a.remove(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(format!("{name} must be text")),
    }
}
fn take_flag(a: &mut Args, name: &str) -> Result<bool, String> {
    match a.remove(name) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(b),
        Some(_) => Err(format!("{name} must be true or false")),
    }
}
/// An attached program may run in another directory.
fn take_path(a: &mut Args, name: &str) -> Result<Option<String>, String> {
    let Some(p) = take_text(a, name)? else { return Ok(None) };
    if p.is_empty() {
        return Err(format!("{name} is empty"));
    }
    let full = std::path::absolute(&p).map_err(|e| format!("{p}: {e}"))?;
    Ok(Some(full.to_string_lossy().into_owned()))
}

/// Everything but what is needed to pick a command.
fn brief_commands(v: Value) -> Value {
    let Value::Array(all) = v else { return v };
    let short = |c: Value| {
        let params: Vec<&Value> = c["params"].as_array().into_iter().flatten().map(|p| &p["name"]).collect();
        let mut s = json!({"id": c["id"], "label": c["label"], "enabled": c["enabled"]});
        if !params.is_empty() {
            s["params"] = json!(params);
        }
        if !c["reason"].is_null() {
            s["reason"] = c["reason"].clone();
        }
        s
    };
    Value::Array(all.into_iter().map(short).collect())
}

/// Counts instead of lists.
fn mesh_summary(mut v: Value) -> Value {
    for part in ["vertices", "edges", "faces"] {
        if let Some(n) = v[part].as_array().map(Vec::len) {
            v[part] = json!(n);
        }
    }
    v
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": properties, "required": required, "additionalProperties": false})
}
fn nothing() -> Value {
    object(json!({}), &[])
}
fn text(description: &str) -> Value {
    json!({"type": "string", "description": description})
}
fn modifiers() -> Value {
    json!({"type": "array", "items": {"enum": ["ctrl", "shift", "alt"]}})
}

fn place(description: &str) -> Value {
    json!({
        "type": "object",
        "description": format!(
            "{description}. One of: x and y in points; widget (an id from find_widgets); world (a point in metres seen in a pane); \
             node, optionally with vertex, edge or face"
        ),
        "properties": {
            "x": {"type": "number"},
            "y": {"type": "number"},
            "widget": {"type": "string"},
            "anchor": {"type": "array", "items": {"type": "number"}, "description": "Fraction of the widget's size, [0.5, 0.5] by default"},
            "pane": {"enum": ["top", "persp", "front", "side"], "description": "For world and node; the active pane by default"},
            "world": {"type": "array", "items": {"type": "number"}},
            "node": {"type": "string", "description": "Name, path or id"},
            "vertex": {"type": "integer"},
            "edge": {"type": "integer"},
            "face": {"type": "integer"},
            "offset": {"type": "array", "items": {"type": "number"}, "description": "Points added to the result"}
        },
        "additionalProperties": false
    })
}

fn command(required: &[&str]) -> Value {
    object(
        json!({
            "command": text("Command id, such as create.box"),
            "params": {"type": "object", "description": "By name; see list_commands"},
            "targets": {
                "type": "object",
                "description": "Work on these instead of the selection: {nodes: [name], vertices|edges|faces: [id]}"
            }
        }),
        required,
    )
}

fn discard() -> Value {
    json!({"type": "boolean", "description": "Throw unsaved changes away"})
}

pub(crate) const TOOLS: &[Tool] = &[
    Tool {
        name: "launch",
        description: "Start a private headless i7mesh, replacing the one in use, which goes on when the new one does not start. Not \
            needed first: any other tool starts one with default settings.",
        read_only: false,
        schema: || {
            object(
                json!({
                    "file": text("An .i7mesh file to open"),
                    "width": {"type": "integer", "description": "Window size in points, 1600x1000 by default"},
                    "height": {"type": "integer"},
                    "scale": {"type": "number", "description": "Pixels per point, 0.5 to 4"},
                    "adapter": {"enum": ["auto", "software", "hardware"], "description": "auto is software, for repeatable pictures"},
                    "profile": text("Settings file to use and update; none by default"),
                    "discard": discard()
                }),
                &[],
            )
        },
        plan: |mut a| {
            let mut args = Vec::new();
            match (a.remove("width"), a.remove("height")) {
                (None, None) => {}
                (Some(w), Some(h)) => args.extend(["--size".to_owned(), format!("{w}x{h}")]),
                _ => return Err("give both width and height".into()),
            }
            if let Some(s) = a.remove("scale") {
                args.extend(["--scale".to_owned(), s.to_string()]);
            }
            if let Some(s) = take_text(&mut a, "adapter")? {
                args.extend(["--adapter".to_owned(), s]);
            }
            if let Some(p) = take_path(&mut a, "profile")? {
                args.extend(["--profile".to_owned(), p]);
            }
            args.extend(take_path(&mut a, "file")?);
            Ok(Plan::Launch { args, discard: take_flag(&mut a, "discard")? })
        },
    },
    Tool {
        name: "attach",
        description: "Join an i7mesh that is already running with --control unix:PATH, such as the user's own window. Its scene is \
            the user's work: change only what was asked for.",
        read_only: false,
        schema: || object(json!({"socket": text("PATH of the socket"), "discard": discard()}), &["socket"]),
        plan: |mut a| {
            let discard = take_flag(&mut a, "discard")?;
            let socket = take_path(&mut a, "socket")?.ok_or("socket is missing")?;
            Ok(Plan::Attach { socket, discard })
        },
    },
    Tool {
        name: "get_status",
        description: "Which i7mesh is in use, private or attached, with its version, graphics adapter, file and unsaved state. \
            Starts nothing.",
        read_only: true,
        schema: nothing,
        plan: |_| Ok(Plan::Status),
    },
    Tool {
        name: "close_app",
        description: "End the private i7mesh, or leave an attached one, which keeps running. The next tool call starts over with \
            default settings.",
        read_only: false,
        schema: || object(json!({"discard": discard()}), &[]),
        plan: |mut a| Ok(Plan::Close { discard: take_flag(&mut a, "discard")? }),
    },
    Tool {
        name: "new_scene",
        description: "Start an empty scene. Refused while there are unsaved changes, unless discard is true.",
        read_only: false,
        schema: || object(json!({"discard": discard()}), &[]),
        plan: |a| Ok(Plan::File("file.new", a)),
    },
    Tool {
        name: "open_scene",
        description: "Open an .i7mesh file. Refused while there are unsaved changes, unless discard is true.",
        read_only: false,
        schema: || object(json!({"path": text("The file"), "discard": discard()}), &["path"]),
        plan: |mut a| {
            let path = take_path(&mut a, "path")?.ok_or("path is missing")?;
            a.insert("path".into(), path.into());
            Ok(Plan::File("file.open", a))
        },
    },
    Tool {
        name: "save_scene",
        description: "Save the scene, to its own file or under a new path. An existing other file, or one that another program has changed since, is replaced only with overwrite.",
        read_only: false,
        schema: || {
            object(
                json!({
                    "path": text("Where; the file it was opened from or saved to by default"),
                    "overwrite": {"type": "boolean"}
                }),
                &[],
            )
        },
        plan: |mut a| Ok(Plan::Save { path: take_path(&mut a, "path")?, overwrite: take_flag(&mut a, "overwrite")? }),
    },
    Tool {
        name: "click_widget",
        description: "Click a control by its id from find_widgets, such as menu.create, then item.create.box. A disabled one is an \
            error with the reason. A double click on a shelf or tool button opens its options, also while it is disabled.",
        read_only: false,
        schema: || {
            object(
                json!({
                    "widget": text("Widget id"),
                    "button": {"enum": ["left", "middle", "right"]},
                    "double": {"type": "boolean"},
                    "modifiers": modifiers()
                }),
                &["widget"],
            )
        },
        plan: |mut a| {
            let widget = take_text(&mut a, "widget")?.ok_or("widget is missing")?;
            let action = if take_flag(&mut a, "double")? { "double_click" } else { "click" };
            a.insert("action".into(), action.into());
            Ok(Plan::ClickWidget(widget, a))
        },
    },
    Tool {
        name: "set_field",
        description: "Replace the text of a field and press Enter, such as channel.tx with \"25 mm\". Returns the value it has then, and the \
            problem when an option box does not accept it.",
        read_only: false,
        schema: || object(json!({"widget": text("Widget id of the field"), "text": text("New text")}), &["widget", "text"]),
        plan: |mut a| {
            let widget = take_text(&mut a, "widget")?.ok_or("widget is missing")?;
            Ok(Plan::SetField { widget, text: take_text(&mut a, "text")?.ok_or("text is missing")? })
        },
    },
    Tool {
        name: "run_command",
        description: "Run a command, exactly like its menu item. Undoable commands make one undo entry. mesh.boolean_difference with \
            {live: true} keeps the cutters, and the result follows when one is changed.",
        read_only: false,
        schema: || {
            let mut s = command(&["command"]);
            s["properties"]["wait"] = json!({
                "type": "boolean",
                "description": "Default true: answer with the result. With false, a boolean of dense meshes goes on in the \
                    background after {pending: true}; get_ui shows it under work, edit.cancel_work stops it"
            });
            s
        },
        plan: |a| Ok(Plan::Call("command.run", a)),
    },
    Tool {
        name: "list_commands",
        description: "List commands and whether they can run now and why not. With details also parameter types, ranges and \
            defaults, help and shortcuts.",
        read_only: true,
        schema: || {
            object(
                json!({
                    "prefix": text("Only ids starting with this, such as edit_mesh. or create.box"),
                    "details": {"type": "boolean", "description": "Default: only when a prefix is given"}
                }),
                &[],
            )
        },
        plan: |mut a| {
            let details = if a.contains_key("details") { take_flag(&mut a, "details")? } else { a.contains_key("prefix") };
            Ok(if details { Plan::Call("command.list", a) } else { Plan::Shorter("command.list", a, brief_commands) })
        },
    },
    Tool {
        name: "get_scene",
        description: "The hierarchy with transforms, world boxes and mesh sizes. The target of a live boolean has `boolean` with its \
            state (current, working, failed with a reason) and cutters, a cutter has `cuts`.",
        read_only: true,
        schema: nothing,
        plan: |a| Ok(Plan::Call("scene.get", a)),
    },
    Tool {
        name: "get_mesh",
        description: "Vertices, edges and faces of one object in its own space, with area, volume and closedness.",
        read_only: true,
        schema: || {
            object(
                json!({
                    "node": text("Name, path or id"),
                    "summary": {"type": "boolean", "description": "Counts instead of the lists; use it for large meshes"}
                }),
                &["node"],
            )
        },
        plan: |mut a| {
            let summary = take_flag(&mut a, "summary")?;
            Ok(if summary { Plan::Shorter("mesh.get", a, mesh_summary) } else { Plan::Call("mesh.get", a) })
        },
    },
    Tool {
        name: "get_selection",
        description: "Selection mode, selected objects and components.",
        read_only: true,
        schema: nothing,
        plan: |a| Ok(Plan::Call("selection.get", a)),
    },
    Tool {
        name: "get_history",
        description: "Undo and redo entries.",
        read_only: true,
        schema: nothing,
        plan: |a| Ok(Plan::Call("history.get", a)),
    },
    Tool {
        name: "get_ui",
        description: "Panes and cameras, active tool, open windows, status and help line, and what is being computed.",
        read_only: true,
        schema: nothing,
        plan: |a| Ok(Plan::Call("ui.state", a)),
    },
    Tool {
        name: "find_widgets",
        description: "Controls on screen with id, rectangle, enabled state, reason and value. Menu items exist while their menu is open.",
        read_only: true,
        schema: || {
            object(json!({"prefix": text("Only ids starting with this"), "label": text("Only labels containing this")}), &[])
        },
        plan: |a| Ok(Plan::Call("ui.widgets", a)),
    },
    Tool {
        name: "locate",
        description: "Where something is on screen, in points.",
        read_only: true,
        schema: || object(json!({"at": place("What to find")}), &["at"]),
        plan: |a| Ok(Plan::Call("ui.locate", a)),
    },
    Tool {
        name: "pointer",
        description: "Move, press, release, click, double_click or drag with real input. Alt+left, middle, right drags orbit, pan and zoom a pane.",
        read_only: false,
        schema: || {
            object(
                json!({
                    "action": {"enum": ["move", "press", "release", "click", "double_click", "drag"]},
                    "at": place("Where; the current position by default"),
                    "to": place("End of a drag"),
                    "button": {"enum": ["left", "middle", "right"]},
                    "modifiers": modifiers(),
                    "steps": {"type": "integer", "description": "Moves of a drag, 10 by default"},
                    "pause": {"type": "number", "description": "Seconds before a press; by default long enough not to make a double click with the click before"}
                }),
                &["action"],
            )
        },
        plan: |a| Ok(Plan::Call("ui.pointer", a)),
    },
    Tool {
        name: "scroll",
        description: "Turn the mouse wheel.",
        read_only: false,
        schema: || {
            object(
                json!({
                    "at": place("Where; the current position by default"),
                    "lines": {"type": "array", "items": {"type": "number"}, "description": "[x, y]; positive y away from the user"},
                    "modifiers": modifiers()
                }),
                &["lines"],
            )
        },
        plan: |a| Ok(Plan::Call("ui.scroll", a)),
    },
    Tool {
        name: "key",
        description: "Tap, press or release a key: W, F8, Space, Enter, Escape, Delete, ArrowUp, or Ctrl, Shift, Alt.",
        read_only: false,
        schema: || {
            object(
                json!({"key": text("Key name"), "action": {"enum": ["tap", "press", "release"]}, "modifiers": modifiers()}),
                &["key"],
            )
        },
        plan: |a| Ok(Plan::Call("ui.key", a)),
    },
    Tool {
        name: "type_text",
        description: "Type into the focused text field. Click the field first and finish with the Enter key.",
        read_only: false,
        schema: || object(json!({"text": text("What to type")}), &["text"]),
        plan: |a| Ok(Plan::Call("ui.text", a)),
    },
    Tool {
        name: "session",
        description: "An interactive edit with a live preview: begin with a command, update its parameters (totals), then commit or cancel.",
        read_only: false,
        schema: || {
            let mut s = command(&["action"]);
            s["properties"]["action"] = json!({"enum": ["begin", "update", "commit", "cancel"]});
            s
        },
        plan: |mut a| {
            let action = a.remove("action");
            let method = match action.as_ref().and_then(Value::as_str) {
                Some("begin") => "session.begin",
                Some("update") => "session.update",
                Some("commit") => "session.commit",
                Some("cancel") => "session.cancel",
                _ => return Err("action must be begin, update, commit or cancel".into()),
            };
            Ok(Plan::Call(method, a))
        },
    },
    Tool {
        name: "screenshot",
        description: "A picture of the window, or of one widget such as pane.persp.",
        // It can write a file.
        read_only: false,
        schema: || {
            object(
                json!({"widget": text("Crop to this widget id"), "path": text("Write a PNG file here instead of returning it")}),
                &[],
            )
        },
        plan: |mut a| {
            if let Some(p) = take_path(&mut a, "path")? {
                a.insert("path".into(), p.into());
            }
            Ok(Plan::Call("screenshot", a))
        },
    },
    Tool {
        name: "step",
        description: "Let frames pass without input.",
        read_only: false,
        schema: || {
            object(
                json!({"frames": {"type": "integer"}, "seconds": {"type": "number", "description": "Length of each frame"}}),
                &[],
            )
        },
        plan: |a| Ok(Plan::Call("ui.step", a)),
    },
    Tool {
        name: "resize",
        description: "Change the window size of a headless i7mesh.",
        read_only: false,
        schema: || {
            object(
                json!({"width": {"type": "number"}, "height": {"type": "number"}, "pixels_per_point": {"type": "number"}}),
                &["width", "height"],
            )
        },
        plan: |a| Ok(Plan::Call("ui.resize", a)),
    },
];
