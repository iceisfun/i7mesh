//! Booleans that stay live: the result follows what it is made of, and whatever else happens to the objects has a
//! defined end.

mod common;
use common::{Scene, call};
use mesh_core::{DAffine3, DVec3, NodeId};
use mesh_ops::{self as ops, BooleanKind};
use mesh_scene::{CommandCall, CommandError, CommandOutcome, Document, LiveState, ParamDefault, ParamKind, SessionKind, Targets};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;

const CUT: &str = "mesh.boolean_difference";
const ADD: &str = "mesh.boolean_union";
const COMMON: &str = "mesh.boolean_intersection";

/// A plate of 4 x 1 x 4 and a pin of 1 x 3 x 1 through its middle. The pin is selected.
fn cut() -> Scene {
    let mut s = Scene::new();
    s.create("Plate", json!({"width": 4, "height": 1, "depth": 4}));
    s.create("Pin", json!({"width": 1, "height": 3, "depth": 1}));
    s.select(&["Plate", "Pin"]);
    let out = s.run(CUT, json!({"live": true}));
    assert_eq!((out.message.as_str(), s.selected()), ("Live difference: Plate minus Pin", vec!["Pin".to_owned()]));
    s
}
/// Two pins, side by side.
fn cut_twice() -> Scene {
    let mut s = cut();
    s.create("Pin2", json!({"width": 0.5, "height": 3, "depth": 0.5, "position": [1.5, 0, 0]}));
    s.select(&["Plate", "Pin2"]);
    s.run(CUT, json!({"live": true}));
    s
}
fn volume(s: &Scene, name: &str) -> f64 {
    s.doc().mesh_of(s.id(name)).unwrap().stats().signed_volume
}
#[track_caller]
fn holds(s: &Scene, name: &str, want: f64) {
    let v = volume(s, name);
    assert!((v - want).abs() < 1e-9, "{name}: {v} is not {want}");
}
fn state(s: &Scene, name: &str) -> Option<LiveState> {
    s.doc().live_state(s.id(name))
}
#[track_caller]
fn current(s: &Scene, name: &str) {
    assert_eq!(state(s, name), Some(LiveState::Current), "{name}");
}
fn steps(s: &Scene, name: &str) -> Vec<(String, BooleanKind)> {
    let live = s.doc().live_of(s.id(name)).unwrap();
    live.steps.iter().map(|c| (s.doc().node(c.node).unwrap().name.clone(), c.kind)).collect()
}
fn cutters(s: &Scene, name: &str) -> Vec<String> {
    steps(s, name).into_iter().map(|c| c.0).collect()
}
fn notes(o: &CommandOutcome) -> String {
    o.notes.iter().map(|n| n.message.as_str()).collect::<Vec<_>>().join(" | ")
}
fn applied(s: &Scene) -> usize {
    s.0.history().iter().filter(|h| h.applied).count()
}
fn on(names: &[&str]) -> Targets {
    Targets { nodes: names.iter().map(|n| (*n).to_owned()).collect(), ..Targets::default() }
}
/// Without waiting for results.
#[track_caller]
fn quick(s: &mut Scene, command: &str, names: &[&str], params: Value) -> CommandOutcome {
    s.0.start(&call(command, params).on(on(names))).unwrap()
}
#[track_caller]
fn step_to(s: &mut Scene, name: &str, x: f64) {
    s.on(&[name], "transform.set", json!({"translate": [x, 0, 0]}));
}

/// Every live boolean in the document, computed from what is there now, without the engine.
#[track_caller]
fn explained(doc: &Document) {
    for r in doc.live_report() {
        assert_eq!(r.state, LiveState::Current, "{}", doc.node(r.target).unwrap().name);
        let shape = doc.shape(r.shape).unwrap();
        let live = shape.live.as_ref().unwrap();
        let mut mesh = (*live.base).clone();
        for c in &live.steps {
            let by = doc.world_matrix(live.target).inverse() * doc.world_matrix(c.node);
            mesh = ops::boolean(&mesh, doc.mesh_of(c.node).unwrap(), &by, c.kind).unwrap().mesh;
        }
        let (a, b) = (mesh.stats(), shape.mesh.stats());
        assert!((a.signed_volume - b.signed_volume).abs() < 1e-9 && (a.area - b.area).abs() < 1e-9, "{a:?} {b:?}");
        assert!(shape.cut_faces.iter().all(|f| shape.mesh.face(*f).is_some()));
    }
}

#[test]
fn the_result_follows_the_cutter_for_all_kinds() {
    // Volume with the pin in the middle, half over the edge, and mirrored and doubled in width.
    for (command, middle, edge, wide) in [(CUT, 15.0, 15.5, 14.0), (ADD, 18.0, 18.5, 20.0), (COMMON, 1.0, 0.5, 2.0)] {
        let mut s = Scene::new();
        s.create("Plate", json!({"width": 4, "height": 1, "depth": 4}));
        s.create("Pin", json!({"width": 1, "height": 3, "depth": 1}));
        s.select(&["Plate", "Pin"]);
        s.run(command, json!({"live": true}));
        holds(&s, "Plate", middle);
        assert_eq!((s.tree(), volume(&s, "Pin")), (vec!["Plate".to_owned(), "Pin".into()], 3.0), "both stay");
        step_to(&mut s, "Pin", 2.0);
        holds(&s, "Plate", edge);
        // Moving the target is the same as moving the cutter back.
        step_to(&mut s, "Plate", 2.0);
        holds(&s, "Plate", middle);
        s.set("Pin", json!({"scale": [-2, 1, 1]}));
        holds(&s, "Plate", wide);
        s.on(&["Pin"], "shape.set_param", json!({"param": "depth", "value": 2}));
        let by = if command == ADD {
            4.0
        } else if command == CUT {
            -2.0
        } else {
            2.0
        };
        holds(&s, "Plate", wide + by);
        explained(s.doc());
    }
}

#[test]
fn everything_a_cutter_is_made_of_counts() {
    let mut s = cut();
    let steps = applied(&s);
    // Its mesh, by hand: the side at x = 0.5 goes out by 0.5.
    let pin = s.doc().mesh_of(s.id("Pin")).unwrap().clone();
    let side = pin.faces().iter().find(|f| pin.face_normal(f).x > 0.9).unwrap().id;
    s.pick("Pin", "faces", &[side.0]);
    s.run("transform.move", json!({"delta": [0.5, 0, 0]}));
    holds(&s, "Plate", 14.5);
    assert_eq!(applied(&s), steps + 1);
    // Another occurrence of the cutter, edited there.
    let copy = s.on(&["Pin"], "edit.duplicate", json!({"linked": true}));
    assert_eq!(notes(&copy), "'Pin1' cuts 'Plate' as well");
    s.set("Pin1", json!({"translate": [0, 0, 1.5]}));
    s.pick("Pin1", "faces", &[side.0]);
    s.run("transform.move", json!({"delta": [-0.5, 0, 0]}));
    holds(&s, "Plate", 14.0);
    // Its parent.
    s.on(&["Pin1"], "edit.group", json!({"name": "Holder"}));
    s.on(&["Holder"], "transform.move", json!({"delta": [0, 0, 0.5]}));
    holds(&s, "Plate", 14.5);
    // Without keeping the place, being put elsewhere in the hierarchy is a move.
    s.on(&["Pin1"], "edit.unparent", json!({}));
    holds(&s, "Plate", 14.5);
    s.set("Holder", json!({"translate": [50, 0, 0]}));
    s.on(&["Pin1"], "edit.place", json!({"parent": "Holder", "keep_world": false}));
    holds(&s, "Plate", 15.0);
    explained(s.doc());
}

#[test]
fn cutters_of_all_kinds_are_applied_in_their_order() {
    let mut s = cut();
    // Closes a quarter of the hole again, because it comes later.
    s.create("Plug", json!({"width": 0.5, "height": 1, "depth": 0.5, "position": [0.25, 0, 0.25]}));
    s.select(&["Plate", "Plug"]);
    s.run(ADD, json!({"live": true}));
    holds(&s, "Plate", 15.25);
    s.create("Half", json!({"width": 2, "height": 9, "depth": 9, "position": [1, 0, 0]}));
    s.select(&["Plate", "Half"]);
    s.run(COMMON, json!({"live": true}));
    holds(&s, "Plate", 8.0 - 0.5 + 0.25);
    use BooleanKind::{Difference, Intersection, Union};
    let all = [("Pin", Difference), ("Plug", Union), ("Half", Intersection)];
    assert_eq!(steps(&s, "Plate"), all.map(|(n, k)| (n.to_owned(), k)));
    s.set("Half", json!({"translate": [-1, 0, 0]}));
    holds(&s, "Plate", 7.5);
    explained(s.doc());
    // One by one they go, and the plate is what it was at first.
    s.on(&["Half"], "mesh.boolean_release", json!({}));
    holds(&s, "Plate", 15.25);
    s.on(&["Pin"], "edit.delete", json!({}));
    holds(&s, "Plate", 16.0);
    current(&s, "Plate");
    let out = s.on(&["Plug"], "edit.delete", json!({}));
    assert_eq!(notes(&out), "'Plug' no longer cuts 'Plate'");
    assert!(state(&s, "Plate").is_none() && s.doc().shape_of(s.id("Plate")).unwrap().source.is_some());
}

