//! Interactive edits, drafts, repeat, options and the undo history.

mod common;
use common::{Scene, call, near};
use mesh_scene::{CommandError, SessionKind, Targets};
use serde_json::{Map, Value, json};

fn args(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

#[test]
fn every_command_answers_in_every_state_and_agrees_with_its_availability() {
    // Nothing selected, objects, each component mode. No parameters beyond the required ones.
    let states: [(&str, &[u64]); 5] = [("", &[]), ("nodes", &[]), ("vertices", &[1, 2]), ("edges", &[1, 2]), ("faces", &[1, 2])];
    let required = |id: &str| match id {
        "document.set_unit" => json!({"unit": "cm"}),
        "edit.rename" | "select.save_set" => json!({"name": "New"}),
        "select.load_set" | "select.delete_set" => json!({"name": "Old"}),
        "edit.reorder" => json!({"index": 0}),
        "edit.set_locked" => json!({"locked": true}),
        "edit.set_visible" => json!({"visible": false}),
        "edit_mesh.cut" => json!({"path": []}),
        "modify.set_pivot" => json!({"position": [0, 0, 0]}),
        "select.mode" => json!({"mode": "face"}),
        "select.set" => json!({"items": []}),
        "shape.set_param" => json!({"param": "width", "value": 0.05}),
        "transform.edit_channel" => json!({"channel": "tx", "value": "+=1"}),
        _ => json!({}),
    };
    let ids: Vec<&'static str> = Scene::new().0.specs().map(|s| s.id).collect();
    for (kind, picked) in states {
        for id in &ids {
            let mut s = Scene::new();
            s.create("A", json!({}));
            s.run("select.save_set", json!({"name": "Old"}));
            s.create("B", json!({"position": [0.1, 0, 0]}));
            match kind {
                "" => {
                    s.run("select.clear", json!({}));
                }
                "nodes" => s.select(&["A", "B"]),
                _ => s.pick("A", kind, picked),
            }
            let available = s.0.availability(id);
            let result = s.try_run(id, required(id));
            match (&available.reason, &result) {
                (Some(why), Err(e)) => assert_eq!(why.to_lowercase(), e.to_string().to_lowercase(), "{id} with {kind}"),
                // Commands that only find nothing to do say so without failing.
                (Some(why), Ok(o)) => assert!(!o.changed, "{id} with {kind} ran although: {why}"),
                (None, Err(e)) => {
                    // Geometry may still refuse this particular input, but never as "not implemented".
                    let fine = !matches!(e.code(), "unavailable" | "bad_parameter" | "unknown_command")
                        || (*id == "edit_mesh.cut" && e.code() == "bad_parameter");
                    assert!(fine, "{id} with {kind}: {e}");
                }
                (None, Ok(o)) => assert!(!o.message.is_empty(), "{id} says what it did"),
            }
        }
    }
}

#[test]
fn drags_block_other_commands_and_say_which() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    s.0.begin_session(SessionKind::Drag, call("transform.move", json!({}))).unwrap();
    for id in ["create.box", "edit.undo", "select.clear"] {
        let why = s.0.availability(id).reason.unwrap();
        assert_eq!(why, "finish the current Move first, or cancel it with Escape");
        assert_eq!(s.0.run(&call(id, json!({}))).unwrap_err().to_string(), why);
    }
    assert!(matches!(s.0.undo(), Err(CommandError::Busy(_))), "undo does not pull the ground away");
    assert!(matches!(s.0.begin_session(SessionKind::Drag, call("transform.move", json!({}))), Err(CommandError::Busy(_))));
    s.0.cancel_session();
    s.0.undo().unwrap();
}

