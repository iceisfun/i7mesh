//! Tests that go through everything there is: all commands in all kinds of selection, all menus, and
//! long runs of random input. They know nothing about the commands, so new ones are covered at once.

mod common;
use common::App;
use mesh_control::{CommandDto, ParamDto, WidgetDto};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// Something acceptable for a parameter that has no default.
fn example(command: &str, p: &ParamDto) -> Option<Value> {
    let named = |name: &str| p.name == name;
    Some(match p.kind["type"].as_str()? {
        "length" => json!(0.005),
        "angle" => json!(30),
        "integer" => json!(1),
        "number" => json!(0.5),
        "bool" => json!(true),
        "choice" => p.kind["choices"][0].clone(),
        "point" | "vector" | "angles" => json!([0.001, 0.002, 0.003]),
        "text" if named("command") => json!("create.box"),
        "text" if named("menu") => json!("create"),
        "text" if named("keys") => json!("Ctrl+Alt+K"),
        "text" if command == "transform.edit_channel" => json!(if named("channel") { "tx" } else { "5 mm" }),
        "text" if command == "shape.set_param" => json!(if named("param") { "width" } else { "5 mm" }),
        "text" => json!("Example"),
        _ if command == "shape.set_param" => json!(0.005),
        "json" if named("items") => json!({"nodes": ["Box1"]}),
        "json" if command == "options.set" => json!({"width": 0.03}),
        _ => return None,
    })
}

fn arguments(c: &CommandDto) -> Option<Map<String, Value>> {
    // Optional in general, because the dialogs fill them in, but nothing happens without them.
    let wanted = |p: &&ParamDto| p.required || (c.id.starts_with("shelf.") && p.name == "index");
    c.params.iter().filter(wanted).map(|p| Some((p.name.clone(), example(&c.id, p)?))).collect()
}

/// Two boxes, one of them moved and turned, with this selected. In a `live` state the second cuts the first.
fn prepare(app: &mut App, state: &str) {
    let (live, state) = state.strip_prefix("live ").map_or((false, state), |s| (true, s));
    app.run("file.new", json!({"discard": true}));
    app.run("create.box", json!({"sub_width": 2, "sub_height": 2, "sub_depth": 2}));
    app.run("create.box", json!({"position": [0.05, 0.01, 0], "sub_width": 2}));
    app.run("transform.rotate", json!({"axis": [0, 1, 0], "angle": 30}));
    let boxes = json!(["Box1", "Box2"]);
    if live {
        app.run("transform.set", json!({"translate": [0.01, 0.01, 0]}));
        live_boolean(app);
    }
    match state {
        "nothing" => drop(app.run("select.clear", json!({}))),
        "one object" => {}
        "two objects" => drop(app.run("select.set", json!({"items": {"nodes": boxes}}))),
        kind => {
            app.run("select.set", json!({"items": {"nodes": ["Box1"]}}));
            app.run("select.mode", json!({"mode": kind}));
            // Two neighbours, so that commands on regions and pairs have something to do.
            let mesh = app.mesh("Box1");
            let ids: Vec<u64> = match kind {
                "vertex" => mesh.edges[0].vertices.to_vec(),
                "edge" => {
                    mesh.edges.iter().filter(|e| e.vertices.contains(&mesh.edges[0].vertices[0])).take(2).map(|e| e.id).collect()
                }
                _ => vec![mesh.faces[0].id, mesh.faces[1].id],
            };
            let plural = if kind == "vertex" { "vertices".to_owned() } else { format!("{kind}s") };
            app.run("select.set", json!({"items": {"nodes": ["Box1"], plural: ids}}));
        }
    }
}

