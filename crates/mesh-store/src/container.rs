//! The SQLite container: identity, digests and the closure of references. Knows nothing about what
//! the records mean, except how they refer to each other.

use crate::StoreError;
use crate::json::Fields;
use mesh_scene::RawObject;
use rusqlite::{Connection, ErrorCode, OpenFlags, OptionalExtension};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};

const SCHEMA: &str = include_str!("../../../fixtures/schema.sql");
const APPLICATION_ID: u32 = 0x4937_4D48;
const USER_VERSION: u32 = 1;

pub(crate) const PROJECT: &str = "project.v1";
pub(crate) const SCENE: &str = "scene.v1";
pub(crate) const PART: &str = "part.v1";
pub(crate) const POLYGON: &str = "polygon.v1";
pub(crate) const ATTRIBUTES: &str = "polygon-attributes.v1";

pub(crate) type Objects = BTreeMap<String, RawObject>;

/// Lowercase hex SHA-256 of `"i7mesh/v1" 0 kind 0 data`.
pub fn object_digest(kind: &str, data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(b"i7mesh/v1\0");
    h.update(kind.as_bytes());
    h.update(b"\0");
    h.update(data);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) struct Contents {
    pub document_id: String,
    pub root: String,
    /// Everything reachable from the root, digests verified.
    pub objects: Objects,
    /// Records in the file that nothing refers to.
    pub unreachable: usize,
}

/// How a record is called in messages: kind and the start of the digest.
pub(crate) fn name_of(kind: &str, digest: &str) -> String {
    format!("{kind} {}", digest.get(..12).unwrap_or(digest))
}

/// The JSON object of a record.
pub(crate) fn parse(o: &RawObject, digest: &str) -> Result<Map<String, Value>, StoreError> {
    serde_json::from_slice(&o.data).map_err(|e| StoreError::damaged(name_of(&o.kind, digest), e))
}

/// Digests a record refers to. Records of unknown kinds take part when they are JSON objects, so
/// that what an optional newer record needs is carried along.
fn references(o: &RawObject, digest: &str) -> Result<Vec<String>, StoreError> {
    let map = match o.kind.as_str() {
        PROJECT | SCENE | PART => parse(o, digest)?,
        POLYGON | ATTRIBUTES => return Ok(Vec::new()),
        _ if o.data.first() == Some(&b'{') => match serde_json::from_slice(&o.data) {
            Ok(map) => map,
            Err(_) => return Ok(Vec::new()),
        },
        _ => return Ok(Vec::new()),
    };
    let refs = map.refs().map_err(|e| StoreError::damaged(name_of(&o.kind, digest), e))?;
    Ok(refs.into_iter().map(|(_, d)| d.to_owned()).collect())
}

/// Collects what `root` needs, asking `fetch` once per digest.
pub(crate) fn closure(
    root: &str,
    mut fetch: impl FnMut(&str) -> Result<Option<RawObject>, StoreError>,
) -> Result<Objects, StoreError> {
    let mut out = Objects::new();
    let mut open = vec![(root.to_owned(), "header".to_owned())];
    while let Some((digest, user)) = open.pop() {
        if out.contains_key(&digest) {
            continue;
        }
        let o = fetch(&digest)?.ok_or_else(|| StoreError::damaged(user, format!("refers to {digest}, which is not there")))?;
        let name = name_of(&o.kind, &digest);
        open.extend(references(&o, &digest)?.into_iter().map(|d| (d, name.clone())));
        out.insert(digest, o);
    }
    Ok(out)
}

/// The project record of a loaded closure: the only record nothing else refers to.
pub(crate) fn root_of(objects: &Objects) -> Option<String> {
    let used: HashSet<String> = objects.iter().filter_map(|(d, o)| references(o, d).ok()).flatten().collect();
    let mut roots = objects.iter().filter(|(d, o)| o.kind == PROJECT && !used.contains(*d));
    match (roots.next(), roots.next()) {
        (Some((d, _)), None) => Some(d.clone()),
        _ => None,
    }
}