#[test]
fn an_invalid_step_can_be_corrected_or_cancelled() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    let start = s.0.committed().doc.clone();
    s.0.begin_session(SessionKind::Drag, call("transform.scale", json!({}))).unwrap();
    assert!(s.0.update_session(args(json!({"factor": [0, 1, 1]}))).is_err());
    assert!(s.0.commit_session().is_err());
    s.0.update_session(args(json!({"factor": [3, 1, 1]}))).unwrap();
    near(s.node("A").transform.scale, [3.0, 1.0, 1.0]);
    assert!(s.0.committed().doc.same_as(&start), "nothing is published before the commit");
    s.0.cancel_session();
    assert!(s.doc().same_as(&start));
    assert!(s.0.commit_session().is_err() && s.0.update_session(Map::new()).is_err());
    // A drag that comes back to the start leaves no entry.
    let n = s.0.history().len();
    s.0.begin_session(SessionKind::Drag, call("transform.move", json!({"delta": [1, 0, 0]}))).unwrap();
    s.0.update_session(args(json!({"delta": [0, 0, 0]}))).unwrap();
    assert!(!s.0.commit_session().unwrap().changed);
    assert_eq!(s.0.history().len(), n);
}

#[test]
fn a_draft_follows_the_selection() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    s.create("B", json!({"position": [0.1, 0, 0]}));
    s.select(&["A"]);
    let p = json!({"translate": [0.1, 0, 0]});
    s.0.begin_session(SessionKind::Draft, call("edit.duplicate_special", p)).unwrap();
    assert_eq!((s.doc().node_count(), s.selected()), (3, vec!["A".to_owned()]), "the selection stays the user's");
    s.0.run(&call("select.set", json!({"items": {"nodes": ["B"]}}))).unwrap();
    assert_eq!((s.doc().node_count(), s.selected()), (3, vec!["B".to_owned()]));
    near(s.world("B1").translation, [0.2, 0.0, 0.0]);
    let copy = s.0.run(&call("select.set", json!({"items": {"nodes": ["B1"]}}))).unwrap_err().to_string();
    assert_eq!(copy, "This is only a preview of Duplicate Special; apply it first");
    s.0.run(&call("select.clear", json!({}))).unwrap();
    assert_eq!(s.0.session().unwrap().error().unwrap().to_string(), "Select an object");
    assert_eq!(s.doc().node_count(), 2);
    s.0.run(&call("select.set", json!({"items": {"nodes": ["A", "B"]}}))).unwrap();
    assert_eq!(s.0.commit_session().unwrap().message, "Duplicate special 2 objects");
    assert_eq!((s.tree(), s.selected()), (["A", "B", "A1", "B1"].map(str::to_owned).to_vec(), vec!["A1".into(), "B1".into()]));

    // Other faces, another mode.
    s.pick("A", "faces", &[1]);
    s.0.begin_session(SessionKind::Draft, call("edit_mesh.extrude", json!({}))).unwrap();
    let extruded = s.doc().mesh_of(s.id("A")).unwrap().clone();
    s.0.run(&call("select.set", json!({"items": {"nodes": ["A"], "faces": [2]}}))).unwrap();
    assert_eq!(s.components(), [2]);
    assert_ne!(**s.doc().mesh_of(s.id("A")).unwrap(), *extruded, "the other face is pulled now");
    let new = extruded.faces().iter().map(|f| f.id.0).max().unwrap();
    let wall = s.0.run(&call("select.set", json!({"items": {"nodes": ["A"], "faces": [new]}}))).unwrap_err();
    assert_eq!(wall.to_string(), "This is only a preview of Extrude; apply it first");
    s.0.run(&call("select.mode", json!({"mode": "edge"}))).unwrap();
    assert_eq!(s.0.session().unwrap().error().unwrap().to_string(), "Select faces");
    assert_eq!(s.doc().mesh_of(s.id("A")).unwrap().faces().len(), 6);
}