/// What some commands build on. Refusals are fine: not every state allows it.
fn lead_in(app: &mut App, command: &str) {
    let (first, params) = match command {
        "edit.redo" => ("edit.undo", json!({})),
        "edit.repeat_duplicate" => ("edit.duplicate", json!({})),
        "edit.ungroup" => ("edit.group", json!({})),
        "select.load_set" | "select.delete_set" => ("select.save_set", json!({"name": "Example"})),
        "select.back" => ("select.clear", json!({})),
        "select.forward" => {
            app.run("select.clear", json!({}));
            ("select.back", json!({}))
        }
        "shelf.pin" | "shelf.remove" | "shelf.move" => ("shelf.reset", json!({})),
        "select.border" | "edit_mesh.extrude_edges" | "edit_mesh.fill_hole" => return some_edges(app, 1, true),
        "mesh.boolean_intersection" => {
            // The boxes stand apart; what they share would be nothing.
            let params = json!({"translate": [0.01, 0.01, 0]});
            app.ok("command.run", json!({"command": "transform.set", "params": params, "targets": {"nodes": ["Box2"]}}));
            return;
        }
        "mesh.boolean_kind" | "mesh.boolean_release" | "mesh.boolean_bake" | "select.cut_faces" | "select.boolean_partner" => {
            return live_boolean(app);
        }
        "mesh.boolean_update" => {
            live_boolean(app);
            app.0.shell_mut().engine_mut().hold_work(true);
            let params = json!({"translate": [0.02, 0.01, 0]});
            let call = json!({"command": "transform.set", "params": params, "targets": {"nodes": ["Box2"]}, "wait": false});
            let _ = app.call("command.run", call);
            app.run("edit.cancel_work", json!({}));
            app.0.shell_mut().engine_mut().hold_work(false);
            return;
        }
        "edit.cancel_work" => {
            app.0.shell_mut().engine_mut().hold_work(true);
            let call = json!({"command": "mesh.boolean_union", "targets": {"nodes": ["Box1", "Box2"]}, "wait": false});
            let _ = app.call("command.run", call);
            return;
        }
        "select.rim" => {
            // A plain box has none.
            app.run("create.cylinder", json!({"name": "Round"}));
            let edge = app.mesh("Round").edges[0].id;
            app.run("select.set", json!({"items": {"nodes": ["Round"], "edges": [edge]}}));
            return;
        }
        "edit_mesh.bridge" => return some_edges(app, 2, true),
        "edit_mesh.insert_loop" | "edit_mesh.slide_edge" => return some_edges(app, 1, false),
        _ => return,
    };
    let _ = app.call("command.run", json!({"command": first, "params": params}));
}

/// Box2 cuts Box1, and is selected if anything is.
fn live_boolean(app: &mut App) {
    let call = json!({"command": "mesh.boolean_difference", "params": {"live": true}, "targets": {"nodes": ["Box1", "Box2"]}});
    app.ok("command.run", call);
}

/// Selects edges of one face of Box1 that do not touch. Open ones: that face is gone.
fn some_edges(app: &mut App, count: usize, open: bool) {
    let mesh = app.mesh("Box1");
    let face = &mesh.faces[0];
    let own: Vec<_> = mesh.edges.iter().filter(|e| e.vertices.iter().all(|v| face.vertices.contains(v))).collect();
    let apart = own.iter().filter(|e| !e.vertices.iter().any(|v| own[0].vertices.contains(v)));
    let edges: Vec<u64> = std::iter::once(&own[0]).chain(apart).take(count).map(|e| e.id).collect();
    if open {
        app.run("select.mode", json!({"mode": "face"}));
        app.run("select.set", json!({"items": {"nodes": ["Box1"], "faces": [face.id]}}));
        app.run("edit.delete", json!({}));
    }
    app.run("select.mode", json!({"mode": "edge"}));
    app.run("select.set", json!({"items": {"nodes": ["Box1"], "edges": edges}}));
}

/// Leaves a text field and closes whatever the command opened.
fn tidy(app: &mut App) {
    if app.ui().text_focus {
        app.key("Escape", &[]);
    }
    for _ in 0..8 {
        let windows = app.ui().windows;
        let Some(w) = windows.last() else { return };
        if let Some(menu) = w.strip_prefix("palette.") {
            app.run("window.tear_off", json!({"menu": menu}));
        } else if let Some(close) = ["close", "cancel"].iter().map(|b| format!("{w}.{b}")).find(|b| app.find(b).is_some()) {
            app.click(&close);
        } else {
            app.key("Escape", &[]);
        }
    }
    panic!("these windows do not close: {:?}", app.ui().windows);
}

