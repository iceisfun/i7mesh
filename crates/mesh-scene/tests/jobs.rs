//! Booleans on another thread: what may happen meanwhile, and what becomes of the result.

mod common;
use common::{Scene, call};
use mesh_core::memory::Memory;
use mesh_scene::{CommandError, CommandOutcome, JobId, SessionKind, Targets, WorkEvent};
use serde_json::{Map, json};
use std::time::{Duration, Instant};

const CUT: &str = "mesh.boolean_difference";

/// A plate and a pin through it, selected in this order, and a box far away. Jobs do not start.
fn held() -> Scene {
    let mut s = Scene::new();
    s.create("Plate", json!({"width": 4, "height": 1, "depth": 4}));
    s.create("Pin", json!({"width": 1, "height": 3, "depth": 1}));
    s.create("Far", json!({"position": [20, 0, 0]}));
    s.select(&["Plate", "Pin"]);
    s.0.hold_work(true);
    s
}
#[track_caller]
fn start(s: &mut Scene) -> JobId {
    let out = s.0.start(&call(CUT, json!({}))).unwrap();
    assert!(!out.changed, "{out:?}");
    out.pending.unwrap()
}
#[track_caller]
fn quick(s: &mut Scene, command: &str, on: &[&str], params: serde_json::Value) -> CommandOutcome {
    let t = Targets { nodes: on.iter().map(|n| (*n).to_owned()).collect(), ..Targets::default() };
    s.0.start(&call(command, params).on(t)).unwrap()
}
/// Lets the jobs run and returns how the only pending command ended.
#[track_caller]
fn end(s: &mut Scene) -> (JobId, Result<CommandOutcome, CommandError>) {
    s.0.hold_work(false);
    let mut all = s.0.finish(None);
    assert_eq!(all.len(), 1, "{all:?}");
    let WorkEvent { id, result, .. } = all.remove(0);
    (id, result)
}
fn volume(s: &Scene, name: &str) -> f64 {
    s.doc().mesh_of(s.id(name)).unwrap().stats().signed_volume
}
fn applied(s: &Scene) -> usize {
    s.0.history().iter().filter(|h| h.applied).count()
}

#[test]
fn other_commands_run_while_a_boolean_is_computed() {
    let mut s = held();
    let (steps, before) = (applied(&s), s.0.committed().clone());
    let id = start(&mut s);
    assert!(s.0.committed().doc.same_as(&before.doc) && applied(&s) == steps && s.0.poll().is_empty());
    let work = s.0.work().unwrap();
    assert_eq!((work.label.as_str(), work.step, work.of), ("Difference", 1, 1));
    // Neither of these touches what the boolean depends on.
    quick(&mut s, "transform.set", &["Far"], json!({"translate": [30, 0, 0]}));
    quick(&mut s, "edit.rename", &["Plate"], json!({"name": "Base"}));
    quick(&mut s, "edit.group", &["Base", "Pin"], json!({"name": "Both"}));
    quick(&mut s, "transform.set", &["Both"], json!({"translate": [0.1, 0.2, 0.3], "rotate": [10, 20, 30]}));
    assert!(s.0.work().is_some() && applied(&s) == steps + 4);
    let (ended, r) = end(&mut s);
    let r = r.unwrap();
    assert_eq!((ended, r.message.as_str(), r.changed, r.pending), (id, "Difference: Base minus Pin", true, None));
    assert!((volume(&s, "Base") - 15.0).abs() < 1e-9);
    assert_eq!(applied(&s), steps + 5, "one undo step");
    assert_eq!(s.world("Far").translation.x, 30.0);
    s.0.undo().unwrap();
    assert_eq!((volume(&s, "Base"), s.tree().len()), (16.0, 4));
    assert!(s.0.work().is_none() && s.0.poll().is_empty());
}

#[test]
fn a_result_for_something_that_has_changed_is_dropped() {
    type Change = fn(&mut Scene);
    let changes: [(&str, Change); 6] = [
        ("'Pin' changed while it was computed", |s| drop(quick(s, "transform.move", &["Pin"], json!({"delta": [0.1, 0, 0]})))),
        ("'Plate' changed while it was computed", |s| {
            drop(quick(s, "transform.scale", &["Plate"], json!({"factor": [1, 2, 1]})))
        }),
        ("'Pin' changed while it was computed", |s| drop(quick(s, "mesh.triangulate", &["Pin"], json!({})))),
        ("'Pin' changed while it was computed", |s| drop(quick(s, "edit.delete", &["Pin"], json!({})))),
        ("'Plate' is locked", |s| drop(quick(s, "edit.set_locked", &["Plate"], json!({"locked": true})))),
        ("another scene was opened", |s| s.0.load_document(mesh_scene::Document::new(), false)),
    ];
    for (why, change) in changes {
        let mut s = held();
        let id = start(&mut s);
        change(&mut s);
        let now = s.0.committed().doc.clone();
        let (ended, r) = end(&mut s);
        let e = r.unwrap_err();
        assert_eq!((ended, e.to_string(), e.code()), (id, format!("Difference was dropped: {why}"), "cancelled"));
        assert!(s.0.committed().doc.same_as(&now) && s.0.work().is_none());
    }
}

