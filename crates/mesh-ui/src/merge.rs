//! Several windows on one profile. Each of them writes only what was changed in it, into the file as it
//! is at that moment, so no window takes back what another one did.
//!
//! Everything here compares three states: `before`, what this window wrote or read last; `now`, what
//! it has; and `file`, what is on disk. Where both sides changed the same thing, this one is the later
//! change and counts.

use mesh_store::Profile;
use serde_json::{Map, Value};

type Side<'a> = Option<&'a Value>;

/// The content of `file` with the changes from `before` to `now`.
pub fn merge_profile(before: &Profile, now: &Profile, file: &Profile) -> Result<Profile, serde_json::Error> {
    let [b, n, f] = [serde_json::to_value(before)?, serde_json::to_value(now)?, serde_json::to_value(file)?];
    let all = each(Some(&b), Some(&n), Some(&f), |name, b, n, f| match name {
        "options" => each(b, n, f, |_, b, n, f| options(b, n, f)),
        "recent_files" => recent(b, n, f),
        "sections" => each(b, n, f, |name, b, n, f| match name {
            "keymap" => each(b, n, f, |_, b, n, f| list(b, n, f, whole)),
            "shelves" => each(b, n, f, |_, b, n, f| list(b, n, f, shelf)),
            // An arrangement is one thing: parts of two do not make a third.
            _ => whole(b, n, f),
        }),
        _ => whole(b, n, f),
    });
    serde_json::from_value(all.unwrap_or_default())
}

fn whole(before: Side<'_>, now: Side<'_>, file: Side<'_>) -> Option<Value> {
    if now == before { file } else { now }.cloned()
}