/// Runs all commands in one state. Returns those that worked, why the others refused, and what went wrong.
fn sweep(all: &[CommandDto], state: &str) -> (BTreeSet<String>, BTreeMap<String, String>, Vec<String>) {
    let mut app = App::new();
    let (mut worked, mut refused, mut problems) = (BTreeSet::new(), BTreeMap::new(), Vec::new());
    for c in all.iter().filter(|c| c.implemented && !NOT_ALONE.contains(&c.id.as_str())) {
        let Some(params) = arguments(c) else { continue };
        prepare(&mut app, state);
        lead_in(&mut app, &c.id);
        let before = app.content();
        let steps = app.history().undo.len();
        let mut problem = |text: String| problems.push(format!("{} with {state}: {text}", c.id));
        match app.call("command.run", json!({"command": c.id, "params": params})) {
            Ok(_) => drop(worked.insert(c.id.clone())),
            Err(e) => {
                if e.message.is_empty() || matches!(e.code.as_str(), "internal" | "unknown_command") {
                    problem(e.to_string());
                }
                if app.content() != before {
                    problem(format!("changed the scene although it failed with {e}"));
                }
                refused.insert(c.id.clone(), e.to_string());
            }
        }
        app.0.shell_mut().engine_mut().hold_work(false);
        tidy(&mut app);
        let after = app.content();
        if after.1.iter().flat_map(|m| &m.vertices).any(|v| v.position.iter().any(|x| !x.is_finite())) {
            problem("made a vertex without a place".into());
        }
        if c.id == "file.new" || c.id == "edit.redo" {
            continue;
        }
        match app.history().undo.len().checked_sub(steps) {
            Some(0) if after == before => {}
            // The result that was called off before. It belongs to the step that made it necessary.
            Some(0) if c.id == "mesh.boolean_update" => {}
            Some(0) => problem("changed the scene without an undo entry".into()),
            Some(1) => {
                app.run("edit.undo", json!({}));
                if app.content() != before {
                    problem("undo does not restore the scene".into());
                }
                app.run("edit.redo", json!({}));
                if app.content() != after {
                    problem("redo gives another scene".into());
                }
            }
            n => problem(format!("made {n:?} undo entries")),
        }
    }
    (worked, refused, problems)
}

/// Undo is used on every other command. Deleting a recovered copy needs a crash before it, and updates
/// a server; `updates.rs` has one.
const NOT_ALONE: &[&str] = &[
    "edit.undo",
    "file.quit",
    "file.discard_recovered",
    "help.check_updates",
    "help.install_update",
    "help.cancel_update",
    "help.restart",
];

#[test]
fn every_command_works_or_says_why_not_and_undo_restores_everything() {
    let all: Vec<CommandDto> = App::new().get("command.list", json!({}));
    let states = [
        "nothing",
        "one object",
        "two objects",
        "vertex",
        "edge",
        "face",
        "live one object",
        "live two objects",
        "live edge",
        "live face",
    ];
    let results: Vec<_> = std::thread::scope(|s| {
        let runs = states.map(|state| {
            let all = &all;
            s.spawn(move || sweep(all, state))
        });
        runs.into_iter().map(|r| r.join().unwrap()).collect()
    });
    let problems: Vec<_> = results.iter().flat_map(|r| r.2.clone()).collect();
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
    // Refused in every state: either broken, or this test has to learn how to call it.
    let never: Vec<_> = all
        .iter()
        .filter(|c| c.implemented && arguments(c).is_some() && !NOT_ALONE.contains(&c.id.as_str()))
        .filter(|c| results.iter().all(|r| !r.0.contains(&c.id)))
        .map(|c| (c.id.as_str(), results.iter().filter_map(|r| r.1.get(&c.id)).collect::<BTreeSet<_>>()))
        .collect();
    assert!(never.is_empty(), "these never ran: {never:?}");
    let unknown: Vec<_> = all.iter().filter(|c| c.implemented && arguments(c).is_none()).map(|c| c.id.as_str()).collect();
    println!("not tried, for lack of an example of a parameter: {unknown:?}");
}

