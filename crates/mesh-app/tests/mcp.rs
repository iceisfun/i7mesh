//! The MCP server as an agent's program sees it: a process that speaks JSON-RPC on its standard
//! streams, with the real i7mesh behind it.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

struct Mcp {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    id: u64,
}

impl Mcp {
    /// Starts the server and shakes hands.
    fn new(args: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_i7mesh-mcp"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let (input, output) = (child.stdin.take(), BufReader::new(child.stdout.take().unwrap()));
        let mut m = Mcp { child, input, output, id: 0 };
        let client = json!({"name": "test", "version": "1"});
        let hello = m.request("initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": client}));
        assert_eq!((&hello["protocolVersion"], &hello["serverInfo"]["name"]), (&json!("2025-06-18"), &json!("i7mesh")));
        assert!(hello["capabilities"]["tools"].is_object());
        m.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        m
    }
    fn small() -> Self {
        Mcp::new(&["--size", "1000x700"])
    }

    fn send(&mut self, m: Value) {
        writeln!(self.input.as_mut().unwrap(), "{m}").unwrap();
    }
    #[track_caller]
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        self.send(json!({"jsonrpc": "2.0", "id": self.id, "method": method, "params": params}));
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        let r: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line}"));
        assert_eq!((&r["jsonrpc"], &r["id"]), (&json!("2.0"), &json!(self.id)), "{r}");
        assert!(r["error"].is_null(), "{r}");
        r["result"].clone()
    }
    #[track_caller]
    fn tool(&mut self, name: &str, arguments: Value) -> Value {
        self.request("tools/call", json!({"name": name, "arguments": arguments}))
    }
    /// The JSON answer of a tool that succeeds.
    #[track_caller]
    fn ok(&mut self, name: &str, arguments: Value) -> Value {
        let r = self.tool(name, arguments);
        assert!(r["isError"].is_null(), "{name}: {r}");
        serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap()
    }
    #[track_caller]
    fn fails(&mut self, name: &str, arguments: Value) -> String {
        let r = self.tool(name, arguments);
        assert_eq!(r["isError"], true, "{name}: {r}");
        r["content"][0]["text"].as_str().unwrap().to_owned()
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        // The end of the input ends the server, and with it the i7mesh it started.
        self.input = None;
        let status = self.child.wait().unwrap();
        assert!(status.success() || std::thread::panicking());
    }
}