/// The thread is done, but the change comes before anybody has looked.
#[test]
fn a_finished_result_is_dropped_as_well() {
    let mut s = dense();
    assert!(s.0.start(&call("mesh.boolean_union", json!({}))).unwrap().pending.is_some());
    std::thread::sleep(Duration::from_secs(3));
    let r = quick(&mut s, "transform.move", &["B"], json!({"delta": [1, 0, 0]}));
    assert!(r.changed && s.tree() == ["A", "B"]);
    assert_eq!(end(&mut s).1.unwrap_err().to_string(), "Union was dropped: 'B' changed while it was computed");
    assert_eq!(s.world("B").translation.x, 1.4);
}

#[test]
fn undo_takes_back_the_command_that_is_not_done_yet() {
    let mut s = held();
    let (steps, before) = (applied(&s), s.0.committed().clone());
    let id = start(&mut s);
    assert_eq!(s.0.undo().unwrap().message, "Cancelled Difference");
    let (ended, r) = end(&mut s);
    assert_eq!((ended, r), (id, Err(CommandError::Cancelled("Cancelled Difference".into()))));
    assert!(s.0.committed().doc.same_as(&before.doc) && applied(&s) == steps);
    // Also with an empty history, and also through the command for it.
    let doc = s.0.document().clone();
    s.0.load_document(doc, false);
    s.select(&["Plate", "Pin"]);
    s.0.hold_work(true);
    assert_eq!(s.0.availability("edit.undo").reason.as_deref(), Some("Nothing to undo"));
    assert_eq!(s.0.availability("edit.cancel_work").reason.as_deref(), Some("Nothing is being computed"));
    start(&mut s);
    assert!(s.0.availability("edit.undo").enabled && s.0.availability("edit.cancel_work").enabled);
    assert_eq!(s.0.start(&call("edit.cancel_work", json!({}))).unwrap().message, "Cancelled Difference");
    assert!(end(&mut s).1.is_err());
}

#[test]
fn there_is_one_pending_boolean_at_a_time() {
    let mut s = held();
    start(&mut s);
    let why = "finish the current Difference first, or cancel it with Escape";
    for id in [CUT, "mesh.boolean_union"] {
        assert_eq!(s.0.availability(id).reason.as_deref(), Some(why));
        let e = s.0.start(&call(id, json!({}))).unwrap_err();
        assert_eq!((e.to_string().as_str(), e.code()), (why, "busy"));
    }
    end(&mut s).1.unwrap();
    assert!((volume(&s, "Plate") - 15.0).abs() < 1e-9);
}

#[test]
fn what_the_user_picked_meanwhile_stays_picked() {
    let mut s = held();
    start(&mut s);
    s.0.start(&call("select.set", json!({"items": {"nodes": ["Far", "Pin"]}}))).unwrap();
    end(&mut s).1.unwrap();
    assert_eq!(s.selected(), ["Far"], "the pin is gone");
    s.0.undo().unwrap();
    s.select(&["Plate", "Pin"]);
    s.0.hold_work(true);
    start(&mut s);
    end(&mut s).1.unwrap();
    assert_eq!(s.selected(), ["Plate"]);
    // Working on targets is not selecting them.
    s.0.undo().unwrap();
    s.select(&["Far"]);
    s.0.hold_work(true);
    let out = quick(&mut s, CUT, &["Plate", "Pin"], json!({"keep": true}));
    assert!(out.pending.is_some());
    s.0.hold_work(false);
    s.0.finish(None);
    assert_eq!(s.selected(), ["Plate"], "it selects its result");
}