#[test]
fn every_menu_opens_and_every_disabled_entry_says_why() {
    let mut app = App::new();
    let start = app.screenshot(json!({}));
    let menus: Vec<WidgetDto> = app.get("ui.widgets", json!({"prefix": "menu."}));
    assert!(menus.len() >= 10, "{menus:?}");
    let mut items = 0;
    for m in menus {
        app.click(&m.id);
        let subs: Vec<WidgetDto> = app.get("ui.widgets", json!({"prefix": "menu."}));
        let mut check = |app: &mut App| {
            let shown: Vec<WidgetDto> = app.get("ui.widgets", json!({"prefix": "item."}));
            for w in &shown {
                assert!(!w.label.is_empty() && w.enabled == w.reason.is_none(), "{w:?}");
                assert!(w.rect.y + w.rect.height <= 880.0 && w.rect.x + w.rect.width <= 1400.0, "off the window: {w:?}");
            }
            items += shown.len();
            shown.len()
        };
        let own = check(&mut app);
        assert!(own > 0, "{} is empty", m.id);
        assert!(common::difference(&start, &app.screenshot(json!({}))) > 1000, "{} is not drawn", m.id);
        for sub in subs.iter().filter(|s| s.rect.y > m.rect.y + m.rect.height) {
            app.click(&sub.id);
            check(&mut app);
        }
        for _ in 0..3 {
            app.key("Escape", &[]);
        }
        app.pointer(json!({"action": "move", "at": {"x": 700, "y": 875}}));
        let left: Vec<WidgetDto> = app.get("ui.widgets", json!({"prefix": "item."}));
        assert!(left.is_empty(), "{} stays open: {left:?}", m.id);
    }
    assert!(items > 100, "{items}");
    assert_eq!(app.history().undo.len(), 0);
}

