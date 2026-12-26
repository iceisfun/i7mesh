use crate::{StoreError, atomic};
use mesh_scene::OptionStore;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

/// What belongs to the person, not to a document: option-box settings, key map, shelves, window
/// arrangement, recent files. Sections other than the options are owned by the UI and opaque here.
/// Passive data: loading a profile never runs anything.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub version: u32,
    pub options: OptionStore,
    pub recent_files: Vec<PathBuf>,
    /// By section name, e.g. `keymap`, `shelves`, `workspace`.
    pub sections: Map<String, Value>,
    /// Parts that this version does not know, for the one that does.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

impl Profile {
    pub const VERSION: u32 = 1;

    /// `$XDG_CONFIG_HOME/i7mesh/profile.json`, `~/.config/...`, or `%APPDATA%\i7mesh\...`.
    pub fn default_path() -> Option<PathBuf> {
        let var = |n: &str| std::env::var_os(n).filter(|v| !v.is_empty()).map(PathBuf::from);
        let base =
            if cfg!(windows) { var("APPDATA") } else { var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config"))) };
        Some(base?.join("i7mesh").join("profile.json"))
    }

    /// A missing file is a default profile; an unreadable one is an error, so it is not overwritten
    /// by accident.
    pub fn load(path: &Path) -> Result<Self, StoreError> {
        let io = |source| StoreError::Io { path: path.to_owned(), source };
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self { version: Self::VERSION, ..Self::default() }),
            Err(e) => return Err(io(e)),
        };
        // By way of a map: a list would count as a profile without a name for anything.
        let all: Map<String, Value> = serde_json::from_str(&text).map_err(|e| io(e.into()))?;
        let p: Profile = serde_json::from_value(Value::Object(all)).map_err(|e| io(e.into()))?;
        if p.version > Self::VERSION {
            Err(StoreError::UnsupportedFeature(format!("profile version {}", p.version)))
        } else {
            Ok(p)
        }
    }

    /// Like [`Profile::load`], but takes what can be read of a damaged file. The second part of the
    /// result names what was left out; [`Profile::set_aside`] keeps the original then.
    pub fn salvage(path: &Path) -> Result<(Self, Vec<String>), StoreError> {
        let broken = match Self::load(path) {
            Ok(p) => return Ok((p, Vec::new())),
            Err(StoreError::Io { source, .. }) if is_content(&source) => source,
            Err(e) => return Err(e),
        };
        let mut p = Self { version: Self::VERSION, ..Self::default() };
        let text = std::fs::read(path).map_err(|source| StoreError::Io { path: path.to_owned(), source })?;
        let Ok(Value::Object(all)) = serde_json::from_slice::<Value>(&text) else {
            return Ok((p, vec![broken.to_string()]));
        };
        match all.get("version") {
            None => {}
            Some(v) if v.as_u64().is_some_and(|v| v <= u64::from(Self::VERSION)) => {}
            Some(v) => return Err(StoreError::UnsupportedFeature(format!("profile version {v}"))),
        }
        let mut bad = Vec::new();
        // One damaged part does not take the others with it.
        for (name, v) in all.get("options").and_then(Value::as_object).into_iter().flatten() {
            match v.as_object() {
                Some(m) => p.options.put(name, m.clone()),
                None => bad.push(format!("options of {name}: not an object")),
            }
        }
        for (name, right) in [
            ("options", Value::is_object as fn(&Value) -> bool),
            ("recent_files", Value::is_array),
            ("sections", Value::is_object),
        ] {
            if all.get(name).is_some_and(|v| !right(v)) {
                bad.push(format!("{name}: has the wrong type"));
            }
        }
        for f in all.get("recent_files").and_then(Value::as_array).into_iter().flatten() {
            match f.as_str() {
                Some(f) => p.recent_files.push(f.into()),
                None => bad.push(format!("recent_files: {f} is not a path")),
            }
        }
        p.sections = all.get("sections").and_then(Value::as_object).cloned().unwrap_or_default();
        Ok((p, bad))
    }

    /// Copies the file to `NAME.bad`, `NAME.bad-2` and so on, so that writing new settings loses nothing.
    /// Returns the copy. A copy with the same content is not made twice.
    pub fn set_aside(path: &Path) -> Result<PathBuf, StoreError> {
        let io = |source| StoreError::Io { path: path.to_owned(), source };
        let content = std::fs::read(path).map_err(io)?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        for n in 1.. {
            let copy = path.with_file_name(if n == 1 { format!("{name}.bad") } else { format!("{name}.bad-{n}") });
            match std::fs::read(&copy) {
                Ok(old) if old == content => return Ok(copy),
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    atomic::replace(&copy, |tmp| std::fs::write(tmp, &content).map_err(io))?;
                    return Ok(copy);
                }
                Err(e) => return Err(io(e)),
            }
        }
        unreachable!("the numbers do not end")
    }

    /// Replaces the file atomically, creating its directory.
    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        let io = |source| StoreError::Io { path: path.to_owned(), source };
        let dir = path.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(dir).map_err(io)?;
        let text = serde_json::to_vec_pretty(&Profile { version: Self::VERSION, ..self.clone() }).map_err(|e| io(e.into()))?;
        atomic::replace(path, |tmp| std::fs::write(tmp, &text).map_err(io))
    }
}