#[test]
fn a_draft_with_explicit_targets_keeps_them() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    s.create("B", json!({}));
    let a = Targets { nodes: vec!["A".into()], ..Targets::default() };
    let p = json!({"translate": [0.1, 0, 0]});
    s.0.begin_session(SessionKind::Draft, call("edit.duplicate_special", p).on(a.clone())).unwrap();
    s.0.run(&call("select.clear", json!({}))).unwrap();
    assert!(s.0.availability("edit.duplicate_special").enabled, "judged by its targets");
    assert!(!s.0.availability("edit.delete").enabled, "the preview is not something to work on");
    s.0.run(&call("edit.delete", json!({})).on(a)).unwrap();
    assert_eq!(s.0.session().unwrap().error().unwrap().to_string(), "What this was opened for has been deleted");
    s.0.undo().unwrap();
    assert_eq!(s.0.commit_session().unwrap().message, "Duplicate special 1 object", "undo brings the target back");
    assert_eq!(s.tree(), ["A", "B", "A1"]);
}

#[test]
fn creating_does_not_depend_on_what_was_selected() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    s.0.begin_session(SessionKind::Draft, call("create.box", json!({"name": "New"}))).unwrap();
    s.0.undo().unwrap();
    assert_eq!((s.tree(), s.0.session().unwrap().error()), (vec!["New".to_owned()], None));
    s.0.commit_session().unwrap();
    assert_eq!((s.tree(), s.selected()), (vec!["New".to_owned()], vec!["New".to_owned()]));
}

#[test]
fn undo_walks_through_a_long_edit_and_back() {
    let mut s = Scene::new();
    let mut states = vec![s.0.committed().clone()];
    for (command, params) in [
        ("create.box", json!({"name": "A", "sub_width": 3})),
        ("create.box", json!({"name": "B", "position": [0.1, 0, 0]})),
        ("edit.duplicate", json!({"linked": true})),
        ("transform.move", json!({"delta": [0.1, 0, 0]})),
        ("edit.repeat_duplicate", json!({})),
        ("edit.group", json!({})),
        ("transform.rotate", json!({"angle": 30})),
        ("modify.freeze", json!({})),
        ("select.save_set", json!({"name": "g"})),
        ("edit.hide", json!({})),
        ("edit.show_last_hidden", json!({})),
        ("edit.ungroup", json!({})),
        ("modify.bake_in_place", json!({})),
        ("edit.delete", json!({})),
    ] {
        assert!(s.run(command, params).changed, "{command}");
        states.push(s.0.committed().clone());
    }
    for want in states.iter().rev().skip(1) {
        s.0.undo().unwrap();
        assert!(s.doc().same_as(&want.doc) && s.0.selection() == &want.selection);
    }
    assert_eq!(s.0.undo().unwrap_err().to_string(), "Nothing to undo");
    for want in &states[1..] {
        s.0.redo().unwrap();
        assert!(s.doc().same_as(&want.doc) && s.0.selection() == &want.selection);
    }
    // A new edit drops what was undone.
    s.0.undo().unwrap();
    s.run("create.box", json!({}));
    assert!(!s.0.availability("edit.redo").enabled);
}

#[test]
fn saving_state_follows_undo() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    s.0.mark_saved();
    s.run("edit.hide", json!({}));
    assert!(s.0.is_dirty());
    s.0.undo().unwrap();
    assert!(!s.0.is_dirty());
    s.0.undo().unwrap();
    assert!(s.0.is_dirty(), "older than the file is also different");
    s.0.redo().unwrap();
    assert!(!s.0.is_dirty());
}

#[test]
fn repeat_runs_on_the_new_selection_with_the_same_values() {
    let mut s = Scene::new();
    assert!(!s.0.availability("edit.repeat_last").enabled);
    s.create("A", json!({}));
    s.create("B", json!({}));
    s.run("transform.move", json!({"delta": [0.1, 0, 0]}));
    s.select(&["A"]);
    s.run("edit.repeat_last", json!({}));
    near(s.world("A").translation, [0.1, 0.0, 0.0]);
    // Undo and selecting are not what repeat means.
    s.0.undo().unwrap();
    s.run("edit.repeat_last", json!({}));
    near(s.world("A").translation, [0.1, 0.0, 0.0]);
}

#[test]
fn undo_history_is_bounded() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    for _ in 0..250 {
        s.0.run(&call("transform.move", json!({"delta": [0.001, 0, 0]}))).unwrap();
    }
    assert_eq!(s.0.history().len(), 200);
}