/// Clicks through every menu, presses every key and every shelf button, as a user would find them, in
/// one state. (All commands in all states are the job of `sweep`.) What can be clicked does something and says so; what cannot, says why and does nothing.
fn try_controls(state: &str) -> (usize, Vec<String>, Vec<String>) {
    let mut app = App::new();
    let (mut worked, mut refused, mut problems) = (0, Vec::new(), Vec::new());
    // Only what is not as it was is set up again, which saves most of the drawing.
    let mut fresh = None;
    let mut reset = |app: &mut App| {
        app.pointer(json!({"action": "move", "at": {"widget": "pane.persp", "anchor": [0.02, 0.02]}}));
        let now = |app: &mut App| {
            let ui = app.ui();
            let display: Vec<_> = ui.panes.iter().map(|p| (p.rect, p.display.clone())).collect();
            (app.history(), app.selection(), app.scene().dirty, ui.tool, ui.maximized, display)
        };
        // Something else in the status line, so that the same message again counts as an answer.
        let clean = |app: &mut App| (0..2).for_each(|_| drop(app.run("window.tear_off", json!({"menu": "help"}))));
        if fresh.is_some() && fresh == Some(now(app)) {
            return clean(app);
        }
        app.run("file.new", json!({"discard": true}));
        for command in ["shelf.reset", "keys.reset", "preferences.reset", "tool.select", "layout.four"] {
            app.run(command, json!({}));
        }
        for (panel, part) in [("shelf", "shelf.tab.0"), ("toolbox", "tool.select"), ("outliner", "panel.outliner.filter")] {
            if app.find(part).is_none() {
                app.run("panel.toggle", json!({"panel": panel}));
            }
        }
        prepare(app, state);
        fresh = Some(now(app));
        clean(app);
    };
    let ids = |app: &mut App, prefix: &str| -> Vec<WidgetDto> { app.get("ui.widgets", json!({"prefix": prefix})) };

    // The way to each control: what to click before it, then the control.
    let mut ways: Vec<Vec<String>> = Vec::new();
    reset(&mut app);
    let tops = ids(&mut app, "menu.");
    for top in &tops {
        app.click(&top.id);
        let inside = |w: &WidgetDto| w.rect.y > top.rect.y + top.rect.height;
        let mut own: Vec<String> = ids(&mut app, "item.").into_iter().chain(ids(&mut app, "option.")).map(|w| w.id).collect();
        for sub in ids(&mut app, "menu.").into_iter().filter(inside) {
            app.click(&sub.id);
            let more = ids(&mut app, "item.").into_iter().chain(ids(&mut app, "option.")).map(|w| w.id);
            ways.extend(more.filter(|w| !own.contains(w)).map(|w| vec![top.id.clone(), sub.id.clone(), w]));
        }
        ways.extend(own.drain(..).map(|w| vec![top.id.clone(), w]));
        for _ in 0..3 {
            app.key("Escape", &[]);
        }
    }
    for tab in ids(&mut app, "shelf.tab.") {
        app.click(&tab.id);
        let n = tab.id.rsplit('.').next().unwrap().to_owned();
        ways.extend(ids(&mut app, &format!("shelf.{n}.")).into_iter().map(|b| vec![tab.id.clone(), b.id]));
    }
    ways.extend(ids(&mut app, "tool.").into_iter().chain(ids(&mut app, "status.mode.")).map(|w| vec![w.id]));
    ways.extend(ids(&mut app, "status.snap.").into_iter().map(|w| vec![w.id]));
    assert!(ways.len() > 200, "{}", ways.len());

    for way in ways {
        // Quitting is tried by the tests of the window.
        if way.iter().any(|w| w == "item.file.quit") {
            continue;
        }
        reset(&mut app);
        let (last, before) = way.split_last().unwrap();
        before.iter().for_each(|w| app.click(w));
        let Some(w) = app.find(last) else {
            problems.push(format!("{way:?} is gone"));
            continue;
        };
        let start = (app.content(), app.history(), app.ui());
        app.click(last);
        let end = (app.content(), app.history(), app.ui());
        if w.enabled {
            if end.2.status.level == "info" {
                worked += 1;
            } else {
                refused.push(format!("{last}: {}", end.2.status.message));
            }
            if end.2.status.message.is_empty() || end.2.status == start.2.status && end.2.windows == start.2.windows {
                problems.push(format!("{way:?} says nothing: {:?}", end.2.status));
            }
        } else if w.reason.is_none_or(|r| r.is_empty()) || end.0 != start.0 || end.1 != start.1 {
            problems.push(format!("{way:?} is disabled without a reason, or works anyway"));
        }
        tidy(&mut app);
    }

    // Keys of the default map.
    let commands: Vec<CommandDto> = app.get("command.list", json!({}));
    for (c, keys) in commands.iter().flat_map(|c| c.shortcuts.iter().map(move |k| (c, k))) {
        reset(&mut app);
        let (how, keys) = keys.rsplit_once(' ').unwrap_or(("", keys));
        if how == "Hold" {
            // It lights a button, changes the tool or opens a window, and only for as long as it is down.
            let look = |app: &mut App| (app.widget("status.tool"), app.ui().windows);
            let before = look(&mut app);
            app.ok("ui.key", json!({"key": keys, "action": "press"}));
            app.ok("ui.step", json!({"frames": 30, "seconds": 0.02}));
            let during = look(&mut app);
            app.ok("ui.key", json!({"key": keys, "action": "release"}));
            if during == before || look(&mut app) != before {
                problems.push(format!("holding {keys} for {}: {before:?} {during:?}", c.id));
            }
            continue;
        }
        let mut parts: Vec<String> = keys.split('+').map(str::to_lowercase).collect();
        let key = keys.rsplit('+').next().unwrap();
        parts.pop();
        let enabled = app.get::<Vec<CommandDto>>("command.list", json!({"prefix": c.id})).remove(0).enabled;
        let (start, before) = (app.ui(), (app.content(), app.history().undo));
        app.ok("ui.key", json!({"key": key, "modifiers": parts}));
        let end = app.ui();
        let silent = end.status == start.status && end.windows == start.windows;
        // One of the shading keys names a mode that does not exist yet.
        let fails = enabled && end.status.level != "info" && !end.status.message.contains("not implemented");
        if silent || end.status.message.is_empty() || fails {
            problems.push(format!("{keys} for {}: {:?}", c.id, end.status));
        } else if !enabled && (app.content(), app.history().undo) != before {
            problems.push(format!("{keys} works although {} is disabled", c.id));
        }
        worked += usize::from(enabled);
        tidy(&mut app);
    }
    (worked, refused, problems)
}