#[test]
fn the_base_comes_back_exactly() {
    let mut s = Scene::new();
    s.create("Plate", json!({"width": 4, "height": 1, "depth": 4}));
    let base = s.doc().mesh_of(s.id("Plate")).unwrap().clone();
    s.create("Pin", json!({"width": 1, "height": 3, "depth": 1}));
    s.select(&["Plate", "Pin"]);
    s.run(CUT, json!({"live": true}));
    s.on(&["Pin"], "mesh.boolean_release", json!({}));
    let shape = s.doc().shape_of(s.id("Plate")).unwrap();
    assert!(Arc::ptr_eq(&shape.mesh, &base) && shape.live.is_none() && shape.cut_faces.is_empty());
    s.on(&["Plate"], "shape.set_param", json!({"param": "height", "value": 2}));
    holds(&s, "Plate", 32.0);
}

#[test]
fn inputs_of_the_target_change_what_is_cut() {
    let mut s = cut();
    assert!(s.doc().shape_of(s.id("Plate")).unwrap().source.is_none());
    s.on(&["Plate"], "shape.set_param", json!({"param": "height", "value": 2}));
    holds(&s, "Plate", 30.0);
    s.on(&["Plate"], "shape.set_param", json!({"param": "sub_width", "value": 5}));
    holds(&s, "Plate", 30.0);
    assert_eq!(cutters(&s, "Plate"), ["Pin"]);
    explained(s.doc());
    // Afterwards they are gone, as with every edit of a mesh.
    s.on(&["Plate"], "mesh.boolean_bake", json!({}));
    assert!(s.try_call(&call("shape.set_param", json!({"param": "height", "value": 1})).on(on(&["Plate"]))).is_err());
}

#[test]
fn moving_everything_together_computes_nothing() {
    let mut s = cut();
    s.select(&["Plate", "Pin"]);
    s.run("edit.group", json!({"name": "Both"}));
    let mesh = s.doc().mesh_of(s.id("Plate")).unwrap().clone();
    s.0.hold_work(true);
    for i in 0..50 {
        let (x, a) = (f64::from(i) * 0.37, f64::from(i) * 13.0);
        quick(&mut s, "transform.set", &["Both"], json!({"translate": [x, -x, 3.0 * x], "rotate": [a, 2.0 * a, -a]}));
        current(&s, "Plate");
    }
    assert!(s.0.work().is_none() && Arc::ptr_eq(&mesh, s.doc().mesh_of(s.id("Plate")).unwrap()));
}

/// Commands may come faster than results. Whatever is on screen in the end belongs to what is in the scene.
#[test]
fn every_state_of_the_history_has_its_own_result() {
    let mut s = cut_twice();
    let at = applied(&s);
    s.0.hold_work(true);
    let places = [-1.0, 2.0, 0.25, -2.0];
    for x in places {
        quick(&mut s, "transform.set", &["Pin"], json!({"translate": [x, 0, 0]}));
        assert_eq!(state(&s, "Plate"), Some(LiveState::Working));
    }
    assert_eq!(applied(&s), at + places.len());
    assert_eq!(s.0.work().unwrap().label, "Boolean of Plate");
    let want = |x: f64| 16.0 - 0.25 - if x.abs() == 2.0 { 0.5 } else { 1.0 } + if x == 2.0 { 0.125 } else { 0.0 };
    let show = |s: &mut Scene, held: bool| {
        s.0.hold_work(held);
        s.0.finish(None);
    };
    // Back over two of them without results, one with.
    for (command, held) in [("edit.undo", true), ("edit.undo", false), ("edit.redo", true), ("edit.redo", false)] {
        s.0.start(&CommandCall::new(command)).unwrap();
        show(&mut s, held);
        let x = s.world("Pin").translation.x;
        if held {
            continue;
        }
        holds(&s, "Plate", want(x));
        explained(s.doc());
    }
    // Then all of them, and none of it is an edit.
    let steps = applied(&s);
    for command in ["edit.undo", "edit.redo"] {
        for _ in places {
            s.0.run(&CommandCall::new(command)).unwrap();
            let x = s.world("Pin").translation.x;
            holds(&s, "Plate", want(x));
            explained(s.doc());
        }
    }
    assert_eq!(applied(&s), steps);
    // Every state has its result now, so going back computes nothing.
    s.0.hold_work(true);
    for _ in places {
        s.0.start(&CommandCall::new("edit.undo")).unwrap();
        assert!(s.0.work().is_none());
        explained(s.doc());
    }
}

#[test]
fn a_result_is_not_a_change() {
    let mut s = cut();
    s.0.hold_work(true);
    quick(&mut s, "transform.set", &["Pin"], json!({"translate": [2, 0, 0]}));
    s.0.mark_saved();
    let (steps, before) = (applied(&s), s.0.committed().doc.clone());
    s.0.hold_work(false);
    assert!(s.0.finish(None).is_empty());
    holds(&s, "Plate", 15.5);
    assert!(!s.0.is_dirty() && applied(&s) == steps && s.0.committed().doc.same_as(&before));
    step_to(&mut s, "Pin", 1.0);
    assert!(s.0.is_dirty());
    s.0.undo().unwrap();
    assert!(!s.0.is_dirty());
}

#[test]
fn a_drag_is_one_step_and_ends_on_the_exact_result() {
    let mut s = cut();
    let (at, before) = (applied(&s), s.0.committed().clone());
    let pin = s.id("Pin");
    let drag = |x: f64| call("transform.move", json!({"delta": [x, 0, 0]})).on(Targets::nodes([pin]));
    s.0.begin_session(SessionKind::Drag, drag(0.0)).unwrap();
    let mut moved = 0;
    let mut last = s.doc().mesh_of(s.id("Plate")).unwrap().clone();
    for i in 1..=50 {
        s.0.update_session(drag(f64::from(i) * 0.03).params).unwrap();
        s.0.poll();
        let now = s.doc().mesh_of(s.id("Plate")).unwrap().clone();
        moved += usize::from(!Arc::ptr_eq(&now, &last));
        last = now;
        // The scene itself waits for the end.
        assert!(s.0.committed().doc.same_as(&before.doc));
        explained(&s.0.committed().doc);
    }
    assert!(moved > 0, "the hole goes along");
    s.0.commit_session().unwrap();
    s.0.finish(None);
    assert_eq!(applied(&s), at + 1);
    holds(&s, "Plate", 15.0);
    explained(s.doc());
    // The same as if it had been put there at once.
    let mut once = cut();
    step_to(&mut once, "Pin", 1.5);
    let mesh = |s: &Scene| s.doc().mesh_of(s.id("Plate")).unwrap().clone();
    assert!(mesh(&s) == mesh(&once), "ids and all");
    s.0.undo().unwrap();
    explained(s.doc());
    assert!(s.0.committed().doc.same_as(&before.doc) && Arc::ptr_eq(&mesh(&s), before.doc.mesh_of(s.id("Plate")).unwrap()));

    // Cancelled, nothing has happened.
    s.0.begin_session(SessionKind::Drag, drag(1.0)).unwrap();
    s.0.finish(None);
    assert!((s.doc().world_matrix(pin).translation.x - 1.0).abs() < 1e-12);
    s.0.cancel_session();
    assert!(s.0.work().is_none() && Arc::ptr_eq(&mesh(&s), before.doc.mesh_of(s.id("Plate")).unwrap()));
}

/// While the hand moves on, a result for where it just was is shown, and says that it is out of date.
#[test]
fn a_late_result_is_shown_but_never_taken_for_the_present_one() {
    let mut s = cut();
    let pin = s.id("Pin");
    let drag = |x: f64| call("transform.move", json!({"delta": [x, 0, 0]})).on(Targets::nodes([pin]));
    s.0.begin_session(SessionKind::Drag, drag(2.0)).unwrap();
    s.0.finish(None);
    holds(&s, "Plate", 15.5);
    current(&s, "Plate");
    s.0.hold_work(true);
    s.0.update_session(drag(9.0).params).unwrap();
    holds(&s, "Plate", 15.5);
    assert_eq!(state(&s, "Plate"), Some(LiveState::Working));
    // Back where there was a result: that is it.
    s.0.update_session(drag(2.0).params).unwrap();
    current(&s, "Plate");
    s.0.update_session(drag(9.0).params).unwrap();
    s.0.commit_session().unwrap();
    assert_eq!(state(&s, "Plate"), Some(LiveState::Working));
    let e = s.0.start(&call("mesh.triangulate", json!({})).on(on(&["Plate"])));
    assert_eq!(e.unwrap_err().to_string(), "'Plate' is still being cut");
    s.0.hold_work(false);
    s.0.finish(None);
    holds(&s, "Plate", 16.0);
    explained(s.doc());
}

