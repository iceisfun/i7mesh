//! Commands for keys, preferences, saved options and recovered files. The Hotkey Editor and the
//! Preferences window run these, so a script can do all that a hand can.

use crate::commands::{DISCARD, OVERWRITE, PATH, ShellCommand, allow_write, ask, cmd, file_dialog, guard, object, shell};
use crate::keymap::{CLASSIC, Slot};
use crate::preferences::PAGES;
use crate::prefs::{self, Prefs};
use crate::{Binding, Keymap, Shell};
use mesh_ops::Diagnostic;
use mesh_scene::{CommandCall, CommandError, CommandOutcome, CommandSpec, ParamSpec, Params};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

const KEYS: ParamSpec =
    ParamSpec::text("keys", "Keys").help("Like Ctrl+Shift+D; Tap Space and Hold X for other uses of a key").required().per_call();
const COMMAND: ParamSpec = ParamSpec::text("command", "Command").required().per_call();
const PARAMS: ParamSpec = ParamSpec::json("params", "Parameters").per_call();
const REPLACE: ParamSpec = ParamSpec::bool("replace", "Take keys from other commands", false).per_call();
const STEPS: &[&str] = &["larger", "smaller", "normal"];

pub(crate) const SETTINGS_COMMANDS: &[ShellCommand] = &[
    cmd(
        shell("window.shortcuts", "Hotkey Editor", "Look up and change the keys of all commands and tools")
            .params(&[ParamSpec::text("search", "Search").per_call()]),
        |s, p| {
            s.open_shortcuts(p.opt_text("search"));
            Ok(CommandOutcome::message("Hotkey editor"))
        },
    ),
    cmd(
        shell("window.preferences", "Preferences", "Interface, panes, navigation, tools, units, files and export")
            .params(&[ParamSpec::choice("page", "Page", PAGES, "interface").optional().per_call()]),
        |s, p| {
            s.open_preferences(p.opt_text("page"));
            Ok(CommandOutcome::message("Preferences"))
        },
    ),
    cmd(
        shell("window.ui_scale", "Interface Scale", "Make text and controls larger or smaller").params(&[ParamSpec::choice(
            "step", "Step", STEPS, "larger",
        )
        .required()
        .per_call()]),
        |s, p| {
            let now = s.effective_scale();
            let scale = match p.text("step") {
                "larger" => (now * 10.0 + 1.0).round() / 10.0,
                "smaller" => (now * 10.0 - 1.0).round() / 10.0,
                _ => 1.0,
            };
            let ui_scale = scale.clamp(0.5, 3.0);
            if ui_scale > s.largest_scale() {
                return Ok(CommandOutcome::unchanged("The window has no room for larger controls"));
            }
            s.set_prefs(Prefs { ui_scale, ..s.prefs });
            Ok(CommandOutcome::message(format!("Interface scale {:.0} %", ui_scale * 100.0)))
        },
    ),
    cmd(
        shell("keys.bind", "Bind Key", "Give a command a key").params(&[
            KEYS,
            COMMAND,
            PARAMS,
            ParamSpec::text("instead_of", "Instead of").help("A key of the command that is given up").per_call(),
            REPLACE,
        ]),
        |s, p| {
            let keys = slot("keys", p.text("keys"))?;
            let old = p.opt_text("instead_of").map(|t| slot("instead_of", t)).transpose()?;
            let (spec, params) = entry(s, p)?;
            let lost: Vec<String> =
                s.keymap().in_the_way(keys).filter(|b| !b.runs(spec.id, &params)).map(|b| s.describe(b)).collect();
            let new = Binding { keys, command: spec.id.to_owned(), params };
            let what = s.describe(&new);
            s.keymap_mut().bind(new, old, p.flag("replace")).map_err(CommandError::Failed)?;
            let lost = if lost.is_empty() { String::new() } else { format!(", no longer {}", lost.join(" and ")) };
            Ok(CommandOutcome::message(format!("{keys} runs {what}{lost}")))
        },
    ),
    cmd(shell("keys.unbind", "Unbind Key", "Take a key away from its command").params(&[KEYS]), |s, p| {
        let keys = slot("keys", p.text("keys"))?;
        match s.keymap_mut().unbind(&keys) {
            Some(_) => Ok(CommandOutcome::message(format!("{keys} is free"))),
            None => Ok(CommandOutcome::unchanged(format!("{keys} was not used"))),
        }
    }),
    cmd(
        shell("keys.reset", "Reset Keys", "Bring back the keys of the Classic Modeling profile, of one command or all")
            .params(&[ParamSpec { default: mesh_scene::ParamDefault::Optional, ..COMMAND }, PARAMS, REPLACE]),
        |s, p| {
            if p.opt_text("command").is_none() {
                *s.keymap_mut() = Keymap::default();
                return Ok(CommandOutcome::message(format!("All keys as in {CLASSIC}")));
            }
            let (spec, params) = entry(s, p)?;
            s.keymap_mut().reset_one(spec.id, &params, p.flag("replace")).map_err(CommandError::Failed)?;
            let keys = s.keymap().shortcuts(spec.id, &params).join(", ");
            Ok(CommandOutcome::message(format!("{}: {}", spec.label, if keys.is_empty() { "no key" } else { &keys })))
        },
    ),
    cmd(shell("keys.list", "List Keys", "All keys and what they run, as data"), |s, _| {
        let k = s.keymap();
        let data = json!({"based_on": CLASSIC, "customized": *k != Keymap::default(), "bindings": k.bindings()});
        Ok(CommandOutcome { data, ..CommandOutcome::unchanged(format!("{} keys", k.bindings().len())) })
    }),
    cmd(
        shell("keys.export", "Export Keys", "Write all keys to a file that can be imported elsewhere").params(&[PATH, OVERWRITE]),
        |s, p| {
            let Some(path) = p.opt_text("path").map(PathBuf::from) else {
                return Ok(file_dialog(s, "keys.export", Map::new()));
            };
            allow_write(&path, p.flag("overwrite"))?;
            let text = format!("{:#}\n", s.keymap().export());
            std::fs::write(&path, text).map_err(|e| failed(&path, &e))?;
            Ok(CommandOutcome::unchanged(format!("Exported {} keys to {}", s.keymap().bindings().len(), path.display())))
        },
    ),
    cmd(shell("keys.import", "Import Keys", "Replace all keys by those of an exported file").params(&[PATH]), |s, p| {
        let Some(path) = p.opt_text("path").map(PathBuf::from) else {
            return Ok(file_dialog(s, "keys.import", Map::new()));
        };
        let text = std::fs::read_to_string(&path).map_err(|e| failed(&path, &e))?;
        // Like `keys.bind`: nothing that cannot run gets a key.
        let check = |b: &Binding| {
            let spec = s.registry().get(&b.command).ok_or_else(|| CommandError::Unknown(b.command.clone()));
            spec.and_then(|spec| s.check_values(spec, &b.params)).map_err(|e| e.to_string())
        };
        let (keys, bad) = Keymap::import(&text, check).map_err(|e| CommandError::Io(format!("{}: {e}", path.display())))?;
        *s.keymap_mut() = keys;
        let mut notes = Vec::new();
        if !bad.is_empty() {
            const NAMED: usize = 5;
            let mut text = format!("{} left out: {}", bad.len(), bad[..bad.len().min(NAMED)].join("; "));
            if bad.len() > NAMED {
                text += &format!("; and {} more", bad.len() - NAMED);
            }
            notes.push(Diagnostic::warning(text, Vec::new()));
        }
        let message = format!("Imported {} keys", s.keymap().bindings().len());
        Ok(CommandOutcome { data: json!({"left_out": bad}), notes, ..CommandOutcome::message(message) })
    }),
    cmd(
        shell(prefs::COMMAND, "Set Preferences", "Applies at once and is kept for the next start").params(prefs::PARAMS),
        |s, p| {
            s.set_prefs(Prefs::read(p)?);
            Ok(CommandOutcome::message("Set preferences"))
        },
    ),
    cmd(shell("preferences.get", "Get Preferences", "All preferences as data, and which are not as they came"), |s, _| {
        let changed: Vec<String> = s.prefs.changed().0.into_iter().map(|(k, _)| k).collect();
        let grid = s.saved_values("display.grid");
        let (obj, stl) = (s.saved_values("file.export_obj"), s.saved_values("file.export_stl"));
        let data = json!({"preferences": s.prefs.params(), "changed": changed, "display.grid": grid,
            "file.export_obj": obj, "file.export_stl": stl, "scale_in_use": s.effective_scale()});
        Ok(CommandOutcome { data, ..CommandOutcome::unchanged("Preferences") })
    }),
    cmd(
        shell("preferences.reset", "Reset Preferences", "Back to the values the program came with, on one page or all")
            .params(&[ParamSpec::choice("page", "Page", PAGES, "interface").help("All when left out").optional().per_call()]),
        |s, p| {
            s.reset_preferences(p.opt_text("page"));
            Ok(CommandOutcome::message("Reset preferences"))
        },
    ),
    cmd(
        shell("options.set", "Set Saved Options", "Change what a command uses when it is run without values")
            .params(&[COMMAND, ParamSpec::json("params", "Options").required().per_call()]),
        |s, p| {
            let (spec, given) = entry(s, p)?;
            if let Some(name) = given.keys().find(|k| spec.params.iter().any(|x| x.name == *k && !x.option)) {
                return Err(CommandError::BadParameter { name: name.clone(), problem: "is not kept as an option".into() });
            }
            if matches!(spec.id, prefs::COMMAND | "display.grid") {
                // These are in force at once.
                return s.dispatch(&CommandCall { params: given, ..CommandCall::new(spec.id) });
            }
            // Only what is said, on top of what is saved.
            let mut saved = s.engine().options.get(spec.id).cloned().unwrap_or_default();
            for (name, v) in given {
                let unit = s.engine().document().display_unit;
                let known = spec.params.iter().find(|x| x.name == name).map(|x| x.canonical(&v, unit)).transpose()?;
                saved.insert(name, known.unwrap_or(v));
            }
            s.engine_mut().options.put(spec.id, saved);
            Ok(CommandOutcome::message(format!("Options of {}", spec.label)))
        },
    ),
    cmd(shell("options.reset", "Reset Saved Options", "Back to the factory defaults of a command").params(&[COMMAND]), |s, p| {
        let (spec, _) = entry(s, p)?;
        s.engine_mut().options.reset(spec.id);
        if matches!(spec.id, prefs::COMMAND | "display.grid") {
            s.dispatch(&CommandCall::new(spec.id))?;
        }
        Ok(CommandOutcome::message(format!("Reset options of {}", spec.label)))
    }),
    cmd(
        shell("file.recover", "Recover Unsaved Work", "Open the copy that was kept when the program did not end properly")
            .params(&[ParamSpec::text("id", "Copy").help("Asks when left out").per_call(), DISCARD]),
        |s, p| {
            let found = s.recovered_dto();
            let Some(id) = p.opt_text("id").map(str::to_owned) else {
                if s.recovered().is_empty() {
                    return Ok(CommandOutcome {
                        data: found,
                        ..CommandOutcome::unchanged("There is no unsaved work to recover")
                    });
                }
                s.dialog = Some(crate::dialogs::Dialog::Recover);
                return Ok(CommandOutcome { data: found, ..CommandOutcome::unchanged("Choose what to recover") });
            };
            if !guard(s, p, "file.recover", Map::from_iter([("id".to_owned(), json!(id))])) {
                return Ok(ask());
            }
            s.recover(&id)
        },
    ),
    cmd(
        shell("file.discard_recovered", "Delete Recovered Copy", "Delete a copy of unsaved work").params(&[ParamSpec::text(
            "id", "Copy",
        )
        .required()
        .per_call()]),
        |s, p| s.discard_recovered(p.text("id")),
    ),
];