fn sql(e: rusqlite::Error) -> StoreError {
    match e.sqlite_error_code() {
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => StoreError::damaged("database", e),
        _ => StoreError::Sql(e),
    }
}

/// A database with unfinished work beside it is not a closed snapshot, and SQLite would apply that
/// work to whatever file has the name.
pub(crate) fn refuse_open_database(path: &Path) -> Result<(), StoreError> {
    for suffix in ["-wal", "-journal"] {
        let mut name = OsString::from(path);
        name.push(suffix);
        let side = PathBuf::from(name);
        if std::fs::metadata(&side).is_ok_and(|m| m.len() > 0) {
            let text =
                format!("{} exists; another program has the file open or stopped in the middle of a change", side.display());
            return Err(StoreError::io(path)(std::io::Error::other(text)));
        }
    }
    Ok(())
}

/// Identity from the first bytes, before SQLite sees the file.
fn check_identity(path: &Path) -> Result<u64, StoreError> {
    let err = StoreError::io(path);
    let meta = std::fs::metadata(path).map_err(&err)?;
    if !meta.is_file() {
        return Err(StoreError::NotASnapshot("this is not a regular file".into()));
    }
    let mut head = Vec::new();
    std::fs::File::open(path).and_then(|f| f.take(100).read_to_end(&mut head)).map_err(&err)?;
    if head.len() < 100 || !head.starts_with(b"SQLite format 3\0") {
        return Err(StoreError::NotASnapshot("it is not an SQLite database".into()));
    }
    let word = |at: usize| u32::from_be_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    if word(68) != APPLICATION_ID {
        return Err(StoreError::NotASnapshot("the database belongs to another application".into()));
    }
    match word(60) {
        USER_VERSION => {}
        0 => return Err(StoreError::NotASnapshot("the file has no format version".into())),
        v => return Err(StoreError::UnsupportedFeature(format!("file version {v}"))),
    }
    if head[18] == 2 || head[19] == 2 {
        return Err(StoreError::NotASnapshot("the database is in write-ahead mode, so the file alone may be incomplete".into()));
    }
    // SQLite reads a missing tail as zeros. The page count is valid when both counters agree.
    let page = match u16::from_be_bytes([head[16], head[17]]) {
        1 => 65536,
        n => u64::from(n),
    };
    if word(24) == word(92) && meta.len() < page * u64::from(word(28)) {
        return Err(StoreError::damaged("database", "the end of the file is missing"));
    }
    refuse_open_database(path)?;
    Ok(meta.len())
}

/// The two tables must be plain stored tables. A view or a computed column could produce endless
/// data out of a small file.
fn check_schema(db: &Connection) -> Result<(), StoreError> {
    let bad = |m: &str| StoreError::NotASnapshot(m.to_owned());
    let odd: i64 =
        db.query_row("SELECT count(*) FROM sqlite_schema WHERE type IN ('view', 'trigger')", [], |r| r.get(0)).map_err(sql)?;
    if odd != 0 {
        return Err(bad("the database has views or triggers"));
    }
    let columns = |table: &str| -> Result<Vec<String>, StoreError> {
        let kind: Option<String> = db
            .query_row("SELECT type FROM pragma_table_list WHERE schema = 'main' AND name = ?1", [table], |r| r.get(0))
            .optional()
            .map_err(sql)?;
        if kind.as_deref() != Some("table") {
            return Err(bad(&format!("the table '{table}' is missing")));
        }
        let mut q = db.prepare("SELECT name, hidden FROM pragma_table_xinfo(?1)").map_err(sql)?;
        let rows = q.query_map([table], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).map_err(sql)?;
        rows.map(|r| match r.map_err(sql)? {
            (name, 0) => Ok(name),
            (name, _) => Err(bad(&format!("column '{name}' is computed"))),
        })
        .collect()
    };
    for (table, needed) in
        [("objects", &["digest", "kind", "codec", "nbytes", "data"][..]), ("header", &["singleton", "document_id", "root"])]
    {
        let have = columns(table)?;
        if let Some(c) = needed.iter().find(|c| !have.iter().any(|h| h == *c)) {
            return Err(bad(&format!("the table '{table}' has no column '{c}'")));
        }
    }
    Ok(())
}