#[test]
fn an_agent_can_look_click_and_check() {
    let mut m = Mcp::small();
    let tools = m.request("tools/list", json!({}));
    let names: Vec<_> = tools["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    for expected in ["launch", "attach", "run_command", "screenshot", "click_widget", "pointer", "key", "type_text", "save_scene"]
    {
        assert!(names.contains(&expected), "{names:?}");
    }

    m.ok("click_widget", json!({"widget": "menu.create"}));
    let found = m.ok("find_widgets", json!({"prefix": "item.", "label": "box"}));
    assert_eq!(found[0]["id"], "item.create.box");
    m.ok("click_widget", json!({"widget": "item.create.box"}));
    assert_eq!(m.ok("set_field", json!({"widget": "channel.tx", "text": "1 cm"}))["value"], "10 mm");
    assert_eq!(m.ok("get_scene", json!({}))["nodes"][0]["translate"][0], 0.01);
    m.ok("run_command", json!({"command": "window.options", "params": {"command": "create.box"}}));
    let width = |text: &str| json!({"widget": "options.create.box.field.width", "text": text});
    assert_eq!(m.ok("set_field", width("5 apples"))["problem"], "Width has a unit that does not fit here: 'apples'");
    assert_eq!(m.ok("set_field", width("1 in + 5 mm"))["problem"], json!(null));
    m.ok("click_widget", json!({"widget": "options.create.box.close"}));
    assert_eq!(m.ok("get_mesh", json!({"node": "Box1"}))["faces"].as_array().unwrap().len(), 6);
    assert_eq!(m.ok("get_mesh", json!({"node": "Box1", "summary": true}))["faces"], 6);

    m.ok("session", json!({"action": "begin", "command": "transform.move", "params": {"delta": [1, 0, 0]}}));
    m.ok("session", json!({"action": "cancel"}));
    m.ok("key", json!({"key": "Z", "modifiers": ["ctrl"]}));
    let history = m.ok("get_history", json!({}));
    assert_eq!((&history["undo"], history["redo"].as_array().unwrap().len()), (&json!(["Create Box1"]), 1));

    let shot = m.tool("screenshot", json!({}));
    assert_eq!((&shot["content"][0]["type"], &shot["content"][0]["mimeType"]), (&json!("image"), &json!("image/png")));
    assert_eq!(shot["content"][1]["text"], "1000 x 700 pixels");
}

#[test]
fn an_agent_can_drill_a_hole() {
    let mut m = Mcp::small();
    let mut run = |command: &str, params: Value| m.ok("run_command", json!({"command": command, "params": params}));
    run("create.box", json!({"name": "Plate", "width": "40 mm", "height": "5 mm", "depth": "40 mm"}));
    run("create.cylinder", json!({"name": "Drill", "radius": "4 mm", "height": "20 mm", "segments": 24}));
    run("select.set", json!({"items": {"nodes": ["Plate", "Drill"]}}));
    let r = run("mesh.boolean_difference", json!({}));
    assert!(r.to_string().contains("Difference: Plate minus Drill"), "{r}");
    assert_eq!(run("mesh.validate", json!({}))["message"], "No findings");
    let mesh = m.ok("get_mesh", json!({"node": "Plate", "summary": true}));
    assert_eq!((&mesh["closed"], &mesh["euler"]), (&json!(true), &json!(0)));
    let hole = 12.0 * 0.004_f64.powi(2) * (std::f64::consts::TAU / 24.0).sin();
    assert!((mesh["volume"].as_f64().unwrap() - 0.005 * (0.04 * 0.04 - hole)).abs() < 1e-14, "{mesh}");
}

#[test]
fn mistakes_are_explained() {
    let mut m = Mcp::small();
    assert!(m.fails("run_command", json!({"command": "create.box", "params": {"width": 0}})).contains("width"));
    assert!(m.fails("run_command", json!({"comand": "create.box"})).contains("comand"));
    assert!(m.fails("click_widget", json!({"widget": "nope"})).contains("find_widgets"));
    assert!(m.fails("set_field", json!({"widget": "menu.edit", "text": "x"})).contains("not a text field"));
    m.ok("click_widget", json!({"widget": "menu.edit"}));
    let why = m.fails("click_widget", json!({"widget": "item.edit.undo"}));
    assert!(why.starts_with("'item.edit.undo' is disabled: ") && !why.ends_with("no reason"), "{why}");
}

#[test]
fn an_agent_can_change_keys_and_preferences_and_look_into_disabled_tools() {
    let mut m = Mcp::small();
    m.ok("run_command", json!({"command": "preferences.set", "params": {"theme": "light", "pick_reach": 12}}));
    let p = m.ok("run_command", json!({"command": "preferences.get"})).to_string();
    assert!(p.contains("light") && p.contains("pick_reach"), "{p}");
    m.ok("run_command", json!({"command": "keys.bind", "params": {"keys": "Ctrl+K", "command": "create.box"}}));
    m.ok("key", json!({"key": "K", "modifiers": ["ctrl"]}));
    assert!(m.ok("get_scene", json!({})).to_string().contains("Box1"));
    let why = m.fails("run_command", json!({"command": "keys.bind", "params": {"keys": "Ctrl+K", "command": "create.cone"}}));
    assert!(why.contains("Ctrl+K") && why.contains("create.box"), "{why}");

    m.ok("run_command", json!({"command": "select.clear"}));
    assert!(m.fails("click_widget", json!({"widget": "tool.multi_cut"})).contains("is disabled"));
    m.ok("click_widget", json!({"widget": "tool.multi_cut", "double": true}));
    let found = m.ok("find_widgets", json!({"prefix": "options.tool.multi_cut."})).to_string();
    assert!(found.contains("options.tool.multi_cut.error"), "{found}");
}

#[test]
fn commands_are_listed_briefly_or_in_detail() {
    let mut m = Mcp::small();
    let all = m.ok("list_commands", json!({}));
    let of = |v: &Value, id: &str| v.as_array().unwrap().iter().find(|c| c["id"] == id).unwrap().clone();
    let brief = of(&all, "create.box");
    assert!(brief["help"].is_null() && brief["params"].as_array().unwrap().contains(&json!("width")));
    let detail = of(&m.ok("list_commands", json!({"prefix": "create."})), "create.box");
    assert_eq!(detail["params"][0]["kind"]["type"], "length");
}

#[test]
fn scenes_are_saved_opened_and_not_lost_by_accident() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("part.i7mesh");
    let mut m = Mcp::small();
    assert_eq!(m.ok("get_status", json!({}))["connected"], false);
    m.ok("run_command", json!({"command": "create.box", "params": {"width": "30 mm"}}));
    assert!(m.fails("save_scene", json!({})).contains("path"));
    for (tool, arguments) in
        [("new_scene", json!({})), ("open_scene", json!({"path": path})), ("launch", json!({})), ("close_app", json!({}))]
    {
        assert!(m.fails(tool, arguments).contains("unsaved changes"), "{tool}");
    }
    assert_eq!(m.ok("get_ui", json!({}))["windows"], json!([]), "no dialog is left behind");
    m.ok("save_scene", json!({"path": path}));
    assert_eq!(m.ok("get_status", json!({}))["dirty"], false);
    m.ok("run_command", json!({"command": "create.box"}));
    m.ok("save_scene", json!({}));
    m.ok("new_scene", json!({}));
    assert!(m.fails("save_scene", json!({"path": path})).contains("exists"));
    let status = m.ok("launch", json!({"file": path, "width": 800, "height": 600}));
    assert_eq!((&status["objects"], &status["file"]), (&json!(2), &json!(path)));
    assert_eq!(m.tool("screenshot", json!({}))["content"][1]["text"], "800 x 600 pixels");
    m.ok("new_scene", json!({}));
    m.ok("open_scene", json!({"path": path}));
    assert_eq!(m.ok("get_scene", json!({}))["nodes"].as_array().unwrap().len(), 2);
    assert_eq!(m.ok("close_app", json!({}))["connected"], false);
}