fn failed(path: &Path, e: &std::io::Error) -> CommandError {
    CommandError::Io(format!("{}: {e}", path.display()))
}

fn slot(name: &str, text: &str) -> Result<Slot, CommandError> {
    let bad = || CommandError::BadParameter { name: name.into(), problem: format!("'{text}' is not a key combination") };
    Slot::parse(text).ok_or_else(bad)
}

/// The command and the fixed parameters that a call is about. They are checked now, not at the press.
fn entry(s: &Shell, p: &Params) -> Result<(CommandSpec, Map<String, Value>), CommandError> {
    let id = p.text("command");
    let spec = *s.registry().get(id).ok_or_else(|| CommandError::Unknown(id.to_owned()))?;
    let params = object(p, "params")?;
    s.check_values(&spec, &params)?;
    Ok((spec, params))
}

impl Shell {
    /// Whether these can be fixed parameters of a command. Missing ones do not matter.
    pub(crate) fn check_values(&self, spec: &CommandSpec, params: &Map<String, Value>) -> Result<(), CommandError> {
        for (name, v) in params {
            let known = spec.params.iter().find(|x| x.name == name).ok_or_else(|| CommandError::BadParameter {
                name: name.clone(),
                problem: format!("is not a parameter of {}", spec.id),
            })?;
            known.canonical(v, self.engine().document().display_unit)?;
        }
        Ok(())
    }

    /// The options a command would use now: saved ones over the factory defaults.
    pub(crate) fn saved_values(&self, command: &str) -> Map<String, Value> {
        let Some(spec) = self.registry().get(command) else { return Map::new() };
        let saved = self.engine().options.get(command);
        let of = |p: &ParamSpec| saved.and_then(|m| m.get(p.name)).cloned().or_else(|| p.default.to_json());
        spec.params.iter().filter(|p| p.option).map(|p| (p.name.to_owned(), of(p).unwrap_or_default())).collect()
    }

    /// Runs a command, or opens its option box when it needs a value that only the user can give.
    pub(crate) fn run_or_ask(&mut self, call: &CommandCall) {
        let needs = |p: &ParamSpec| p.default == mesh_scene::ParamDefault::Required && !call.params.contains_key(p.name);
        if self.registry().get(&call.command).is_some_and(|s| s.params.iter().any(needs)) {
            self.open_options(&call.command);
        } else {
            self.dispatch(call).ok();
        }
    }
}
