use egui::Context;
use mesh_store::{Profile, StoreError};
use mesh_ui::{Shell, merge_profile};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Duration;

const WINDOW: &str = "window";

/// Size of the window in points, without a position: the display it was on may be gone.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowPlace {
    pub size: [f32; 2],
    #[serde(default)]
    pub maximized: bool,
}

/// The settings file: read at the start, written soon after something changed and when the program ends.
///
/// Several programs may use one file. Each writes only what changed in it, on top of what the file has by
/// then; what the others changed is seen at the next start.
///
/// Nothing in it is ever lost silently. What cannot be read is left out, but then the old file is kept
/// beside the new one; a file that is not ours to change, because a newer version wrote it or it
/// cannot be read at all, is left alone.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    path: Option<PathBuf>,
    /// As loaded. Sections this version does not know are written back unchanged.
    sections: Map<String, Value>,
    /// What this program had when it last read or wrote the file. Changes are told by it. `None` after
    /// a damaged file, which is replaced as a whole.
    before: Option<Profile>,
    pub window: Option<WindowPlace>,
}

impl Settings {
    /// Reads the file and applies it to the interface. A missing file is fine. The second part says
    /// what was wrong, for the person.
    pub fn load(path: &Path, shell: &mut Shell) -> (Self, Option<String>) {
        let shown = path.display();
        let (p, mut bad) = match Profile::salvage(path) {
            Ok(r) => r,
            Err(e) => {
                let e = e.to_string();
                // Some errors name the file themselves.
                let what = if e.contains(&shown.to_string()) { e } else { format!("{shown}: {e}") };
                let text = format!("The settings were not read, and changes to them will not be kept. {what}");
                return (Settings::default(), Some(text));
            }
        };
        let window = p.sections.get(WINDOW).and_then(|w| serde_json::from_value::<WindowPlace>(w.clone()).ok());
        let window = window.filter(|w| w.size.iter().all(|v| (200.0..=16384.0).contains(v)));
        let sections = p.sections.clone();
        bad.extend(shell.apply_profile(p));
        let mut s = Settings { path: Some(path.to_owned()), sections, before: None, window };
        if bad.is_empty() {
            s.before = s.current(shell).ok();
            return (s, None);
        }
        let what = bad.join("; ");
        let text = match Profile::set_aside(path) {
            Ok(copy) => {
                format!(
                    "Some settings could not be read and are as they came: {what}. The old file is kept as {}.",
                    copy.display()
                )
            }
            Err(e) => {
                s.path = None;
                format!(
                    "Some settings could not be read: {what}. Changes will not be kept, because the old file cannot be copied: {e}"
                )
            }
        };
        (s, Some(text))
    }

    /// The folder for copies of unsaved work, beside the file.
    pub fn recovery_dir(profile: &Path) -> PathBuf {
        profile.parent().unwrap_or(Path::new(".")).join("recovery")
    }

    /// Notes the current size of the window.
    pub fn observe(&mut self, ctx: &Context) {
        let (rect, maximized, minimized) = ctx.input(|i| {
            let v = i.viewport();
            (v.inner_rect, v.maximized == Some(true) || v.fullscreen == Some(true), v.minimized == Some(true))
        });
        // The next window is made before the scale of the interface applies.
        let now = rect.map(|r| r.size() * ctx.zoom_factor());
        let Some(now) = now.filter(|s| !minimized && s.x >= 200.0 && s.y >= 200.0) else { return };
        // The size to go back to is the one before it was maximized.
        let size = if maximized { self.window.map(|w| w.size) } else { None }.unwrap_or(now.into());
        self.window = Some(WindowPlace { size, maximized });
    }

    /// Everything that is kept, as it is in this program.
    fn current(&self, shell: &Shell) -> Result<Profile, String> {
        let mut p = shell.profile();
        for (name, v) in &self.sections {
            p.sections.entry(name.clone()).or_insert_with(|| v.clone());
        }
        if let Some(w) = self.window {
            p.sections.insert(WINDOW.into(), serde_json::to_value(w).map_err(|e| e.to_string())?);
        }
        Ok(p)
    }

    /// Writes what changed since the last time. The text says what else happened, for the person.
    pub fn save(&mut self, shell: &Shell) -> Result<Option<String>, String> {
        let Some(path) = &self.path else { return Ok(None) };
        let now = self.current(shell)?;
        if self.before.as_ref() == Some(&now) && path.exists() {
            return Ok(None);
        }
        let _lock = lock(path);
        let mut notice = None;
        let new = match &self.before {
            Some(before) if path.exists() => match Profile::salvage(path) {
                Ok((file, bad)) => {
                    if !bad.is_empty() {
                        let copy = Profile::set_aside(path).map_err(|e| e.to_string())?.display().to_string();
                        let what = bad.join("; ");
                        notice = Some(format!("The settings file was damaged meanwhile: {what}. It is kept as {copy}."));
                    }
                    merge_profile(before, &now, &file).map_err(|e| e.to_string())?
                }
                Err(e @ StoreError::UnsupportedFeature(_)) => {
                    // Not ours to change any more. Said once.
                    let text = format!("{}: {e}. Changes are not kept from now on", path.display());
                    self.path = None;
                    return Err(text);
                }
                Err(e) => return Err(e.to_string()),
            },
            _ => now.clone(),
        };
        new.save(path).map_err(|e| e.to_string())?;
        self.before = Some(now);
        Ok(notice)
    }
}