#[test]
fn a_program_that_ended_is_started_again() {
    let mut m = Mcp::small();
    m.ok("run_command", json!({"command": "file.quit"}));
    assert!(m.fails("get_scene", json!({})).contains("gone"));
    assert_eq!(m.ok("get_scene", json!({}))["nodes"], json!([]));
}

#[test]
fn a_launch_that_fails_leaves_the_running_copy_alone() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing.i7mesh");
    let mut m = Mcp::small();
    // With nothing running, the default still starts afterwards.
    let e = m.fails("launch", json!({"file": missing}));
    assert!(e.contains("missing.i7mesh") && e.contains("os error 2") && !e.contains("goes on"), "{e}");
    assert_eq!(m.ok("get_scene", json!({}))["nodes"], json!([]));

    let no_answer = if cfg!(unix) { "no i7mesh answers" } else { "needs a Unix system" };
    m.ok("run_command", json!({"command": "create.box"}));
    for (tool, arguments, why) in [
        ("launch", json!({"file": missing, "discard": true}), "os error 2"),
        ("launch", json!({"width": 0, "height": 0, "discard": true}), "--size takes WxH from 64 to 16384, not '0x0'"),
        ("launch", json!({"scale": 99, "discard": true}), "bad --scale '99'"),
        ("launch", json!({"scale": "abc", "discard": true}), "scale must be a number"),
        ("launch", json!({"adapter": "bogus", "discard": true}), "adapter must be one of"),
        ("attach", json!({"socket": dir.path().join("nope"), "discard": true}), no_answer),
    ] {
        let e = m.fails(tool, arguments);
        assert!(e.contains(why), "{e}");
        let status = m.ok("get_status", json!({}));
        assert_eq!((&status["kind"], &status["objects"], &status["dirty"]), (&json!("private"), &json!(1), &json!(true)), "{e}");
    }
    assert_eq!(m.tool("screenshot", json!({}))["content"][1]["text"], "1000 x 700 pixels", "the same window");
}