pub(crate) fn read(path: &Path) -> Result<Contents, StoreError> {
    let size = check_identity(path)?;
    // Absolute, so that no name has a special meaning to SQLite.
    let full = std::path::absolute(path).map_err(StoreError::io(path))?;
    let db =
        Connection::open_with_flags(full, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(sql)?;
    db.execute_batch("PRAGMA trusted_schema = OFF; PRAGMA cell_size_check = ON; PRAGMA query_only = ON; BEGIN").map_err(sql)?;
    check_schema(&db)?;

    let mut q = db.prepare("SELECT singleton, document_id, root FROM header LIMIT 2").map_err(sql)?;
    let rows = q.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))).map_err(sql)?;
    let rows = rows.collect::<Result<Vec<_>, _>>().map_err(sql)?;
    let [(1, document_id, root)] = &rows[..] else {
        return Err(StoreError::damaged("header", "there must be exactly one row, numbered 1"));
    };

    let mut about =
        db.prepare("SELECT substr(kind, 1, 200), codec, nbytes, length(data) FROM objects WHERE digest = ?1").map_err(sql)?;
    let mut data = db.prepare("SELECT data FROM objects WHERE digest = ?1").map_err(sql)?;
    // Payloads are stored as they are, so together they cannot be larger than the file.
    let mut budget = size;
    let objects = closure(root, |digest| {
        let row = |r: &rusqlite::Row<'_>| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?))
        };
        let Some((kind, codec, nbytes, length)) = about.query_row([digest], row).optional().map_err(sql)? else {
            return Ok(None);
        };
        let name = name_of(&kind, digest);
        if codec != "raw" {
            return Err(StoreError::UnsupportedFeature(format!("codec {codec}")));
        }
        budget = u64::try_from(length)
            .ok()
            .and_then(|n| budget.checked_sub(n))
            .ok_or_else(|| StoreError::damaged(&name, "it claims more bytes than the file has"))?;
        if nbytes != length {
            return Err(StoreError::damaged(name, format!("{length} bytes are stored where {nbytes} are recorded")));
        }
        let bytes: Vec<u8> = data.query_row([digest], |r| r.get(0)).map_err(sql)?;
        if object_digest(&kind, &bytes) != digest {
            return Err(StoreError::damaged(name, "the content does not match its digest"));
        }
        Ok(Some(RawObject { kind, data: bytes.into() }))
    })?;
    let total: i64 = db.query_row("SELECT count(*) FROM objects", [], |r| r.get(0)).map_err(sql)?;
    let unreachable = usize::try_from(total).unwrap_or(0).saturating_sub(objects.len());
    Ok(Contents { document_id: document_id.clone(), root: root.clone(), objects, unreachable })
}

/// Fills an empty file. The rollback journal stays in memory: the file is a temporary one.
pub(crate) fn write(path: &Path, document_id: &str, root: &str, objects: &Objects) -> Result<(), StoreError> {
    let mut db = Connection::open(path).map_err(sql)?;
    db.execute_batch("PRAGMA journal_mode = MEMORY; PRAGMA synchronous = OFF").map_err(sql)?;
    db.execute_batch(SCHEMA).map_err(sql)?;
    let t = db.transaction().map_err(sql)?;
    {
        let mut q =
            t.prepare("INSERT INTO objects (digest, kind, codec, nbytes, data) VALUES (?1, ?2, 'raw', ?3, ?4)").map_err(sql)?;
        for (digest, o) in objects {
            q.execute(rusqlite::params![digest, o.kind, o.data.len() as i64, &o.data[..]]).map_err(sql)?;
        }
        t.execute("INSERT INTO header (singleton, document_id, root) VALUES (1, ?1, ?2)", [document_id, root]).map_err(sql)?;
    }
    t.commit().map_err(sql)?;
    db.close().map_err(|(_, e)| sql(e))
}