#[test]
fn a_failure_leaves_everything_as_it_was() {
    let mut s = held();
    s.select(&["Plate", "Far"]);
    let before = s.0.committed().clone();
    let out = s.0.start(&call("mesh.boolean_intersection", json!({}))).unwrap();
    let (id, r) = end(&mut s);
    assert_eq!(Some(id), out.pending);
    assert_eq!(r.unwrap_err().to_string(), "Nothing would be left: 'Plate' and 'Far' share no volume");
    assert!(s.0.committed().doc.same_as(&before.doc) && s.0.selection() == &before.selection);
    // Refused before it begins, when there is no memory for it.
    let mut s = dense();
    s.0.memory = || Some(Memory { total: 1 << 30, free: 300 << 20 });
    let e = s.try_run(CUT, json!({})).unwrap_err();
    assert!(e.code() == "too_much" && e.to_string().contains("only"), "{e}");
}

/// A drag works on the state it began with, so a result has to wait for its end.
#[test]
fn a_drag_and_a_result_do_not_undo_each_other() {
    for (dragged, dropped) in [("Far", false), ("Pin", true)] {
        let mut s = held();
        start(&mut s);
        let node = s.id(dragged);
        let drag = |x: f64| call("transform.move", json!({"delta": [x, 0, 0]})).on(Targets::nodes([node]));
        s.0.begin_session(SessionKind::Drag, drag(0.1)).unwrap();
        s.0.hold_work(false);
        assert!(s.0.finish(None).is_empty(), "the result is there and waits");
        s.0.update_session(drag(0.5).params).unwrap();
        assert_eq!(volume(&s, "Plate"), 16.0);
        s.0.commit_session().unwrap();
        let mut events = s.0.finish(None);
        assert_eq!((events.len(), events.remove(0).result.is_err()), (1, dropped));
        assert_eq!(s.world(if dropped { "Pin" } else { "Far" }).translation.x, if dropped { 0.5 } else { 20.5 });
        assert!((volume(&s, "Plate") - if dropped { 16.0 } else { 15.0 }).abs() < 1e-9);
        assert_eq!(applied(&s), if dropped { 4 } else { 5 });
    }
}

#[test]
fn a_draft_shows_the_scene_until_its_preview_is_there() {
    let mut s = held();
    let before = s.0.committed().clone();
    s.0.begin_session(SessionKind::Draft, call(CUT, json!({}))).unwrap();
    let working = |s: &Scene| s.0.session().is_some_and(|x| x.is_working() && x.error().is_none());
    assert!(working(&s) && s.doc().same_as(&before.doc) && s.0.work().unwrap().label == "Difference");
    // What was asked for last counts, whatever came before.
    s.0.update_session(json!({"keep": true}).as_object().unwrap().clone()).unwrap();
    s.0.start(&call("select.set", json!({"items": {"nodes": ["Pin", "Plate"]}}))).unwrap();
    assert!(working(&s));
    s.0.hold_work(false);
    assert!(s.0.finish(None).is_empty(), "a preview is no command");
    assert!(!working(&s) && (volume(&s, "Pin") - 2.0).abs() < 1e-9 && s.tree().len() == 3);
    // Another command does not make it compute everything again.
    s.0.hold_work(true);
    quick(&mut s, "transform.set", &["Far"], json!({"translate": [30, 0, 0]}));
    assert!(!working(&s) && (volume(&s, "Pin") - 2.0).abs() < 1e-9);
    s.0.cancel_session();
    assert!(s.0.work().is_none() && volume(&s, "Pin") == 3.0);
}

#[test]
fn a_draft_can_be_committed_before_its_preview_is_there() {
    let mut s = held();
    let steps = applied(&s);
    s.0.begin_session(SessionKind::Draft, call(CUT, json!({}))).unwrap();
    let out = s.0.commit_session().unwrap();
    assert!(out.pending.is_some() && s.0.session().is_none() && applied(&s) == steps);
    // A second one waits its turn, and is not lost.
    s.0.begin_session(SessionKind::Draft, call("mesh.boolean_union", json!({}))).unwrap();
    assert_eq!(s.0.commit_session().unwrap_err().code(), "busy");
    assert!(s.0.session().is_some());
    s.0.cancel_session();
    assert_eq!(end(&mut s).1.unwrap().message, "Difference: Plate minus Pin");
    assert_eq!(applied(&s), steps + 1);
    s.0.undo().unwrap();
    // Without a preview, because that was cancelled.
    s.0.hold_work(true);
    s.0.begin_session(SessionKind::Draft, call(CUT, json!({}))).unwrap();
    assert_eq!(s.0.cancel_work().as_deref(), Some("Cancelled Difference"));
    let stopped = |s: &Scene| (s.0.session().unwrap().error().map(CommandError::code), s.0.work().is_some());
    assert_eq!(stopped(&s), (Some("cancelled"), false));
    // A change starts it again, and nothing else does.
    s.0.start(&call("select.set", json!({"items": {"nodes": ["Plate", "Pin"]}}))).unwrap();
    assert_eq!(stopped(&s), (Some("cancelled"), false));
    quick(&mut s, "transform.set", &["Far"], json!({"translate": [30, 0, 0]}));
    assert_eq!(stopped(&s), (None, true));
    s.0.start(&call("edit.cancel_work", json!({}))).unwrap();
    assert_eq!(stopped(&s), (Some("cancelled"), false));
    assert!(s.0.commit_session().unwrap().pending.is_some());
    end(&mut s).1.unwrap();
    assert!((volume(&s, "Plate") - 15.0).abs() < 1e-9);
    // Closing cancels.
    s.0.undo().unwrap();
    s.0.hold_work(true);
    s.0.begin_session(SessionKind::Draft, call(CUT, json!({}))).unwrap();
    s.0.cancel_session();
    s.0.hold_work(false);
    assert!(s.0.finish(None).is_empty() && volume(&s, "Plate") == 16.0);
}

