//! Edits that would need more memory than there is, and what copies share.

use mesh_core::memory::Memory;
use mesh_scene::{CommandCall, CommandError, Engine};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::Arc;

fn run(e: &mut Engine, id: &str, params: Value) -> Result<mesh_scene::CommandOutcome, CommandError> {
    e.run(&CommandCall { params: params.as_object().unwrap().clone(), ..CommandCall::new(id) })
}

fn sphere() -> Engine {
    let mut e = Engine::default();
    run(&mut e, "create.sphere", json!({"segments": 20, "rings": 20})).unwrap();
    e
}

/// A small computer.
fn little() -> Option<Memory> {
    Some(Memory { total: 2 << 30, free: 300 << 20 })
}

#[test]
fn what_does_not_fit_is_refused_before_it_starts() {
    let mut e = sphere();
    e.memory = little;
    let r = run(&mut e, "mesh.smooth", json!({"levels": 4}));
    let Err(CommandError::TooMuch(why)) = r else { panic!("{r:?}") };
    assert!(why.contains("99840 faces") && why.contains("about 143 MB") && why.contains("only 44 MB"), "{why}");
    assert_eq!((e.document().shapes().next().unwrap().mesh.faces().len(), e.history().len()), (400, 1));
    // One level less does, and it is the computer that sets the limit.
    run(&mut e, "mesh.smooth", json!({"levels": 3})).unwrap();
    e.undo().unwrap();
    e.memory = || Some(Memory { total: 64 << 30, free: 32 << 30 });
    run(&mut e, "mesh.smooth", json!({"levels": 4})).unwrap();
}

#[test]
fn the_estimate_counts_a_shared_mesh_once() {
    let mut e = sphere();
    for _ in 0..9 {
        run(&mut e, "edit.duplicate", json!({})).unwrap();
    }
    run(&mut e, "select.all", json!({})).unwrap();
    assert_eq!(e.selection().objects().len(), 10);
    e.memory = little;
    run(&mut e, "mesh.smooth", json!({"levels": 3})).unwrap();
    let meshes = |e: &Engine| e.document().shapes().map(|s| Arc::as_ptr(&s.mesh)).collect::<HashSet<_>>().len();
    assert_eq!((e.document().shapes().count(), meshes(&e)), (10, 1), "copies go on sharing");
    // All of them as one mesh do not share anything.
    assert!(matches!(run(&mut e, "mesh.combine", json!({})), Err(CommandError::TooMuch(_))));
    // An edit of one leaves the others alone.
    let one = e.document().roots()[0];
    run(&mut e, "select.set", json!({"items": {"nodes": [one]}})).unwrap();
    run(&mut e, "mesh.reverse", json!({})).unwrap();
    assert_eq!(meshes(&e), 2);
}

#[test]
fn old_undo_steps_make_room_for_new_ones() {
    let mut e = sphere();
    let steps = |e: &mut Engine| {
        let mut dropped = 0;
        for _ in 0..8 {
            let r = run(e, "mesh.smooth", json!({"levels": 2})).unwrap();
            dropped += usize::from(r.notes.iter().any(|n| n.message.contains("undo")));
            e.undo().unwrap();
            // As large, and not undone.
            let r = run(e, "mesh.reverse", json!({})).unwrap();
            dropped += usize::from(r.notes.iter().any(|n| n.message.contains("undo")));
        }
        dropped
    };
    run(&mut e, "mesh.smooth", json!({"levels": 2})).unwrap();
    e.memory = || Some(Memory { total: 64 << 30, free: 32 << 30 });
    assert_eq!(steps(&mut e), 0);
    let all = e.history().len();
    e.memory = || Some(Memory { total: 64 << 20, free: 32 << 30 });
    assert!(steps(&mut e) > 0);
    assert!(e.history().len() < all && e.undo().is_ok());
}