/// Goes through the entries of three objects. Anything else counts as a whole.
fn each(
    before: Side<'_>,
    now: Side<'_>,
    file: Side<'_>,
    of: impl Fn(&str, Side<'_>, Side<'_>, Side<'_>) -> Option<Value>,
) -> Option<Value> {
    let (Some(Value::Object(n)), Some(Value::Object(f))) = (now, file) else { return whole(before, now, file) };
    let b = before.and_then(Value::as_object);
    let mut out = Map::new();
    for name in f.keys().chain(n.keys().filter(|k| !f.contains_key(*k))) {
        let v = of(name, b.and_then(|b| b.get(name)), n.get(name), f.get(name));
        out.extend(v.map(|v| (name.clone(), v)));
    }
    Some(Value::Object(out))
}

fn options(before: Side<'_>, now: Side<'_>, file: Side<'_>) -> Option<Value> {
    // Each camera drag may be there once, so the three go together.
    const DRAGS: [&str; 3] = ["orbit_drag", "pan_drag", "zoom_drag"];
    let get = |side: Side<'_>, name| side.and_then(|v| v.get(name)).cloned();
    let ours = DRAGS.iter().any(|d| get(before, d) != get(now, d));
    each(before, now, file, |name, b, n, f| if ours && DRAGS.contains(&name) { n.cloned() } else { whole(b, n, f) })
}

fn shelf(before: Side<'_>, now: Side<'_>, file: Side<'_>) -> Option<Value> {
    each(before, now, file, |_, b, n, f| list(b, n, f, whole))
}

/// Goes through three lists whose entries have a key, a name or only themselves to be known by.
fn list(
    before: Side<'_>,
    now: Side<'_>,
    file: Side<'_>,
    of: impl Fn(Side<'_>, Side<'_>, Side<'_>) -> Option<Value>,
) -> Option<Value> {
    if file == before {
        return now.cloned();
    }
    let (Some(Value::Array(n)), Some(Value::Array(f))) = (now, file) else { return whole(before, now, file) };
    /// The entries with what they are known by. Of several that are alike, also which one it is.
    fn known(list: &[Value]) -> Vec<((&Value, usize), &Value)> {
        let mut out: Vec<((&Value, usize), &Value)> = Vec::new();
        for v in list {
            let id = v.get("keys").or_else(|| v.get("name")).unwrap_or(v);
            let twins = out.iter().filter(|((o, _), _)| *o == id).count();
            out.push(((id, twins), v));
        }
        out
    }
    fn find<'a>(list: &[((&'a Value, usize), &'a Value)], id: (&Value, usize)) -> Side<'a> {
        list.iter().find(|(o, _)| *o == id).map(|(_, v)| *v)
    }
    let b = known(before.and_then(Value::as_array).map_or(&[], Vec::as_slice));
    let (n, f) = (known(n), known(f));
    let mut out: Vec<Value> = f.iter().filter_map(|(id, v)| of(find(&b, *id), find(&n, *id), Some(v))).collect();
    // What is new here, or was changed here and taken away there.
    out.extend(n.iter().filter(|(id, v)| find(&f, *id).is_none() && find(&b, *id) != Some(*v)).map(|(_, v)| (*v).clone()));
    Some(Value::Array(out))
}

/// The files opened here come first, then those of the file on disk.
fn recent(before: Side<'_>, now: Side<'_>, file: Side<'_>) -> Option<Value> {
    let (Some(Value::Array(b)), Some(Value::Array(n)), Some(Value::Array(f))) = (before, now, file) else {
        return whole(before, now, file);
    };
    if n == b {
        return file.cloned();
    }
    if n.is_empty() {
        // They were cleared.
        return now.cloned();
    }
    // What is still in its old order at the end was not opened since.
    let mut old = b.iter().rev();
    let rest = n.iter().rev().take_while(|x| old.any(|y| y == *x)).count();
    let opened = &n[..n.len() - rest];
    let gone = |x: &Value| b.contains(x) && !n.contains(x);
    let others = f.iter().filter(|x| !opened.contains(x) && !gone(x));
    Some(Value::Array(opened.iter().chain(others).cloned().collect()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[track_caller]
    fn check(before: Value, now: Value, file: Value, want: Value) {
        let of = |v: Value| serde_json::from_value::<Profile>(v).unwrap();
        let got = merge_profile(&of(before), &of(now), &of(file)).unwrap();
        assert_eq!(got, of(want));
    }

    #[test]
    fn options_of_two_windows_come_together() {
        let of = |v: Value| json!({"options": v});
        check(
            of(json!({"a": {"x": 1, "y": 1}, "b": {"x": 1}})),
            of(json!({"a": {"x": 2, "y": 1}, "c": {"z": 1}})),
            of(json!({"a": {"x": 3, "y": 3, "new": 1}, "b": {"x": 1}, "c": {"w": 1}, "d": {}})),
            of(json!({"a": {"x": 2, "y": 3, "new": 1}, "c": {"w": 1, "z": 1}, "d": {}})),
        );
        // Swapped here, and another one changed there: never the same drag twice.
        let drags = |o: Value| of(json!({"preferences.set": o}));
        let swapped = json!({"orbit_drag": "Alt+Middle", "pan_drag": "Alt+Left"});
        check(drags(json!({})), drags(swapped.clone()), drags(json!({"zoom_drag": "Alt+Middle"})), drags(swapped));
    }

    #[test]
    fn keys_and_shelves_come_together() {
        let of = |removed: Value, added: Value, buttons: Value| {
            json!({"sections": {"keymap": {"version": 2, "removed": removed, "added": added},
                "shelves": {"active": 0, "shelves": [{"name": "Mine", "buttons": buttons}, {"name": "Other", "buttons": []}]}}})
        };
        let key = |k: &str, c: &str| json!({"keys": k, "command": c});
        check(
            of(json!(["Q"]), json!([key("K", "a"), key("L", "a")]), json!([1, 1])),
            of(json!(["W"]), json!([key("K", "b"), key("M", "a")]), json!([1, 1, 2])),
            of(json!(["Q", "E"]), json!([key("K", "c"), key("L", "a"), key("N", "a")]), json!([1, 1, 3])),
            of(json!(["E", "W"]), json!([key("K", "b"), key("N", "a"), key("M", "a")]), json!([1, 1, 3, 2])),
        );
        // A key map of another kind is not mixed with this one.
        let map = |v: Value| json!({"sections": {"keymap": v}});
        let ours = json!({"version": 2, "removed": [], "added": []});
        check(map(json!({"version": 2})), map(ours.clone()), map(json!([key("K", "a")])), map(ours));
    }

    #[test]
    fn an_arrangement_is_kept_in_one_piece_and_unknown_things_stay() {
        let of = |work: Value, more: Value| json!({"sections": {"workspace": work, "future": more}, "later": more});
        let (a, b, c) = (json!({"x": 1, "y": 1}), json!({"x": 2, "y": 1}), json!({"x": 1, "y": 3}));
        check(of(a.clone(), json!(1)), of(b.clone(), json!(1)), of(c.clone(), json!(2)), of(b, json!(2)));
        check(of(a.clone(), json!(1)), of(a, json!(1)), of(c.clone(), json!(2)), of(c, json!(2)));
    }

    #[test]
    fn recent_files_of_both_are_listed_once() {
        let of = |v: Value| json!({"recent_files": v});
        for (before, now, file, want) in [
            (json!(["a", "b"]), json!(["x", "a", "b"]), json!(["y", "a", "b"]), json!(["x", "y", "a", "b"])),
            (json!(["a", "b"]), json!(["b", "a"]), json!(["y", "a", "b"]), json!(["b", "y", "a"])),
            (json!(["a", "b"]), json!(["a", "b"]), json!(["y"]), json!(["y"])),
            (json!(["a", "b"]), json!(["x", "a"]), json!(["y", "a", "b"]), json!(["x", "y", "a"])),
            (json!(["a"]), json!([]), json!(["y", "a"]), json!([])),
        ] {
            check(of(before), of(now), of(file), of(want));
        }
    }
}