#[test]
fn repeat_last_starts_one_as_well() {
    let mut s = held();
    s.0.hold_work(false);
    s.run(CUT, json!({"keep": true}));
    s.0.undo().unwrap();
    s.0.hold_work(true);
    assert!(s.0.start(&call("edit.repeat_last", json!({}))).unwrap().pending.is_some());
    end(&mut s).1.unwrap();
    assert_eq!((s.tree().len(), (volume(&s, "Plate") - 15.0).abs() < 1e-9), (3, true));
}

/// Two dense spheres.
fn dense() -> Scene {
    let mut s = Scene::new();
    for (name, x) in [("A", 0.0), ("B", 0.4)] {
        s.run("create.sphere", json!({"name": name, "radius": 1, "segments": 200, "rings": 120, "position": [x, 0.3, 0.2]}));
    }
    s.select(&["A", "B"]);
    s
}

#[test]
fn nothing_waits_for_a_dense_boolean() {
    let mut s = dense();
    let began = Instant::now();
    let out = s.0.start(&call("mesh.boolean_union", json!({}))).unwrap();
    let blocked = began.elapsed();
    assert!(out.pending.is_some());
    let (mut longest, mut polls, mut last) = (Duration::ZERO, 0, 0.0);
    let events = loop {
        if let Some(w) = s.0.work() {
            assert!(w.progress >= last && w.progress <= 1.0);
            last = w.progress;
        }
        let one = Instant::now();
        let events = s.0.poll();
        // The last one puts the result into the scene.
        longest = longest.max(one.elapsed());
        if !events.is_empty() {
            break events;
        }
        polls += 1;
        std::thread::sleep(Duration::from_millis(1));
    };
    let whole = began.elapsed();
    assert!(events[0].result.is_ok() && last > 0.0 && polls > 10);
    println!("the start took {blocked:?}, the longest look {longest:?}, all of it {whole:?}");
    // Both are far from the whole, also on a busy computer.
    assert!(blocked.max(longest) * 3 < whole, "{blocked:?} {longest:?} {whole:?}");
    s.0.undo().unwrap();
    // After a cancel the next one does not get the result of the one before.
    s.0.start(&call("mesh.boolean_union", json!({}))).unwrap();
    s.0.cancel_work().unwrap();
    assert!(s.0.work().is_none() && s.0.finish(None).remove(0).result.is_err());
    s.select(&["B", "A"]);
    s.run("mesh.boolean_difference", json!({}));
    assert_eq!(s.tree(), ["B"]);
}

#[test]
fn what_takes_too_long_is_given_up() {
    let mut s = dense();
    let before = s.0.committed().clone();
    s.0.start(&call("mesh.boolean_union", json!({}))).unwrap();
    let mut events = s.0.finish(Some(Duration::from_millis(1)));
    let e = events.remove(0).result.unwrap_err();
    assert_eq!((e.code(), e.to_string().starts_with("This takes too long")), ("failed", true));
    assert!(s.0.committed().doc.same_as(&before.doc) && s.0.work().is_none());
    s.0.begin_session(SessionKind::Drag, call("mesh.boolean_union", json!({}))).unwrap();
    s.0.finish(Some(Duration::from_millis(1)));
    assert!(s.0.session().unwrap().error().unwrap().to_string().starts_with("This takes too long"));
    assert_eq!(s.0.update_session(Map::new()), Ok(()), "it can be tried again");
}