/// A flat plate of 5 x 5 fields and a pin beside the middle one, whose upper face is the saved set.
fn plate_with_a_set() -> (Scene, u64) {
    let mut s = Scene::new();
    s.create("Plate", json!({"width": 1, "depth": 1, "height": 0.1, "sub_width": 5, "sub_depth": 5}));
    s.create("Pin", json!({"width": 0.3, "height": 0.5, "depth": 0.3, "position": [-0.4, 0, 0]}));
    s.select(&["Plate", "Pin"]);
    s.run(CUT, json!({"live": true}));
    let mesh = s.doc().mesh_of(s.id("Plate")).unwrap().clone();
    let middle = |f: &&mesh_topology::Face| (mesh.face_center(f) - DVec3::new(0.0, 0.05, 0.0)).length() < 1e-9;
    let face = mesh.faces().iter().find(middle).unwrap().id.0;
    s.pick("Plate", "faces", &[face]);
    s.run("select.save_set", json!({"name": "S"}));
    s.select(&["Pin"]);
    (s, face)
}

/// The way there does not count, only the place where the drag ends.
#[test]
fn saved_sets_lose_only_what_the_final_result_has_not() {
    for held in [false, true] {
        let (mut s, face) = plate_with_a_set();
        let before = s.0.committed().doc.sets.clone();
        let pin = s.id("Pin");
        let drag = |x: f64| call("transform.move", json!({"delta": [x, 0, 0]})).on(Targets::nodes([pin]));
        let has = |s: &Scene| s.doc().mesh_of(s.id("Plate")).unwrap().contains(mesh_core::FaceId(face).into());
        // Over the face and on.
        s.0.begin_session(SessionKind::Drag, drag(0.4)).unwrap();
        s.0.finish(None);
        assert!(!has(&s));
        s.0.hold_work(held);
        s.0.update_session(drag(0.8).params).unwrap();
        let out = s.0.commit_session().unwrap();
        // Until the exact result is there, the scene shows the newest one, and has the one from before the drag.
        if held {
            assert!(!has(&s) && s.0.committed().doc.mesh_of(s.id("Plate")).unwrap().contains(mesh_core::FaceId(face).into()));
            assert_eq!(state(&s, "Plate"), Some(LiveState::Working));
        }
        s.0.hold_work(false);
        s.0.finish(None);
        assert_eq!((notes(&out), s.0.take_notices().len()), (String::new(), 0));
        assert!(has(&s) && s.0.committed().doc.sets == before);
        explained(s.doc());
        s.run("select.load_set", json!({"name": "S"}));
        assert_eq!(s.components(), [face]);
        s.select(&["Pin"]);
        s.0.undo().unwrap();

        // Ending on it, the set is lost, and that is said once.
        s.0.hold_work(false);
        s.0.begin_session(SessionKind::Drag, drag(0.399)).unwrap();
        s.0.update_session(drag(0.4).params).unwrap();
        if !held {
            s.0.finish(None);
        }
        s.0.hold_work(held);
        let out = s.0.commit_session().unwrap();
        s.0.hold_work(false);
        s.0.finish(None);
        let said: Vec<String> = out.notes.into_iter().chain(s.0.take_notices()).map(|n| n.message).collect();
        assert_eq!(said, ["'Plate' was cut anew; saved sets lost components of it: 'S'"]);
        assert!(s.0.committed().doc.sets.is_empty() || s.0.committed().doc.sets["S"].is_empty());
        s.0.undo().unwrap();
        assert!(s.0.committed().doc.sets == before);
    }
}

/// Other commands work on the scene, not on what an option box shows of it.
#[test]
fn a_preview_does_not_keep_the_scene_itself_out_of_date() {
    let mut s = cut();
    s.0.begin_session(SessionKind::Draft, call("transform.scale", json!({"factor": [2, 1, 1]}))).unwrap();
    s.0.finish(None);
    holds(&s, "Plate", 14.0);
    quick(&mut s, "transform.set", &["Pin"], json!({"translate": [2, 0, 0]}));
    s.0.finish(None);
    explained(&s.0.committed().doc);
    assert!((s.0.committed().doc.mesh_of(s.id("Plate")).unwrap().stats().signed_volume - 15.5).abs() < 1e-9);
    // The preview has its own result.
    holds(&s, "Plate", 15.0);
    current(&s, "Plate");
    assert!(s.0.work().is_none());
    quick(&mut s, "edit.duplicate", &["Plate"], json!({}));
    s.0.cancel_session();
    holds(&s, "Plate1", 15.5);
    // Stopping stops both.
    s.0.begin_session(SessionKind::Draft, call("transform.scale", json!({"factor": [2, 1, 1]})).on(on(&["Pin"]))).unwrap();
    s.0.finish(None);
    s.0.hold_work(true);
    quick(&mut s, "transform.set", &["Pin"], json!({"translate": [1, 0, 0]}));
    s.0.cancel_work().unwrap();
    assert!(s.0.work().is_none() && matches!(state(&s, "Plate"), Some(LiveState::Failed(_))));
    assert!(s.0.committed().doc.live_of(s.id("Plate")).unwrap().failed.is_some());
    assert!(s.0.take_notices().is_empty());
}

