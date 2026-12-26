//! Damaged, foreign and crafted files. Every one must be refused with a message, never a panic, a
//! hang or a wrong scene.

mod common;
use common::*;
use mesh_store::{StoreError, decode_polygon, encode_polygon, load};
use rusqlite::Connection;
use std::path::Path;

#[track_caller]
fn refuse(f: &Forge, path: &Path, text: &str) -> StoreError {
    f.write(path);
    refused(path, text)
}

#[track_caller]
fn refused(path: &Path, text: &str) -> StoreError {
    let e = load(path).expect_err("the file must be refused");
    assert!(e.to_string().contains(text), "expected '{text}' in: {e}");
    e
}

/// A valid forged file with SQL applied to it.
fn tampered(path: &Path, sql: &str) {
    Forge::new().write(path);
    let db = Connection::open(path).unwrap();
    db.execute_batch("PRAGMA foreign_keys = OFF; PRAGMA ignore_check_constraints = ON;").unwrap();
    db.execute_batch(sql).unwrap();
}

#[test]
fn the_forge_itself_is_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a");
    Forge::new().write(&path);
    assert_eq!(load(&path).unwrap().warnings, Vec::<String>::new());
}

#[test]
fn files_that_are_something_else() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a");
    assert!(matches!(load(&path), Err(StoreError::Io { .. })));
    assert!(matches!(load(dir.path()), Err(StoreError::NotASnapshot(_))));
    for data in [&b""[..], b"solid x", &[0; 4096]] {
        std::fs::write(&path, data).unwrap();
        refused(&path, "not an SQLite database");
    }
    tampered(&path, "PRAGMA application_id = 5");
    refused(&path, "another application");
    tampered(&path, "PRAGMA user_version = 0");
    refused(&path, "no format version");
    tampered(&path, "PRAGMA user_version = 2");
    assert!(matches!(refused(&path, "file version 2"), StoreError::UnsupportedFeature(_)));
    tampered(&path, "PRAGMA journal_mode = WAL");
    refused(&path, "write-ahead");
}

#[test]
fn tampered_containers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a");
    let cases = [
        (
            "UPDATE objects SET data = CAST(replace(CAST(data AS TEXT), '\"N\"', '\"M\"') AS BLOB) WHERE kind = 'scene.v1'",
            "digest",
        ),
        ("UPDATE objects SET kind = 'polygon.v2' WHERE kind = 'polygon.v1'", "digest"),
        ("UPDATE objects SET nbytes = nbytes + 1 WHERE kind = 'part.v1'", "recorded"),
        ("UPDATE objects SET codec = 'zstd' WHERE kind = 'part.v1'", "zstd"),
        ("DELETE FROM objects WHERE kind = 'polygon.v1'", "not there"),
        ("DELETE FROM header", "exactly one row"),
        ("UPDATE header SET root = 'x'", "not there"),
        ("UPDATE header SET document_id = '00000000-0000-0000-0000-000000000000'", "header"),
        ("UPDATE header SET root = (SELECT digest FROM objects WHERE kind = 'scene.v1')", "project.v1 record is expected"),
        ("DROP TABLE header", "'header' is missing"),
        ("ALTER TABLE objects RENAME COLUMN nbytes TO n", "no column 'nbytes'"),
        ("CREATE VIEW v AS SELECT 1", "views"),
        (
            "ALTER TABLE objects RENAME TO o2; CREATE VIEW objects AS WITH RECURSIVE r(x) AS (SELECT 1 UNION ALL SELECT x FROM r) SELECT x AS digest FROM r",
            "views",
        ),
        (
            "DROP TABLE objects; CREATE TABLE objects (digest TEXT PRIMARY KEY, kind TEXT, codec TEXT, nbytes INT, data BLOB AS (zeroblob(1000000000)))",
            "computed",
        ),
    ];
    for (sql, text) in cases {
        tampered(&path, sql);
        refused(&path, text);
    }
}

#[test]
fn flipped_and_missing_bytes_never_load_as_something_else() {
    let dir = tempfile::tempdir().unwrap();
    let (good, bad) = (dir.path().join("good"), dir.path().join("bad"));
    Forge::new().write(&good);
    let original = load(&good).unwrap().document;
    let data = std::fs::read(&good).unwrap();
    for cut in (0..data.len()).step_by(997) {
        std::fs::write(&bad, &data[..cut]).unwrap();
        assert!(load(&bad).is_err(), "cut at {cut}");
    }
    let mut refused = 0;
    for at in (0..data.len()).step_by(13) {
        let mut d = data.clone();
        d[at] ^= 0x55;
        std::fs::write(&bad, &d).unwrap();
        // A flip in unused space of a page is harmless; then the scene must be the same.
        match load(&bad) {
            Ok(r) => assert_same(&original, &r.document),
            Err(_) => refused += 1,
        }
    }
    assert!(refused > 100, "{refused}");
}

