use egui::Context;
use mesh_store::Profile;
use mesh_ui::Shell;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

const WINDOW: &str = "window";

/// Size of the window in points, without a position: the display it was on may be gone.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowPlace {
    pub size: [f32; 2],
    #[serde(default)]
    pub maximized: bool,
}

/// The settings file: read at the start, written when the program ends.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    path: Option<PathBuf>,
    /// As loaded. Sections this version does not know are written back unchanged.
    sections: Map<String, Value>,
    pub window: Option<WindowPlace>,
}

impl Settings {
    /// Reads the file and applies it to the interface. A missing file is fine, a broken one an
    /// error; with the error nothing is applied, and the file must not be written either.
    pub fn load(path: &Path, shell: &mut Shell) -> Result<Self, String> {
        let p = Profile::load(path).map_err(|e| e.to_string())?;
        let window = p.sections.get(WINDOW).and_then(|w| serde_json::from_value::<WindowPlace>(w.clone()).ok());
        let window = window.filter(|w| w.size.iter().all(|v| (200.0..=16384.0).contains(v)));
        let sections = p.sections.clone();
        for e in shell.apply_profile(p) {
            eprintln!("i7mesh: settings: {e}");
        }
        Ok(Settings { path: Some(path.to_owned()), sections, window })
    }

    /// Notes the current size of the window.
    pub fn observe(&mut self, ctx: &Context) {
        let (rect, maximized, minimized) = ctx.input(|i| {
            let v = i.viewport();
            (v.inner_rect, v.maximized == Some(true) || v.fullscreen == Some(true), v.minimized == Some(true))
        });
        let Some(rect) = rect.filter(|r| !minimized && r.width() >= 200.0 && r.height() >= 200.0) else { return };
        // The size to go back to is the one before it was maximized.
        let size = if maximized { self.window.map(|w| w.size) } else { None }.unwrap_or(rect.size().into());
        self.window = Some(WindowPlace { size, maximized });
    }

    pub fn save(&self, shell: &Shell) -> Result<(), String> {
        let Some(path) = &self.path else { return Ok(()) };
        let mut p = shell.profile();
        for (name, v) in &self.sections {
            p.sections.entry(name.clone()).or_insert_with(|| v.clone());
        }
        if let Some(w) = self.window {
            p.sections.insert(WINDOW.into(), serde_json::to_value(w).map_err(|e| e.to_string())?);
        }
        p.save(path).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unknown_sections_survive_and_a_broken_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.json");
        let text = json!({"version": 1, "sections": {"future": [1, 2], "window": {"size": [900, 700]}}}).to_string();
        std::fs::write(&path, text).unwrap();
        let mut shell = Shell::default();
        let s = Settings::load(&path, &mut shell).unwrap();
        assert_eq!(s.window, Some(WindowPlace { size: [900.0, 700.0], maximized: false }));
        s.save(&shell).unwrap();
        let again = Profile::load(&path).unwrap();
        assert_eq!((&again.sections["future"], &again.sections["window"]["size"]), (&json!([1, 2]), &json!([900.0, 700.0])));
        std::fs::write(&path, "{").unwrap();
        assert!(Settings::load(&path, &mut shell).is_err());
    }
}