/// Keeps other programs from writing the file between our reading and writing it, for as long as the
/// result lives. One that hangs is not waited for, and where files cannot be locked it goes without.
fn lock(path: &Path) -> Option<File> {
    let mut name = path.file_name()?.to_owned();
    name.push(".lock");
    std::fs::create_dir_all(path.parent()?).ok()?;
    let file = File::options().create(true).truncate(false).write(true).open(path.with_file_name(name)).ok()?;
    for _ in 0..50 {
        match file.try_lock() {
            Err(std::fs::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(10)),
            r => return r.ok().map(|()| file),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unknown_sections_survive_and_a_broken_file_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.json");
        let text = json!({"version": 1, "sections": {"future": [1, 2], "window": {"size": [900, 700]}}}).to_string();
        std::fs::write(&path, text).unwrap();
        let mut shell = Shell::default();
        let (mut s, notice) = Settings::load(&path, &mut shell);
        assert_eq!(notice, None);
        assert_eq!(s.window, Some(WindowPlace { size: [900.0, 700.0], maximized: false }));
        shell.dispatch(&mesh_scene::CommandCall::new("panel.toggle").with("panel", "shelf")).unwrap();
        s.save(&shell).unwrap();
        let again = Profile::load(&path).unwrap();
        assert_eq!((&again.sections["future"], &again.sections["window"]["size"]), (&json!([1, 2]), &json!([900, 700])));
        std::fs::write(&path, "{ my").unwrap();
        let (mut s, notice) = Settings::load(&path, &mut shell);
        assert!(notice.unwrap().contains("profile.json.bad"));
        s.save(&shell).unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("profile.json.bad")).unwrap(), "{ my");
        assert!(Profile::load(&path).is_ok());
        // Written by a newer version: not ours to touch.
        let newer = r#"{"version": 7, "sections": {}}"#;
        std::fs::write(&path, newer).unwrap();
        let (mut s, notice) = Settings::load(&path, &mut shell);
        assert!(notice.unwrap().contains("version 7"));
        s.save(&shell).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
    }

    #[test]
    fn damaged_parts_do_not_take_the_others_with_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.json");
        let text = json!({"version": 1,
            "options": {"create.box": {"width": 0.5, "height": "tall"}, "preferences.set": {"theme": "light", "accent": "no"}},
            "sections": {"keymap": {"version": 2, "removed": ["Q"], "added": [{"keys": "??", "command": "create.box"}]}, "shelves": 5}});
        std::fs::write(&path, text.to_string()).unwrap();
        let mut shell = Shell::default();
        let (_, notice) = Settings::load(&path, &mut shell);
        let notice = notice.unwrap();
        for part in ["height", "accent", "??", "shelves"] {
            assert!(notice.contains(part), "{part} in {notice}");
        }
        assert_eq!(shell.engine().options.get("create.box").unwrap().get("width"), Some(&json!(0.5)));
        assert_eq!(shell.engine().options.get("preferences.set").unwrap(), json!({"theme": "light"}).as_object().unwrap());
        assert!(shell.keymap().shortcuts("tool.select", &Map::new()).is_empty());
        assert!(!shell.keymap().shortcuts("tool.move", &Map::new()).is_empty());
    }

    #[test]
    fn nothing_is_written_while_nothing_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.json");
        let mut shell = Shell::default();
        let (mut s, _) = Settings::load(&path, &mut shell);
        s.save(&shell).unwrap();
        let stamp = || std::fs::metadata(&path).unwrap().modified().unwrap();
        let first = stamp();
        std::thread::sleep(std::time::Duration::from_millis(20));
        s.save(&shell).unwrap();
        assert_eq!(stamp(), first);
        shell.dispatch(&mesh_scene::CommandCall::new("panel.toggle").with("panel", "shelf")).unwrap();
        s.save(&shell).unwrap();
        assert!(stamp() != first);
    }

    /// Somebody writes the file while the program runs.
    #[test]
    fn a_file_that_changed_meanwhile_is_respected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.json");
        let mut shell = Shell::default();
        let (mut s, _) = Settings::load(&path, &mut shell);
        let toggle = |shell: &mut Shell| {
            shell.dispatch(&mesh_scene::CommandCall::new("panel.toggle").with("panel", "shelf")).unwrap();
        };
        toggle(&mut shell);
        assert_eq!(s.save(&shell), Ok(None));
        std::fs::write(&path, "{ half").unwrap();
        toggle(&mut shell);
        assert!(s.save(&shell).unwrap().unwrap().contains("profile.json.bad"));
        assert!(Profile::load(&path).is_ok());
        let newer = r#"{"version": 7}"#;
        std::fs::write(&path, newer).unwrap();
        toggle(&mut shell);
        assert!(s.save(&shell).unwrap_err().contains("version 7"));
        assert_eq!(s.save(&shell), Ok(None), "said once");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
    }
}