/// The file could be read, but what is in it is wrong.
fn is_content(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::{InvalidData, InvalidInput, UnexpectedEof};
    matches!(e.kind(), InvalidData | InvalidInput | UnexpectedEof)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_missing_and_broken() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a/profile.json");
        let mut p = Profile::load(&path).unwrap();
        p.recent_files.push("x.i7mesh".into());
        p.sections.insert("keymap".into(), Value::Null);
        p.save(&path).unwrap();
        assert_eq!(Profile::load(&path).unwrap(), p);
        std::fs::write(&path, "{").unwrap();
        assert!(Profile::load(&path).is_err());
        std::fs::write(&path, r#"{"version": 99}"#).unwrap();
        assert!(matches!(Profile::load(&path), Err(StoreError::UnsupportedFeature(_))));
        assert!(matches!(Profile::salvage(&path), Err(StoreError::UnsupportedFeature(_))));
        std::fs::write(&path, r#"{"version": 99, "options": 5}"#).unwrap();
        assert!(matches!(Profile::salvage(&path), Err(StoreError::UnsupportedFeature(_))), "damaged or not");
    }

    #[test]
    fn what_is_left_of_a_damaged_file_is_used_and_the_original_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.json");
        let text = r#"{"version": 1, "options": {"create.box": {"width": 0.5}, "create.cone": 3},
            "recent_files": ["a.i7mesh", 5], "sections": {"keymap": [1]}}"#;
        std::fs::write(&path, text).unwrap();
        let (p, bad) = Profile::salvage(&path).unwrap();
        assert_eq!(p.options.get("create.box").unwrap()["width"], 0.5);
        assert_eq!((p.recent_files.len(), p.sections.len(), bad.len()), (1, 1, 2), "{bad:?}");
        let copy = Profile::set_aside(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), text);
        assert_eq!(Profile::set_aside(&path).unwrap(), copy, "once is enough");
        for broken in ["{ my notes", "", "[]", "\u{0}"] {
            std::fs::write(&path, broken).unwrap();
            let (p, bad) = Profile::salvage(&path).unwrap();
            assert!(p.sections.is_empty() && bad.len() == 1, "{broken:?} {bad:?}");
        }
        std::fs::write(&path, [0xff, 0xfe, 0x7b]).unwrap();
        assert_eq!(Profile::salvage(&path).unwrap().1.len(), 1, "not text at all");
        let second = Profile::set_aside(&path).unwrap();
        assert!(second != copy && second.exists() && copy.exists());
        assert!(Profile::salvage(dir.path()).is_err(), "a folder is no damaged file");
    }
}