#[test]
fn unknown_requirements_are_refused_and_named() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a");
    let unsupported = |alias: &str, from: &str, to: &str, text: &str| {
        let e = refuse(&Forge::new().edit(alias, from, to), &path, text);
        assert!(matches!(e, StoreError::UnsupportedFeature(_)), "{e:?}");
    };
    unsupported("project", r#"["polygon.v1"]"#, r#"["polygon.v1","subdiv.v3"]"#, "'subdiv.v3'");
    unsupported("project", "RH_Y_UP", "RH_Z_UP", "RH_Z_UP");
    unsupported("project", r#""length":"m""#, r#""length":"mm""#, "length mm");
    unsupported("project", r#""display":"mm""#, r#""display":"parsec""#, "parsec");
    let mut f = Forge::new();
    f.records[2].1 = "scene.v2";
    assert!(matches!(refuse(&f, &path, "scene.v2"), StoreError::UnsupportedFeature(_)));
}

#[test]
fn broken_records_are_refused_and_located() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a");
    let one = r#"[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]"#;
    let node = |id: &str, parent: &str| {
        format!(r#"{{"id":"{id}","kind":"group","label":"G","matrix":{one},"parent":{parent},"part":null,"pin":null}}"#)
    };
    let (x, y) = ("fe28e8dc-2fcf-575f-ab95-594ec355e6de", "775e11ec-366c-56f5-a513-dbf26130b0cc");
    let cycle = format!(r#""nodes":[{},{},"#, node(x, &format!("\"{y}\"")), node(y, &format!("\"{x}\"")));
    let twice = format!(r#""nodes":[{},"#, node(NODE, "null"));
    let nodes = r#""nodes":["#;
    let cases: &[(&str, &str, &str, &str)] = &[
        ("project", "{", "[", "project.v1"),
        ("project", r#""active":"main""#, r#""active":"side""#, "no reference 'side'"),
        ("project", r#""requires":["polygon.v1"]"#, r#""requires":[1]"#, "requires"),
        ("project", "\"@scene\"", "\"zz\"", "not a digest"),
        ("project", "\"@scene\"", "\"@part\"", "a scene.v1 record is expected"),
        ("project", DOC, "nonsense", "document_id"),
        ("scene", r#""label":"N","#, "", "label"),
        ("scene", NODE, "7", "'id'"),
        ("scene", one, "[1,0]", "16 finite numbers"),
        ("scene", one, r#"[1,0,0,0,0,1,0,0,0,0,1,0,0,0,"0",1]"#, "16 finite numbers"),
        ("scene", one, "[1,0,0,0,0,1,0,0,0,0,1,0,0,0,1e999,1]", "scene.v1"),
        ("scene", one, "[1,0,0,1,0,1,0,0,0,0,1,0,0,0,0,1]", "affine"),
        ("scene", one, "[1,0,0,0,0,1,0,0,0,0,0,0,0,0,0,1]", "singular"),
        ("scene", one, "[1e300,0,0,0,0,1e300,0,0,0,0,1e300,0,0,0,0,1]", "singular"),
        ("scene", r#""parent":null"#, &format!(r#""parent":"{x}""#), "parent of node"),
        ("scene", nodes, &cycle, "their own ancestors"),
        ("scene", nodes, &twice, "two nodes have the id"),
        ("scene", r#""part":"p""#, r#""part":"z""#, "unknown part 'z'"),
        ("scene", r#""part":"p""#, r#""part":null"#, "neither a part nor a kind"),
        ("scene", r#""part":"p""#, r#""kind":"light","part":null"#, "'light'"),
        (
            "scene",
            r#""pin":null"#,
            r#""pin":{"asset":"13eeaf49-9439-504a-aca7-6efd271383ed","revision":"x"}"#,
            "pinned to another revision",
        ),
        ("scene", r#""refs":{"#, r#""sets":{"a":[{"node":5}]},"refs":{"#, "'sets'"),
        ("scene", r#""refs":{"#, r#""materials":[{"slot":1,"name":"a","color":[2,0,0]}],"refs":{"#, "out of range"),
        ("part", "\"@surface\"", "\"0000000000000000000000000000000000000000000000000000000000000000\"", "not there"),
        ("part", "surface\"", "skin\"", "no reference 'surface'"),
        ("part", "489dfc85-fac2-59c6-8635-ed4b2486c464", "", "shape_id"),
    ];
    for (alias, from, to, text) in cases {
        refuse(&Forge::new().edit(alias, from, to), &path, text);
    }

    // Nested values deeper than the parser allows, and a hierarchy deeper than any scene.
    let deep = format!(r#""x":{}{},"refs":{{"#, "[".repeat(100_000), "]".repeat(100_000));
    refuse(&Forge::new().edit("scene", r#""refs":{"#, &deep), &path, "recursion");
    let id = |i: usize| format!("00000000-0000-4000-8000-{i:012}");
    let chain: String =
        (0..5000).map(|i| node(&id(i), &if i == 0 { "null".into() } else { format!("\"{}\"", id(i - 1)) }) + ",").collect();
    refuse(&Forge::new().edit("scene", nodes, &format!("{nodes}{chain}")), &path, "nested deeper");
}

#[test]
fn channels_that_contradict_the_matrix_lose() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a");
    for channels in [r#"{"translation":[9,0,0],"rotation":[0,0,0],"scale":[1,1,1]}"#, r#"{"translation":"no"}"#, "7"] {
        Forge::new().edit("scene", r#""label""#, &format!(r#""channels":{channels},"label""#)).write(&path);
        let r = load(&path).unwrap();
        assert_eq!(r.warnings.len(), 1);
        assert_eq!(r.document.nodes().next().unwrap().transform, mesh_core::Transform::IDENTITY);
    }
}

#[test]
fn attributes_must_fit_their_polygon() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a");
    let surface = encode_polygon(&cube(0.02)).unwrap();
    let digest = mesh_store::object_digest("polygon.v1", &surface);
    let record = |digest: &str, marks: [u64; 4], hard: &[u64]| {
        let mut d = b"I7PA\x01\0\0\0".to_vec();
        d.extend(digest.as_bytes());
        d.extend(marks.into_iter().chain([hard.len() as u64, 0, 0]).chain(hard.iter().copied()).flat_map(u64::to_le_bytes));
        d
    };
    let forge = |data: Vec<u8>| {
        let mut f = Forge::new().edit("part", r#""refs":{"#, r#""refs":{"attributes":"@attributes","#);
        f.records.insert(0, ("attributes", "polygon-attributes.v1", data));
        f
    };
    let marks = [100, 100, 100, 100];
    forge(record(&digest, marks, &[1, 4])).write(&path);
    let mesh = load(&path).unwrap().document.nodes().next().map(|n| n.shape().unwrap()).unwrap();
    let doc = load(&path).unwrap().document;
    let mesh = &doc.shape(mesh).unwrap().mesh;
    assert!(mesh.edges()[3].hard && !mesh.edges()[1].hard && mesh.marks().vertex == 100);

    forge(record(&"0".repeat(64), marks, &[1])).write(&path);
    let r = load(&path).unwrap();
    assert!(r.warnings[0].contains("other geometry"), "{:?}", r.warnings);

    let good = record(&digest, marks, &[1, 4]);
    refuse(&forge(good[..good.len() - 1].to_vec()), &path, "do not fit");
    refuse(&forge([&good[..], &[0]].concat()), &path, "1 bytes follow");
    refuse(&forge(record(&digest, marks, &[4, 1])), &path, "out of order");
    refuse(&forge(record(&digest, marks, &[4000])), &path, "not in the mesh");
    refuse(&forge(record(&digest, [3, 100, 100, 100], &[])), &path, "high-water");
    refuse(&forge(record(&digest, [u64::MAX; 4], &[])), &path, "too large");
}

#[test]
fn crafted_polygons_are_refused_before_memory_is_spent() {
    let good = encode_polygon(&cube(0.02)).unwrap();
    let (v, e) = (cube(0.02).vertices().len(), cube(0.02).edges().len());
    let faces = 32 + 32 * v + 24 * e;
    let patch = |at: usize, bytes: &[u8]| {
        let mut d = good.clone();
        d[at..at + bytes.len()].copy_from_slice(bytes);
        d
    };
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("signature", patch(0, b"I7PH")),
        ("version", patch(4, &[2])),
        ("flags", patch(6, &[1])),
        ("vertices do not fit", patch(8, &u64::MAX.to_le_bytes())),
        ("vertices do not fit", patch(8, &(1u64 << 40).to_le_bytes())),
        ("edges do not fit", patch(16, &u64::MAX.to_le_bytes())),
        ("faces do not fit", patch(24, &(u64::MAX / 88).to_le_bytes())),
        ("id is zero", patch(32, &0u64.to_le_bytes())),
        ("too large", patch(32, &u64::MAX.to_le_bytes())),
        ("out of order", patch(32, &2u64.to_le_bytes())),
        ("not finite", patch(40, &f64::NAN.to_le_bytes())),
        ("not in this mesh", patch(32 + 32 * v + 16, &999u64.to_le_bytes())),
        ("loops do not fit", patch(faces + 8, &u32::MAX.to_le_bytes())),
        ("", patch(faces + 8, &0u32.to_le_bytes())),
        ("corners do not fit", patch(faces + 12, &u32::MAX.to_le_bytes())),
        ("does not match its edge", patch(faces + 16 + 16, &((e as u64).to_le_bytes()))),
        ("ends too early", good[..20].to_vec()),
        ("bytes follow", [&good[..], &[0; 3]].concat()),
    ];
    for (text, data) in cases {
        let e = decode_polygon(&data).unwrap_err().to_string();
        assert!(e.contains(text), "expected '{text}' in: {e}");
    }
    for cut in 0..good.len() {
        assert!(decode_polygon(&good[..cut]).is_err(), "cut at {cut}");
    }
    // Any single wrong byte is refused or gives another well-formed mesh.
    for at in 0..good.len() {
        let mut d = good.clone();
        d[at] ^= 0xff;
        if let Ok(m) = decode_polygon(&d) {
            m.check().unwrap();
        }
    }
}