#[test]
fn what_an_agent_chose_ends_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("part.i7mesh");
    let mut m = Mcp::small();
    m.ok("run_command", json!({"command": "create.box"}));
    m.ok("save_scene", json!({"path": path}));
    assert_eq!(m.ok("launch", json!({"file": path}))["objects"], 1);
    m.ok("close_app", json!({}));
    assert_eq!(m.ok("get_scene", json!({}))["nodes"], json!([]), "after close_app comes an empty scene");

    // The file goes away, and then the program that had it open.
    m.ok("launch", json!({"file": path}));
    std::fs::remove_file(&path).unwrap();
    m.ok("run_command", json!({"command": "file.quit", "params": {"discard": true}}));
    assert!(m.fails("get_scene", json!({})).contains("gone"));
    let e = m.fails("get_scene", json!({}));
    assert!(e.contains("os error 2") && e.contains("default settings"), "{e}");
    assert_eq!(m.ok("get_scene", json!({}))["nodes"], json!([]));
}

#[test]
fn a_relaunch_keeps_the_settings_of_the_copy_before() {
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("profile.json");
    let mut m = Mcp::new(&["--size", "1000x700", "--profile", profile.to_str().unwrap()]);
    m.ok("run_command", json!({"command": "keys.bind", "params": {"keys": "Ctrl+Alt+K", "command": "create.box"}}));
    m.ok("launch", json!({}));
    m.ok("key", json!({"key": "K", "modifiers": ["ctrl", "alt"]}));
    assert_eq!(m.ok("get_scene", json!({}))["nodes"].as_array().unwrap().len(), 1);
}

#[cfg(unix)]
#[test]
fn it_joins_a_running_program_and_leaves_it_running() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("control");
    let mut m = Mcp::new(&[]);
    assert!(m.fails("attach", json!({"socket": path})).contains("no i7mesh answers"));
    let mut program = Command::new(env!("CARGO_BIN_EXE_i7mesh"))
        .args(["--headless", "--control", &format!("unix:{}", path.display())])
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let ready = |p: &Path| std::os::unix::net::UnixStream::connect(p).is_ok();
    assert!((0..200).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(50));
        ready(&path)
    }));
    let status = m.ok("attach", json!({"socket": path}));
    assert_eq!((&status["kind"], &status["connected"]), (&json!("attached"), &json!(true)));
    m.ok("run_command", json!({"command": "create.box"}));
    // Unsaved work is no obstacle: it stays where it is.
    m.ok("close_app", json!({}));
    assert_eq!(m.ok("attach", json!({"socket": path}))["objects"], 1);
    m.ok("run_command", json!({"command": "file.quit", "params": {"discard": true}}));
    assert!(program.wait().unwrap().success());
    // No private copy takes its place unasked. close_app ends the wait for it.
    assert!(m.fails("get_scene", json!({})).contains("lost"));
    for _ in 0..2 {
        assert!(m.fails("get_scene", json!({})).contains("close_app"));
    }
    m.ok("close_app", json!({}));
    assert_eq!(m.ok("get_scene", json!({}))["nodes"], json!([]));
    assert!(!path.exists(), "the socket is removed");
}