/// A movement comes every few milliseconds, and a result takes far longer than that.
#[test]
fn a_slow_hole_follows_a_hand_that_never_rests() {
    let mut s = dense();
    let (a, b) = (s.id("A"), s.id("B"));
    // Another target of the same cutter gets its turn as well.
    s.run("create.sphere", json!({"name": "C", "radius": 1, "segments": 200, "rings": 120, "position": [0.8, 0.3, 0.2]}));
    let c = s.id("C");
    s.select(&["C", "B"]);
    s.0.run(&call(CUT, json!({"live": true}))).unwrap();
    let before = s.0.committed().clone();
    let drag = |x: f64| call("transform.move", json!({"delta": [0, x, 0]})).on(Targets::nodes([b]));
    s.0.begin_session(SessionKind::Drag, drag(0.0)).unwrap();
    let mut seen = [a, c].map(|n| vec![s.doc().mesh_of(n).unwrap().clone()]);
    let began = std::time::Instant::now();
    let mut i = 0;
    while seen.iter().any(|m| m.len() < 3) {
        assert!(began.elapsed().as_secs() < 120, "nothing goes along: {:?}", seen.map(|m| m.len()));
        i += 1;
        s.0.update_session(drag(f64::from(i % 400) * 1e-4).params).unwrap();
        s.0.poll();
        for (n, seen) in [a, c].into_iter().zip(&mut seen) {
            let now = s.doc().mesh_of(n).unwrap();
            if !Arc::ptr_eq(now, seen.last().unwrap()) {
                seen.push(now.clone());
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
    assert!(s.0.committed().doc.same_as(&before.doc));
    s.0.commit_session().unwrap();
    s.0.finish(None);
    explained(s.doc());
}

/// Opens the pin by deleting a face of it.
fn open_pin(s: &mut Scene) -> CommandOutcome {
    s.pick("Pin", "faces", &[1]);
    let out = s.run("edit.delete", json!({}));
    s.run("select.mode", json!({"mode": "object"}));
    out
}

#[test]
fn a_cutter_that_does_not_work_keeps_the_last_result_and_says_why() {
    let mut s = cut();
    let mesh = s.doc().mesh_of(s.id("Plate")).unwrap().clone();
    let out = open_pin(&mut s);
    assert!(out.notes.iter().any(|n| n.warning && n.message.starts_with("'Plate' shows its last result: 'Pin' is not closed")));
    let why = |s: &Scene| match state(s, "Plate") {
        Some(LiveState::Failed(why)) => why,
        x => panic!("{x:?}"),
    };
    assert!(why(&s).starts_with("'Pin' is not closed"), "{}", why(&s));
    assert!(Arc::ptr_eq(&mesh, s.doc().mesh_of(s.id("Plate")).unwrap()) && s.0.work().is_none());
    // It is said once.
    assert_eq!(notes(&s.on(&["Pin"], "edit.rename", json!({"name": "Peg"}))), "");
    // Nobody may take that for a good result.
    for (command, p) in
        [("mesh.triangulate", json!({})), ("edit.duplicate", json!({})), ("modify.freeze", json!({"rotate": true}))]
    {
        s.set("Plate", json!({"rotate": [0, 90, 0]}));
        s.select(&["Plate"]);
        let e = s.refused(command, p);
        assert!(e.starts_with("'Plate' does not show its present cutters ('Peg' is not closed"), "{command}: {e}");
    }
    // Closing it is enough.
    s.on(&["Peg"], "mesh.fill_holes", json!({}));
    holds(&s, "Plate", 15.0);
    current(&s, "Plate");
    // Nothing left is a failure too, and it can be baked as it is.
    s.on(&["Peg"], "mesh.boolean_kind", json!({"kind": "intersection"}));
    holds(&s, "Plate", 1.0);
    let out = s.on(&["Peg"], "transform.set", json!({"translate": [9, 0, 0]}));
    assert_eq!(notes(&out), "'Plate' shows its last result: Nothing would be left: 'Plate' and 'Peg' share no volume");
    holds(&s, "Plate", 1.0);
    let out = s.on(&["Plate"], "mesh.boolean_bake", json!({}));
    assert!(out.notes[0].warning && out.notes[0].message.starts_with("'Plate' keeps its last good result, not that"));
    assert!(state(&s, "Plate").is_none());
    holds(&s, "Plate", 1.0);
}

#[test]
fn a_relation_that_gives_nothing_is_not_made() {
    let mut s = Scene::new();
    s.create("Plate", json!({"width": 4, "height": 1, "depth": 4}));
    s.create("Pin", json!({"position": [9, 0, 0]}));
    s.select(&["Plate", "Pin"]);
    assert_eq!(s.refused(COMMON, json!({"live": true})), "Nothing would be left: 'Plate' and 'Pin' share no volume");
    assert!(state(&s, "Plate").is_none());
    let out = s.run(CUT, json!({"live": true}));
    assert_eq!(notes(&out), "Nothing was cut away: 'Plate' and 'Pin' do not overlap", "it can be moved there later");
    // The option box shows it before it is there.
    s.0.undo().unwrap();
    s.select(&["Plate", "Pin"]);
    s.0.begin_session(SessionKind::Draft, call(ADD, json!({"live": true}))).unwrap();
    s.0.finish(None);
    current(&s, "Plate");
    assert!(s.0.committed().doc.live_report().is_empty());
    s.0.commit_session().unwrap();
    current(&s, "Plate");
    assert!(s.0.work().is_none(), "nothing is computed twice");
}

#[test]
fn a_boolean_can_become_live_while_the_interface_goes_on() {
    let mut s = Scene::new();
    s.create("Plate", json!({"width": 4, "height": 1, "depth": 4}));
    s.create("Pin", json!({"width": 1, "height": 3, "depth": 1}));
    s.select(&["Plate", "Pin"]);
    s.0.hold_work(true);
    assert!(s.0.start(&call(CUT, json!({"live": true}))).unwrap().pending.is_some());
    quick(&mut s, "edit.rename", &["Pin"], json!({"name": "Peg"}));
    s.0.hold_work(false);
    let end = s.0.finish(None).remove(0).result.unwrap();
    assert_eq!(end.message, "Live difference: Plate minus Peg");
    explained(s.doc());
}

#[test]
fn stopping_keeps_the_last_result_until_something_changes() {
    let mut s = cut();
    s.0.hold_work(true);
    quick(&mut s, "transform.set", &["Pin"], json!({"translate": [2, 0, 0]}));
    let stopped = Some(LiveState::Failed("it was cancelled; Update Booleans or the next change computes it again".into()));
    assert_eq!(s.0.start(&CommandCall::new("edit.cancel_work")).unwrap().message, "Cancelled Boolean of Plate");
    s.0.hold_work(false);
    s.0.finish(None);
    assert_eq!(state(&s, "Plate"), stopped);
    assert!(s.0.take_notices().is_empty(), "whoever did it knows");
    // Neither looking elsewhere nor undo and redo start it again.
    s.0.undo().unwrap();
    current(&s, "Plate");
    s.0.redo().unwrap();
    assert_eq!(state(&s, "Plate"), stopped);
    let out = s.run("mesh.boolean_update", json!({}));
    assert_eq!((out.message.as_str(), out.changed), ("Update 'Plate'", false));
    holds(&s, "Plate", 15.5);
    assert!(s.0.availability("mesh.boolean_update").reason.is_some());
    s.0.undo().unwrap();
    s.0.redo().unwrap();
    explained(s.doc());
    // What takes too long is given up in the same way, but it is said.
    let mut s = dense();
    let out = s.0.start(&call("transform.set", json!({"translate": [0.5, 0, 0]})).on(on(&["B"]))).unwrap();
    assert!(out.notes.is_empty() && state(&s, "A") == Some(LiveState::Working));
    s.0.finish(Some(std::time::Duration::from_millis(1)));
    assert!(s.0.take_notices()[0].message.contains("This takes too long"));
    s.0.memory = || Some(mesh_core::memory::Memory { total: 1 << 30, free: 300 << 20 });
    let out = s.run("mesh.boolean_update", json!({}));
    assert!(notes(&out).contains("of memory, but only"), "{out:?}");
}

/// Two dense spheres.
fn dense() -> Scene {
    let mut s = Scene::new();
    for (name, x) in [("A", 0.0), ("B", 0.4)] {
        s.run("create.sphere", json!({"name": name, "radius": 1, "segments": 200, "rings": 120, "position": [x, 0.3, 0.2]}));
    }
    s.select(&["A", "B"]);
    s.0.run(&call(CUT, json!({"live": true}))).unwrap();
    s
}

#[test]
fn an_edit_of_the_result_bakes_it() {
    let mut s = cut();
    let at = applied(&s);
    let cut_faces = s.doc().shape_of(s.id("Plate")).unwrap().cut_faces.clone();
    assert_eq!(cut_faces.len(), 4);
    // The rim of the hole.
    let mesh = s.doc().mesh_of(s.id("Plate")).unwrap().clone();
    let rim = |m: &mesh_topology::PolyMesh| -> Vec<u64> {
        let near = |v| m.position(v).is_some_and(|p: DVec3| p.y > 0.49 && p.x.abs() < 0.6 && p.z.abs() < 0.6);
        m.edges().iter().filter(|e| near(e.v[0]) && near(e.v[1])).map(|e| e.id.0).collect()
    };
    let edges = rim(&mesh);
    assert_eq!(edges.len(), 4);
    s.pick("Plate", "edges", &edges);
    let out = s.run("edit_mesh.bevel", json!({"width": 0.1}));
    let said = "This edit bakes the live boolean of 'Plate'; the cutters are hidden. Undo brings it back";
    assert!(out.notes[0].warning && out.notes[0].message == said, "{}", notes(&out));
    assert!(state(&s, "Plate").is_none() && !s.node("Pin").visible && applied(&s) == at + 1);
    let now = s.doc().shape_of(s.id("Plate")).unwrap();
    assert!(now.cut_faces.iter().all(|f| cut_faces.contains(f)) && now.cut_faces.len() == 4, "still known");
    // Moving the cutter does nothing any more.
    let v = volume(&s, "Plate");
    step_to(&mut s, "Pin", 1.0);
    holds(&s, "Plate", v);
    s.0.undo().unwrap();
    s.0.undo().unwrap();
    current(&s, "Plate");
    assert!(s.node("Pin").visible && Arc::ptr_eq(&mesh, s.doc().mesh_of(s.id("Plate")).unwrap()));
    s.0.redo().unwrap();
    s.run("edit.show_last_hidden", json!({}));
    assert_eq!(s.selected(), ["Pin"]);
}

/// A drag of a component that moves nothing yet leaves the boolean alone.
#[test]
fn a_drag_of_the_result_bakes_with_the_first_movement() {
    let mut s = cut();
    let plate = s.id("Plate");
    let drag = |x: f64| {
        call("transform.move", json!({"delta": [0, x, 0]})).on(Targets::components(plate, [mesh_core::FaceId(1).into()]))
    };
    s.0.begin_session(SessionKind::Drag, drag(0.0)).unwrap();
    current(&s, "Plate");
    s.0.update_session(drag(0.1).params).unwrap();
    assert!(state(&s, "Plate").is_none() && s.0.work().is_none());
    s.0.cancel_session();
    current(&s, "Plate");
    assert!(s.node("Pin").visible);
}

#[test]
fn baking_on_purpose() {
    for (choice, tree, shown) in [("hide", 2, Some(false)), ("keep", 2, Some(true)), ("delete", 1, None)] {
        let mut s = cut();
        let mesh = s.doc().mesh_of(s.id("Plate")).unwrap().clone();
        // The cutter is selected after the cut, so that has to do.
        let out = s.run("mesh.boolean_bake", json!({"cutters": choice}));
        assert_eq!((out.message.as_str(), notes(&out).as_str()), ("Bake 'Plate'", ""));
        assert_eq!((s.tree().len(), s.selected()), (tree, vec!["Plate".to_owned()]));
        assert_eq!(s.doc().find("Pin").ok().map(|n| s.doc().node(n).unwrap().visible), shown);
        let shape = s.doc().shape_of(s.id("Plate")).unwrap();
        assert!(shape.live.is_none() && Arc::ptr_eq(&shape.mesh, &mesh) && shape.cut_faces.len() == 4);
    }
    // A cutter that has more to do, or something else below it, stays.
    let mut s = cut();
    s.create("Other", json!({"width": 4, "height": 1, "depth": 4, "position": [0, 1, 0]}));
    s.select(&["Other", "Pin"]);
    s.run(CUT, json!({"live": true}));
    holds(&s, "Other", 15.0);
    s.on(&["Plate"], "modify.delete_history", json!({}));
    assert!(s.node("Pin").visible && state(&s, "Plate").is_none());
    s.select(&["Other", "Pin"]);
    s.run("edit.parent", json!({}));
    s.on(&["Other"], "mesh.boolean_bake", json!({}));
    assert!(s.node("Pin").visible, "the plate would go with it");
    s.0.undo().unwrap();
    s.on(&["Other"], "mesh.boolean_bake", json!({"cutters": "delete"}));
    assert_eq!(s.tree(), ["Plate", "Other"]);
}

#[test]
fn duplicating_the_target_with_its_cutters_makes_another_live_boolean() {
    for linked in [false, true] {
        let mut s = cut_twice();
        s.select(&["Plate", "Pin", "Pin2"]);
        s.0.hold_work(true);
        s.0.start(&call("edit.duplicate", json!({"linked": linked}))).unwrap();
        assert!(s.0.work().is_none(), "the copies stand to each other as the others do");
        s.0.hold_work(false);
        // The names are numbered from the first free one.
        let copies = s.selected();
        let (plate, pin) = (copies[0].clone(), copies[1].clone());
        assert_eq!(cutters(&s, &plate), copies[1..]);
        assert_eq!(cutters(&s, "Plate"), ["Pin", "Pin2"], "no more than before");
        s.set(&pin, json!({"translate": [-2, 0, 0]}));
        holds(&s, &plate, 15.25);
        holds(&s, "Plate", 14.75);
        explained(s.doc());
        // Also as a group, once more and again.
        s.select(&["Plate", "Pin", "Pin2"]);
        s.run("edit.group", json!({"name": "Set"}));
        s.run("edit.duplicate_special", json!({"copies": 2, "linked": linked, "translate": [0, 5, 0], "rotate": [0, 30, 0]}));
        s.run("edit.repeat_duplicate", json!({}));
        assert_eq!(s.doc().live_report().len(), 5);
        explained(s.doc());
    }
}

#[test]
fn duplicating_the_target_alone_gives_its_result() {
    let mut s = cut();
    s.select(&["Plate"]);
    let out = s.run("edit.duplicate", json!({}));
    assert_eq!(notes(&out), "'Plate1' is an ordinary mesh: not all of the cutters were copied");
    let linked = s.on(&["Plate"], "edit.duplicate", json!({"linked": true}));
    assert_eq!(notes(&linked), "");
    assert!(s.doc().live_of(s.id("Plate2")).is_none() && state(&s, "Plate2") == Some(LiveState::Current));
    step_to(&mut s, "Pin", 2.0);
    let volumes = ["Plate", "Plate1", "Plate2"].map(|n| volume(&s, n));
    assert!(volumes.iter().zip([15.5, 15.0, 15.5]).all(|(a, b)| (a - b).abs() < 1e-9), "{volumes:?}");
    // The linked one has a place of its own, which does not count.
    s.set("Plate2", json!({"translate": [0, 9, 0]}));
    current(&s, "Plate");
    // Separated, it keeps what it shows. The target goes on.
    let out = s.on(&["Plate2"], "modify.make_unique", json!({}));
    assert_eq!(notes(&out), "'Plate2' keeps the result as an ordinary mesh");
    current(&s, "Plate");
    assert!(state(&s, "Plate2").is_none());
    s.0.undo().unwrap();
    let out = s.on(&["Plate"], "modify.make_unique", json!({}));
    assert_eq!(notes(&out), "'Plate2' keeps the result as an ordinary mesh");
    current(&s, "Plate");
    s.0.undo().unwrap();
    // Without the target there is nothing to follow.
    let out = s.on(&["Plate"], "edit.delete", json!({}));
    assert_eq!(notes(&out), "'Plate2' keeps the result as an ordinary mesh");
    holds(&s, "Plate2", 15.5);
    assert!(s.node("Pin").visible && s.doc().cutters().is_empty());
}

#[test]
fn copies_of_a_cutter_cut_too() {
    let mut s = cut();
    s.set("Pin", json!({"scale": [0.2, 1, 0.2], "translate": [-1.5, 0, 0]}));
    s.create("Last", json!({"width": 9, "height": 9, "depth": 1.8, "position": [0, 0, 1.1]}));
    s.select(&["Plate", "Last"]);
    s.run(CUT, json!({"live": true}));
    s.select(&["Pin"]);
    let out = s.run("edit.duplicate_special", json!({"copies": 5, "translate": [0.5, 0, 0]}));
    assert_eq!(notes(&out), "'Pin1', 'Pin2', 'Pin3' and 2 more cut 'Plate' as well");
    assert_eq!(cutters(&s, "Plate"), ["Pin", "Pin1", "Pin2", "Pin3", "Pin4", "Pin5", "Last"]);
    holds(&s, "Plate", 4.0 * 2.2 - 6.0 * 0.04);
    s.run("edit.duplicate", json!({}));
    explained(s.doc());
    s.0.undo().unwrap();
    s.on(&["Plate"], "edit.set_locked", json!({"locked": true}));
    s.select(&["Pin"]);
    assert_eq!(s.refused("edit.duplicate", json!({})), "'Plate' is locked, and this would cut it anew");
}

#[test]
fn deleting_the_target_frees_the_cutters() {
    let mut s = cut_twice();
    s.select(&["Pin2", "Plate"]);
    s.run("edit.parent", json!({}));
    s.on(&["Plate"], "edit.delete", json!({}));
    assert_eq!((s.tree(), s.node("Pin").visible), (vec!["Pin".to_owned()], true), "what was below goes along");
    s.select(&["Pin"]);
    assert!(s.0.availability("mesh.boolean_release").reason.is_some());
}

#[test]
fn hidden_and_locked_objects() {
    let mut s = cut();
    s.on(&["Pin"], "edit.set_visible", json!({"visible": false}));
    step_to(&mut s, "Pin", 2.0);
    holds(&s, "Plate", 15.5);
    s.on(&["Plate"], "edit.set_visible", json!({"visible": false}));
    step_to(&mut s, "Pin", 1.0);
    holds(&s, "Plate", 15.0);
    // A locked cutter is still read.
    s.on(&["Pin"], "edit.set_locked", json!({"locked": true}));
    step_to(&mut s, "Plate", -1.0);
    holds(&s, "Plate", 15.5);
    s.on(&["Pin"], "edit.set_locked", json!({"locked": false}));

    s.on(&["Plate"], "edit.set_locked", json!({"locked": true}));
    let why = "'Plate' is locked, and this would cut it anew";
    let mut no = |command: &str, p: Value| {
        s.select(&["Pin"]);
        assert_eq!(s.refused(command, p), why, "{command}");
    };
    no("transform.move", json!({"delta": [1, 0, 0]}));
    no("mesh.triangulate", json!({}));
    no("shape.set_param", json!({"param": "width", "value": 2}));
    no("edit.delete", json!({}));
    no("edit.duplicate", json!({}));
    no("modify.freeze", json!({}));
    s.select(&["Pin"]);
    for command in ["mesh.boolean_release", "mesh.boolean_swap", "mesh.boolean_bake"] {
        assert_eq!(s.refused(command, json!({})), "'Plate' is locked");
    }
    // What does not change it is fine.
    s.on(&["Pin"], "edit.rename", json!({"name": "Peg"}));
    s.on(&["Peg"], "edit.group", json!({}));
    explained(s.doc());
    // Through a chain as well.
    let mut s = chain();
    s.on(&["Plate"], "edit.set_locked", json!({"locked": true}));
    s.select(&["Drill"]);
    assert_eq!(s.refused("transform.move", json!({"delta": [0, 0, 0.1]})), why);
}

/// The drill makes the pin a tube, and that is cut out of the plate.
fn chain() -> Scene {
    let mut s = cut();
    s.create("Drill", json!({"width": 0.5, "height": 5, "depth": 0.5}));
    s.select(&["Pin", "Drill"]);
    s.run(CUT, json!({"live": true}));
    s
}

#[test]
fn a_cutter_can_be_cut_itself() {
    let mut s = chain();
    holds(&s, "Pin", 2.25);
    holds(&s, "Plate", 15.25);
    s.create("Slot", json!({"width": 0.25, "height": 9, "depth": 0.25}));
    s.select(&["Drill", "Slot"]);
    s.run(CUT, json!({"live": true}));
    holds(&s, "Plate", 15.25 - 0.0625);
    // The far end of the chain moves everything, in the right order.
    s.set("Slot", json!({"translate": [0.25, 0, 0]}));
    holds(&s, "Drill", 5.0 * (0.25 - 0.03125));
    holds(&s, "Plate", 15.25 - 0.03125);
    explained(s.doc());
    // Only what is ready is computed.
    s.0.hold_work(true);
    quick(&mut s, "transform.set", &["Slot"], json!({"translate": [0, 0, 0]}));
    assert_eq!(s.0.work().unwrap().label, "Boolean of Drill");
    for n in ["Drill", "Pin", "Plate"] {
        assert_eq!(state(&s, n), Some(LiveState::Working), "{n}");
    }
    s.0.hold_work(false);
    s.0.finish(None);
    explained(s.doc());
    // When the inner one fails, the outer one does not claim to be right.
    s.pick("Slot", "faces", &[1]);
    s.run("edit.delete", json!({}));
    assert!(matches!(state(&s, "Drill"), Some(LiveState::Failed(_))));
    assert_eq!(state(&s, "Pin"), Some(LiveState::Failed("its cutter 'Drill' has no present result".into())));
}

#[test]
fn nothing_can_cut_itself() {
    let mut s = chain();
    s.select(&["Drill", "Plate"]);
    assert_eq!(s.refused(CUT, json!({"live": true})), "'Plate' is cut by 'Drill', so it cannot cut it");
    // Another occurrence of the target is the same mesh.
    s.on(&["Plate"], "edit.duplicate", json!({"linked": true}));
    s.select(&["Plate", "Plate1"]);
    assert_eq!(s.refused(CUT, json!({"live": true})), "'Plate1' shares the shape of 'Plate', so it cannot cut it");
    s.select(&["Pin", "Plate1"]);
    assert_eq!(s.refused(CUT, json!({"live": true})), "'Plate1' is cut by 'Pin', so it cannot cut it");
    // Without the relation it can.
    s.select(&["Drill", "Plate1"]);
    s.run(COMMON, json!({"keep": true}));
    holds(&s, "Pin", 3.0 - 0.25);
    explained(s.doc());
}

#[test]
fn one_shot_booleans_and_combine_take_the_result() {
    let mut s = cut();
    s.create("Bar", json!({"width": 1, "height": 1, "depth": 1, "position": [1.5, 0, 1.5]}));
    // The target survives: baked.
    s.select(&["Plate", "Bar"]);
    let out = s.run(CUT, json!({"keep": true}));
    assert!(notes(&out).contains("This edit bakes"), "{}", notes(&out));
    holds(&s, "Plate", 14.0);
    assert!(!s.node("Pin").visible);
    assert_eq!(s.doc().shape_of(s.id("Plate")).unwrap().cut_faces.len(), 2, "those of this cut");
    s.0.undo().unwrap();
    // It is used up.
    s.select(&["Bar", "Plate"]);
    s.run("mesh.combine", json!({}));
    holds(&s, "Bar", 16.0);
    assert!(!s.node("Pin").visible && s.doc().cutters().is_empty());
    s.0.undo().unwrap();
    // A cutter is used up.
    s.select(&["Bar", "Pin"]);
    let out = s.run("mesh.boolean_union", json!({}));
    assert_eq!(notes(&out).split(" | ").last(), Some("'Pin' no longer cuts 'Plate'"));
    holds(&s, "Plate", 16.0);
    s.0.undo().unwrap();
    // The cutter takes its target in, and stays to be seen.
    s.select(&["Pin", "Plate"]);
    s.run("mesh.boolean_union", json!({}));
    holds(&s, "Pin", 18.0);
    assert!(s.node("Pin").visible && s.tree() == ["Bar", "Pin"] || s.tree() == ["Pin", "Bar"]);
}

#[test]
fn a_copy_of_a_target_can_be_cut_on() {
    let mut s = cut();
    s.on(&["Plate"], "edit.duplicate", json!({"linked": true}));
    s.create("Bar", json!({"width": 1, "height": 1, "depth": 1, "position": [1.5, 0, 1.5]}));
    s.select(&["Plate1", "Bar"]);
    let out = s.run(CUT, json!({"live": true}));
    assert_eq!(notes(&out), "'Plate1' no longer shares its shape");
    step_to(&mut s, "Pin", 9.0);
    holds(&s, "Plate", 16.0);
    holds(&s, "Plate1", 14.0);
    explained(s.doc());
}

#[test]
fn swapping_turns_a_boolean_around() {
    let mut s = cut();
    let before = s.doc().clone();
    let out = s.run("mesh.boolean_swap", json!({}));
    assert_eq!((out.message.as_str(), s.selected()), ("Swap: 'Plate' cuts 'Pin' now", vec!["Plate".to_owned()]));
    holds(&s, "Pin", 2.0);
    holds(&s, "Plate", 16.0);
    assert!(s.doc().shape_of(s.id("Plate")).unwrap().source.is_some());
    s.run("mesh.boolean_swap", json!({}));
    let live = |d: &Document, n: NodeId| d.live_of(n).cloned();
    let plate = s.id("Plate");
    assert!(live(s.doc(), plate).unwrap().same_definition(&live(&before, plate).unwrap()));
    assert!(s.doc().mesh_of(plate).unwrap() == before.mesh_of(plate).unwrap() && s.doc().same_as(&before));
    // The target alone says enough when there is one cutter.
    s.select(&["Plate"]);
    s.run("mesh.boolean_swap", json!({}));
    holds(&s, "Pin", 2.0);
    // Of several, one has to be named. The rest stays with the old target.
    let mut s = cut_twice();
    s.select(&["Plate"]);
    assert_eq!(s.refused("mesh.boolean_swap", json!({})), "'Plate' has several cutters; select the one to swap with");
    s.select(&["Pin"]);
    s.run("mesh.boolean_swap", json!({}));
    assert_eq!((cutters(&s, "Pin"), cutters(&s, "Plate")), (vec!["Plate".to_owned()], vec!["Pin2".to_owned()]));
    explained(s.doc());
    s.select(&["Plate"]);
    assert!(s.refused("mesh.boolean_swap", json!({})).contains("is the target of a live boolean itself"));
    // Plain meshes only change their order.
    let mut s = Scene::new();
    s.create("A", json!({}));
    s.create("B", json!({}));
    s.select(&["A", "B"]);
    s.run("mesh.boolean_swap", json!({}));
    assert_eq!((s.selected(), applied(&s)), (vec!["B".to_owned(), "A".into()], 2));
}

#[test]
fn the_kind_can_be_changed() {
    let mut s = cut_twice();
    s.select(&["Pin2"]);
    s.run("mesh.boolean_kind", json!({"kind": "union"}));
    holds(&s, "Plate", 15.0 + 0.5);
    assert!(!s.run("mesh.boolean_kind", json!({"kind": "union"})).changed);
    s.select(&["Plate"]);
    s.run("mesh.boolean_kind", json!({"kind": "union"}));
    holds(&s, "Plate", 16.0 + 2.0 + 0.5);
    // Making it again does the same.
    s.select(&["Plate", "Pin"]);
    s.run(CUT, json!({"live": true}));
    assert_eq!(cutters(&s, "Plate"), ["Pin", "Pin2"]);
    holds(&s, "Plate", 15.5);
    s.create("Loose", json!({}));
    let why = "Select the target or a cutter of a live boolean";
    assert_eq!(s.0.availability("mesh.boolean_kind").reason.as_deref(), Some(why));
    assert_eq!(s.refused("mesh.boolean_kind", json!({})), why);
    assert!(s.0.availability("mesh.boolean_bake").reason.is_some() && s.0.availability("mesh.boolean_swap").reason.is_some());
}

#[test]
fn a_target_and_a_cutter_together_mean_what_is_between_them() {
    // The pin cuts two plates.
    let mut s = cut();
    s.create("Other", json!({"width": 4, "height": 1, "depth": 4, "position": [0, 5, 0]}));
    s.select(&["Other", "Pin"]);
    s.run(ADD, json!({"live": true}));
    let kinds = |s: &Scene| ["Plate", "Other"].map(|n| steps(s, n)[0].1);
    assert_eq!(kinds(&s), [BooleanKind::Difference, BooleanKind::Union]);
    s.on(&["Plate", "Pin"], "mesh.boolean_kind", json!({"kind": "intersection"}));
    assert_eq!(kinds(&s), [BooleanKind::Intersection, BooleanKind::Union]);
    s.on(&["Pin"], "mesh.boolean_kind", json!({"kind": "difference"}));
    assert_eq!(kinds(&s), [BooleanKind::Difference; 2]);
    s.on(&["Pin", "Other"], "mesh.boolean_swap", json!({}));
    assert_eq!((cutters(&s, "Pin"), cutters(&s, "Plate")), (vec!["Other".to_owned()], vec!["Pin".to_owned()]));
    s.run("edit.undo", json!({}));
    s.on(&["Pin", "Other"], "mesh.boolean_release", json!({}));
    assert!(s.doc().live_of(s.id("Other")).is_none() && s.doc().live_of(s.id("Plate")).is_some());
    explained(s.doc());

    // In a chain the middle one is a cutter and a target.
    let mut s = chain();
    let names: Vec<String> = s.tree();
    let of = |s: &Scene| names.iter().map(|n| s.doc().live_of(s.id(n)).map(|_| steps(s, n))).collect::<Vec<_>>();
    let before = of(&s);
    let top = names.iter().find(|n| s.doc().targets_of(s.id(n)).is_empty()).unwrap().clone();
    let middle = steps(&s, &top)[0].0.clone();
    s.on(&[&top, &middle], "mesh.boolean_kind", json!({"kind": "union"}));
    assert_eq!(steps(&s, &top)[0].1, BooleanKind::Union);
    let changed = of(&s).iter().zip(&before).filter(|(a, b)| a != b).count();
    assert_eq!(changed, 1, "what cuts the middle one stays as it was");
}

#[test]
fn the_faces_of_the_cut_and_the_other_side_can_be_selected() {
    let mut s = cut_twice();
    let picked = |s: &Scene| (s.0.selection().objects().to_vec(), s.0.selection().components().len());
    let undo = applied(&s);
    // From the cutter, from the target and from its components. A square pin leaves four walls.
    for from in ["Pin", "Plate"] {
        s.select(&[from]);
        let out = s.run("select.cut_faces", json!({}));
        assert_eq!((out.message.as_str(), picked(&s)), ("Select 8 cut faces", (vec![s.id("Plate")], 8)));
    }
    let doc = s.doc();
    let mesh = doc.mesh_of(s.id("Plate")).unwrap();
    for (_, c) in s.0.selection().components() {
        let mesh_core::ComponentId::Face(f) = *c else { panic!("{c:?}") };
        let at = mesh.face_center(mesh.face(f).unwrap());
        assert!(at.x.abs() < 1.8 && at.z.abs() < 0.6 && at.y.abs() < 1e-9, "{at}");
    }
    assert_eq!(s.run("select.cut_faces", json!({})).message, "Select 8 cut faces");
    s.run("select.boolean_partner", json!({}));
    assert_eq!(s.selected(), ["Pin", "Pin2"]);
    assert_eq!(s.run("select.boolean_partner", json!({})).message, "Select Plate");
    assert_eq!((s.selected(), applied(&s)), (vec!["Plate".to_owned()], undo));

    // They are followed through an edit, which bakes, and a one-shot boolean has them as well.
    let mut s = cut();
    s.select(&["Pin"]);
    s.run("select.cut_faces", json!({}));
    s.run("edit_mesh.inset", json!({"amount": 0.1}));
    assert!(s.doc().live_of(s.id("Plate")).is_none());
    s.select(&["Plate"]);
    s.run("select.cut_faces", json!({}));
    assert!(s.0.selection().components().len() >= 4);
    let mut s = Scene::new();
    s.create("Plate", json!({"width": 4, "height": 1, "depth": 4}));
    let why = "No selected mesh has faces made by a boolean";
    assert_eq!(s.0.availability("select.cut_faces").reason.as_deref(), Some(why));
    assert_eq!(s.refused("select.cut_faces", json!({})), why);
    assert!(s.0.availability("select.boolean_partner").reason.is_some());
    s.create("Pin", json!({"width": 1, "height": 3, "depth": 1}));
    s.select(&["Plate", "Pin"]);
    s.run(CUT, json!({}));
    s.run("select.cut_faces", json!({}));
    assert_eq!(s.0.selection().components().len(), 4);
}

#[test]
fn picks_and_saved_sets_keep_what_still_means_the_same() {
    let mut s = cut();
    let plate = s.id("Plate");
    let shape = |s: &Scene| s.doc().shape_of(s.id("Plate")).unwrap().clone();
    let hole = shape(&s).cut_faces.iter().next().unwrap().0;
    let side = {
        let m = shape(&s).mesh;
        m.faces().iter().find(|f| m.face_normal(f).x > 0.9 && m.face_center(f).x > 1.9).unwrap().id.0
    };
    s.pick("Plate", "faces", &[side, hole]);
    s.run("select.save_set", json!({"name": "both"}));
    s.pick("Plate", "faces", &[hole]);
    s.run("select.save_set", json!({"name": "wall"}));
    s.select(&["Plate"]);
    s.run("select.save_set", json!({"name": "all"}));
    let size = |s: &Scene, n: &str| s.doc().sets.get(n).map(Vec::len);
    // The same faces with other corners: nothing is lost.
    step_to(&mut s, "Pin", 0.5);
    assert_eq!((size(&s, "both"), size(&s, "wall")), (Some(2), Some(1)));
    // Over the edge there are other faces.
    s.pick("Plate", "faces", &[side, hole]);
    let out = s.on(&["Pin"], "transform.set", json!({"translate": [2, 0, 0]}));
    let said = "'Plate' was cut anew; saved sets lost components of it: 'both' and 'wall'";
    assert!(out.notes.iter().any(|n| n.warning && n.message == said), "{}", notes(&out));
    assert_eq!((size(&s, "both"), size(&s, "wall"), size(&s, "all")), (Some(1), None, Some(1)));
    assert!(s.0.selection().components().iter().all(|(n, c)| *n == plate && c.raw() == side));
    s.0.undo().unwrap();
    assert_eq!((size(&s, "both"), size(&s, "wall")), (Some(2), Some(1)), "every state has its own");
}

fn args(command: &str, s: &Scene) -> Option<Map<String, Value>> {
    let spec = s.0.specs().find(|c| c.id == command)?;
    let mut out = Map::new();
    for p in spec.params.iter().filter(|p| p.default == ParamDefault::Required) {
        let v = match p.kind {
            ParamKind::Length | ParamKind::Number => json!(0.05),
            ParamKind::Angle => json!(30),
            ParamKind::Integer => json!(1),
            ParamKind::Bool => json!(true),
            ParamKind::Choice(c) => json!(c[0]),
            ParamKind::Text if command == "transform.edit_channel" => json!("+=0.1"),
            ParamKind::Text if command == "shape.set_param" => json!("width"),
            ParamKind::Text => json!("Example"),
            ParamKind::Json if command == "shape.set_param" => json!(3),
            ParamKind::Json => json!({"nodes": ["Plate"]}),
            _ => json!([0.05, 0.1, 0.15]),
        };
        out.insert(p.name.to_owned(), v);
    }
    // Enough to do something.
    let extra = match command {
        "transform.move" => json!({"delta": [0.05, 0.02, 0]}),
        "transform.rotate" => json!({"angle": 10}),
        "transform.scale" => json!({"factor": [1.1, 1, 1]}),
        "transform.set" => json!({"rotate": [0, 10, 0]}),
        "edit_mesh.bevel" => json!({"width": 0.05}),
        "edit_mesh.extrude" => json!({"distance": 0.1}),
        "edit_mesh.inset" => json!({"amount": 0.05}),
        "mesh.mirror" => json!({"offset": 5}),
        _ => json!({}),
    };
    out.extend(extra.as_object()?.clone());
    Some(out)
}

/// Every command there is, on every kind of selection on a live boolean. None of them is named here: the result is
/// explained by what is in the scene afterwards, or the boolean has ended and it was said.
#[test]
fn whatever_is_done_the_result_is_explained_or_the_boolean_has_ended() {
    let commands: Vec<&'static str> = Scene::new().0.specs().map(|c| c.id).collect();
    let (mut baked, mut followed) = (BTreeSet::new(), BTreeSet::new());
    let states = ["target", "cutter", "both", "vertices", "edges", "faces", "cutter face", "copy"];
    let results: Vec<_> = std::thread::scope(|scope| {
        let runs = states.map(|state| {
            let commands = &commands;
            scope.spawn(move || {
                let (mut baked, mut followed) = (BTreeSet::new(), BTreeSet::new());
                for command in commands {
                    if command.starts_with("edit.undo") || *command == "edit.redo" {
                        continue;
                    }
                    let mut s = cut_twice();
                    // Something to freeze and to reset.
                    s.set("Plate", json!({"rotate": [0, 15, 0], "translate": [0.1, 0, 0]}));
                    s.on(&["Plate"], "edit.duplicate", json!({"linked": true}));
                    let mesh = s.doc().mesh_of(s.id("Plate")).unwrap().clone();
                    match state {
                        "target" => s.select(&["Plate"]),
                        "cutter" => s.select(&["Pin"]),
                        "both" => s.select(&["Plate", "Pin"]),
                        "copy" => s.select(&["Plate1"]),
                        "cutter face" => s.pick("Pin", "faces", &[1, 2]),
                        "vertices" => s.pick("Plate", "vertices", &mesh.edges()[0].v.map(|v| v.0)),
                        "edges" => s.pick("Plate", "edges", &[mesh.edges()[0].id.0]),
                        _ => s.pick("Plate", "faces", &[mesh.faces()[0].id.0]),
                    }
                    let Some(params) = args(command, &s) else { panic!("{command}") };
                    let before = s.0.committed().clone();
                    // This also undoes and redoes it.
                    let Ok(out) = s.try_run(command, Value::Object(params)) else { continue };
                    let what = format!("{command} on {state}: {}", notes(&out));
                    let doc = &s.0.committed().doc;
                    let failed = doc.live_report().into_iter().any(|r| matches!(r.state, LiveState::Failed(_)));
                    assert!(!failed || notes(&out).contains("shows its last result"), "{what}");
                    if !failed {
                        println!("{what}");
                        explained(doc);
                    }
                    if let Some(plate) = doc.node(doc_id(&before.doc, "Plate")) {
                        let was = before.doc.live_of(plate.id).unwrap();
                        match doc.live_of(plate.id) {
                            Some(now) => {
                                let mesh = doc.mesh_of(plate.id).unwrap();
                                if !Arc::ptr_eq(mesh, before.doc.mesh_of(plate.id).unwrap()) {
                                    followed.insert(*command);
                                }
                                assert!(!now.steps.is_empty(), "{what}");
                            }
                            None if Arc::ptr_eq(doc.mesh_of(plate.id).unwrap(), &was.base) => {}
                            None => {
                                let said = notes(&out).contains("This edit bakes") || command.ends_with("_bake");
                                assert!(said, "{what}");
                                baked.insert(*command);
                            }
                        }
                    }
                    s.0.undo().ok();
                    explained(s.doc());
                    let now = &s.0.committed().doc;
                    let live = now.live_of(s.id("Plate")).expect("undo brings it back");
                    assert!(live.same_definition(before.doc.live_of(s.id("Plate")).unwrap()), "{what}");
                }
                (baked, followed)
            })
        });
        runs.into_iter().map(|r| r.join().unwrap()).collect()
    });
    for (b, f) in results {
        baked.extend(b);
        followed.extend(f);
    }
    println!("baked: {baked:?}\nfollowed: {followed:?}");
    for c in ["edit_mesh.bevel", "mesh.reverse", "modify.freeze", "modify.bake_in_place", "transform.move", "mesh.smooth"] {
        assert!(baked.contains(c), "{c} should have baked");
    }
    for c in ["transform.move", "mesh.triangulate", "edit.duplicate", "shape.set_param", "edit_mesh.extrude"] {
        assert!(followed.contains(c), "{c} should have changed the result");
    }
}

fn doc_id(doc: &Document, name: &str) -> NodeId {
    doc.find(name).unwrap()
}

#[test]
fn a_flat_or_far_placement_is_a_failure_and_not_an_endless_job() {
    let mut s = cut();
    let mut doc = s.doc().clone();
    let pin = s.id("Pin");
    doc.edit(pin).unwrap().transform.scale = DVec3::new(1.0, 0.0, 1.0);
    s.0.load_document(doc.clone(), true);
    s.0.finish(None);
    assert!(matches!(state(&s, "Plate"), Some(LiveState::Failed(_))) && s.0.take_notices().len() == 1);
    doc.edit(pin).unwrap().transform.scale = DVec3::ONE;
    let plate = s.id("Plate");
    doc.edit(plate).unwrap().transform.scale = DVec3::new(1.0, 0.0, 1.0);
    s.0.load_document(doc, true);
    s.0.finish(None);
    assert!(matches!(state(&s, "Plate"), Some(LiveState::Failed(_))) && s.0.work().is_none());
    assert_eq!(s.doc().world_matrix(pin), DAffine3::IDENTITY);
}

#[test]
fn other_work_goes_on_beside_a_live_boolean() {
    let mut s = cut();
    s.create("A", json!({"position": [20, 0, 0]}));
    s.create("B", json!({"position": [20.5, 0, 0]}));
    s.0.hold_work(true);
    quick(&mut s, "transform.set", &["Pin"], json!({"translate": [2, 0, 0]}));
    let out = quick(&mut s, ADD, &["A", "B"], json!({}));
    assert!(out.pending.is_some());
    // The live one first. Undo takes back the command, not the move.
    assert_eq!(s.0.work().unwrap().label, "Boolean of Plate");
    // A one-shot that needs the old result is refused.
    let e = s.0.start(&call(CUT, json!({})).on(on(&["Plate", "A"]))).unwrap_err();
    assert!(matches!(e, CommandError::Busy(_)), "{e:?}");
    let steps = applied(&s);
    assert_eq!(s.0.start(&CommandCall::new("edit.undo")).unwrap().message, "Cancelled Union");
    assert!(s.0.pending().is_none() && applied(&s) == steps && s.world("Pin").translation.x == 2.0);
    assert_eq!((state(&s, "Plate"), s.0.work().unwrap().label.as_str()), (Some(LiveState::Working), "Boolean of Plate"));
    let events = s.0.poll();
    assert!(events.len() == 1 && events[0].told && events[0].id == out.pending.unwrap());
    // Asked for again, it comes when the live one is done.
    quick(&mut s, ADD, &["A", "B"], json!({}));
    s.0.hold_work(false);
    let events = s.0.finish(None);
    assert!(events.len() == 1 && events[0].result.is_ok());
    holds(&s, "Plate", 15.5);
    assert_eq!(s.tree(), ["Plate", "Pin", "A"]);
}

/// Long runs of edits, undo and redo with results coming late. In the end every result belongs to what is there, and
/// going all the way back and forth gives the same scenes.
#[test]
fn random_edits_never_leave_a_wrong_result() {
    let compared = std::cell::Cell::new(0);
    for seed in 1..=24u64 {
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut next = move |n: usize| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 20) as usize % n
        };
        let mut s = chain();
        let mut log = Vec::new();
        for _ in 0..60 {
            let names: Vec<String> = s.0.committed().doc.walk().iter().map(|(_, n)| n.name.clone()).collect();
            if names.is_empty() {
                break;
            }
            let pick = names[next(names.len())].clone();
            let other = names[next(names.len())].clone();
            let mut number = || (next(17) as f64 - 8.0) / 8.0;
            let v = [number(), number() * 0.3, number()];
            let live = if v[0] > 0.0 { CUT } else { ADD };
            let (command, on_, p) = match next(16) {
                0..=3 => ("transform.set", vec![pick], json!({"translate": v})),
                4 => ("transform.set", vec![pick], json!({"rotate": [v[0] * 40.0, v[2] * 90.0, 0]})),
                5 => ("shape.set_param", vec![pick], json!({"param": "width", "value": 0.6 + v[0].abs()})),
                6 | 7 => (live, vec![pick, other], json!({"live": true})),
                8 => ("edit.duplicate", vec![pick], json!({"linked": v[0] > 0.0})),
                9 => ("edit.delete", vec![pick], json!({})),
                10 => ("mesh.boolean_swap", vec![pick], json!({})),
                11 => ("mesh.boolean_release", vec![pick], json!({})),
                12 => ("mesh.triangulate", vec![pick], json!({})),
                13 => ("edit.parent", vec![pick, other], json!({})),
                14 => ("edit.undo", vec![], json!({})),
                _ => ("edit.redo", vec![], json!({})),
            };
            // Small enough to stay quick.
            if names.len() > 9 && command == "edit.duplicate" {
                continue;
            }
            s.0.hold_work(next(3) > 0);
            let mut c = call(command, p);
            if !on_.is_empty() {
                c = c.on(Targets { nodes: on_.clone(), ..Targets::default() });
            }
            let ok = s.0.start(&c).is_ok();
            log.push(format!("{command} {on_:?} {ok}"));
            if next(4) == 0 {
                s.0.hold_work(false);
                s.0.finish(None);
            }
        }
        s.0.hold_work(false);
        s.0.finish(None);
        let good = |s: &Scene| {
            let doc = &s.0.committed().doc;
            let report = doc.live_report();
            assert!(report.iter().all(|r| r.state != LiveState::Working), "seed {seed}: {log:#?}");
            if report.iter().all(|r| r.state == LiveState::Current) {
                explained(doc);
                compared.set(compared.get() + report.len());
            }
        };
        good(&s);
        let end = s.0.committed().doc.clone();
        let mut states = vec![end];
        while s.0.undo().is_ok() {
            s.0.finish(None);
            good(&s);
            states.push(s.0.committed().doc.clone());
        }
        while let Some(want) = states.pop() {
            assert!(s.0.committed().doc.same_as(&want), "seed {seed}: {log:#?}");
            s.0.redo().ok();
            s.0.finish(None);
        }
    }
    assert!(compared.get() > 200, "{} results compared", compared.get());
}