#[test]
fn every_menu_item_key_and_shelf_button_works_or_says_why_not() {
    let states = ["nothing", "two objects", "face"];
    let results: Vec<_> = std::thread::scope(|s| {
        let running: Vec<_> = states.iter().map(|state| s.spawn(|| try_controls(state))).collect();
        running.into_iter().map(|r| r.join().unwrap()).collect()
    });
    let mut problems = Vec::new();
    for (state, (worked, refused, wrong)) in states.iter().zip(results) {
        println!("{state}: {worked} worked; refused: {refused:#?}");
        assert!(worked > 100, "{state}: only {worked} worked");
        problems.extend(wrong.into_iter().map(|p| format!("{state}: {p}")));
    }
    assert!(problems.is_empty(), "{problems:#?}");
}

/// A small generator with a fixed start: the same input in every run.
struct Dice(u64);
impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
    fn pick<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.below(of.len())]
    }
}

#[test]
fn random_input_never_breaks_the_program_and_undoes_completely() {
    const KEYS: &[&str] = &[
        "Q",
        "W",
        "E",
        "R",
        "F",
        "A",
        "G",
        "Z",
        "P",
        "F8",
        "F9",
        "F10",
        "F11",
        "Space",
        "Escape",
        "Enter",
        "Delete",
        "ArrowUp",
        "ArrowDown",
        "Period",
        "Comma",
        "4",
        "5",
        "1",
        "3",
        "Plus",
        "Minus",
        "Tab",
        "Insert",
    ];
    // I7MESH_SEEDS=40 looks further than the default.
    let seeds = std::env::var("I7MESH_SEEDS").ok().and_then(|n| n.parse().ok()).unwrap_or(3);
    for seed in 1..=seeds {
        let mut app = App::new();
        let mut dice = Dice(0x9E37_79B9_7F4A_7C15 ^ (seed << 32_u64));
        app.run("create.box", json!({}));
        for step in 0..150 {
            let widgets: Vec<WidgetDto> = app.get("ui.widgets", json!({}));
            // Files of the machine that runs the test are none of its business.
            let safe = |w: &&WidgetDto| {
                let id = w.id.as_str();
                w.enabled
                    && w.covered_by.is_none()
                    && !["file", "recent", "quit"].iter().any(|s| id.contains(s))
                    && w.rect.width > 0.0
            };
            let safe: Vec<&WidgetDto> = widgets.iter().filter(safe).collect();
            let mods: &[&str] = dice.pick::<&[&str]>(&[&[], &[], &[], &["shift"], &["ctrl"], &["alt"]]);
            let spot = |d: &mut Dice| json!({"x": d.below(1400), "y": 110 + d.below(760)});
            let what = match dice.below(10) {
                0..=3 => {
                    let w = dice.pick(&safe).id.clone();
                    let button = dice.pick(&["left", "left", "left", "right"]);
                    json!(["ui.pointer", {"action": "click", "at": {"widget": w}, "button": button, "modifiers": mods}])
                }
                4 => json!(["ui.pointer", {"action": "click", "at": spot(&mut dice), "modifiers": mods}]),
                5 | 6 => {
                    let button = dice.pick(&["left", "left", "middle", "right"]);
                    let (at, to) = (spot(&mut dice), spot(&mut dice));
                    json!(["ui.pointer", {"action": "drag", "at": at, "to": to, "button": button, "modifiers": mods}])
                }
                7 => json!(["ui.scroll", {"at": spot(&mut dice), "lines": [0, dice.below(5) as i32 - 2]}]),
                // Ctrl with a letter may be a file command.
                _ => json!(["ui.key", {"key": dice.pick(KEYS), "modifiers": if mods == ["ctrl"] { &[] } else { mods }}]),
            };
            let r = app.call(what[0].as_str().unwrap(), what[1].clone());
            assert!(r.is_ok(), "seed {seed} step {step} {what}: {r:?}");
        }
        app.ok("session.cancel", json!({}));
        tidy(&mut app);
        for _ in 0..app.history().undo.len() {
            app.run("edit.undo", json!({}));
        }
        assert!(app.scene().nodes.is_empty(), "seed {seed}: undo leads back to the empty scene");
        app.screenshot(json!({}));
    }
}