#[test]
fn garbage_between_requests_does_not_end_the_server() {
    let mut m = Mcp::small();
    m.input.as_mut().unwrap().write_all(b"\xff\xfe garbage\n").unwrap();
    let mut line = String::new();
    m.output.read_line(&mut line).unwrap();
    let r: Value = serde_json::from_str(&line).unwrap();
    assert_eq!((&r["error"]["code"], &r["id"]), (&json!(-32700), &Value::Null));
    m.ok("run_command", json!({"command": "create.box"}));
}

#[test]
fn what_lies_under_a_window_is_not_clicked_or_typed_into() {
    let mut m = Mcp::small();
    m.ok("run_command", json!({"command": "create.box"}));
    m.ok("run_command", json!({"command": "window.options", "params": {"command": "create.torus"}}));
    let found = m.ok("find_widgets", json!({"prefix": "options.create.torus"}));
    let window = found.as_array().unwrap().iter().find(|w| w["kind"] == "window").unwrap()["rect"].clone();
    let part = |k: &str| window[k].as_f64().unwrap();
    // Down over the channel box.
    let to = m.ok("find_widgets", json!({"prefix": "channel.tx"}))[0]["rect"].clone();
    let from = json!({"x": part("x") + 30.0, "y": part("y") + 12.0});
    let to = json!({"x": to["x"].as_f64().unwrap() - 30.0, "y": to["y"].as_f64().unwrap() - 60.0});
    m.ok("pointer", json!({"action": "drag", "at": from, "to": to}));
    let found = m.ok("find_widgets", json!({"prefix": "channel.tx"}));
    assert_eq!(found[0]["covered_by"], "options.create.torus");
    for e in [
        m.fails("click_widget", json!({"widget": "channel.tx"})),
        m.fails("set_field", json!({"widget": "channel.tx", "text": "1 cm"})),
    ] {
        assert!(e.contains("covered by options.create.torus"), "{e}");
    }
    assert_eq!(m.ok("get_scene", json!({}))["nodes"][0]["translate"][0], 0.0);
}

#[test]
fn a_changed_file_is_replaced_only_on_request() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.i7mesh");
    let mut m = Mcp::small();
    m.ok("run_command", json!({"command": "create.box"}));
    m.ok("save_scene", json!({"path": path}));
    std::fs::write(&path, "written by somebody else").unwrap();
    m.ok("run_command", json!({"command": "create.box"}));
    for arguments in [json!({}), json!({"path": path})] {
        let e = m.fails("save_scene", arguments);
        assert!(e.contains("another program has changed the file") && e.contains("overwrite"), "{e}");
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "written by somebody else");
    // No question is left on the screen.
    m.ok("run_command", json!({"command": "create.box"}));
    m.ok("save_scene", json!({"overwrite": true}));
    assert_eq!(m.ok("get_scene", json!({}))["dirty"], false);
}

#[test]
fn a_dense_boolean_can_be_left_to_itself_and_stopped() {
    let mut m = Mcp::small();
    for (name, x) in [("A", "0 mm"), ("B", "4 mm")] {
        let size = json!({"name": name, "radius": "1 cm", "segments": 200, "rings": 120, "position": [x, "3 mm", "2 mm"]});
        m.ok("run_command", json!({"command": "create.sphere", "params": size}));
    }
    let union = |wait: bool| json!({"command": "mesh.boolean_union", "targets": {"nodes": ["A", "B"]}, "wait": wait});
    assert_eq!(m.ok("run_command", union(false))["pending"], true);
    assert_eq!(m.ok("get_ui", json!({}))["work"]["label"], "Union");
    let e = m.fails("run_command", union(true));
    assert!(e.contains("finish the current Union first"), "{e}");
    m.ok("run_command", json!({"command": "edit.cancel_work"}));
    assert_eq!(m.ok("get_ui", json!({}))["work"], Value::Null);
    let r = m.ok("run_command", union(true));
    assert_eq!((&r["changed"], &r["message"]), (&json!(true), &json!("Union: A with B")));
    assert_eq!(m.ok("get_scene", json!({}))["nodes"].as_array().unwrap().len(), 1);
}
