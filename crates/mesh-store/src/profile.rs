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
        let p: Profile = serde_json::from_str(&text).map_err(|e| io(e.into()))?;
        if p.version > Self::VERSION {
            Err(StoreError::UnsupportedFeature(format!("profile version {}", p.version)))
        } else {
            Ok(p)
        }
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
    }
}
