//! The Help menu beyond keys and About: pages of the project, and updates.
//!
//! The work is done by [`mesh_update::Updater`]. Only a host that gives the shell one ever uses the
//! network; without it, as when headless, the commands say so.

use crate::commands::{DISCARD, ShellCommand, ask, cmd, guard, shell};
use crate::dialogs::{Dialog, button};
use crate::widgets::Tag;
use crate::{AppRequest, Shell, theme};
use egui::{ProgressBar, Ui};
use mesh_control::version;
use mesh_scene::{CommandCall, CommandError, CommandOutcome};
use mesh_update::{REPOSITORY, State, UpdateError, Updater};
use serde_json::{Map, Value, json};
use std::time::Duration;

const CHECK: &str = "help.check_updates";
const INSTALL: &str = "help.install_update";
const CANCEL: &str = "help.cancel_update";
const RESTART: &str = "help.restart";

pub(crate) const UPDATE_COMMANDS: &[ShellCommand] = &[
    cmd(shell(CHECK, "Check for Updates", "See whether there is a newer version, and install it"), |s, _| {
        let Some(u) = &mut s.updater else { return Err(CommandError::Unavailable(NO_UPDATER.into())) };
        // What is known already is shown at once.
        if matches!(u.state(), State::Idle | State::Checking | State::Current | State::Failed(_)) {
            u.check(false);
        }
        s.dialog = Some(Dialog::Updates);
        Ok(CommandOutcome { data: s.update_dto(), ..CommandOutcome::unchanged("Check for updates") })
    }),
    cmd(shell(INSTALL, "Install Update", "Download the newest version and put it in the place of this one"), |s, _| {
        let Some(u) = &mut s.updater else { return Err(CommandError::Unavailable(NO_UPDATER.into())) };
        u.install().map_err(CommandError::Unavailable)?;
        s.dialog = Some(Dialog::Updates);
        Ok(CommandOutcome::unchanged("Downloading the update"))
    }),
    cmd(shell(CANCEL, "Cancel Update", "Stop downloading the new version"), |s, _| {
        s.updater.iter_mut().for_each(Updater::cancel);
        Ok(CommandOutcome::unchanged("Cancel the update"))
    }),
    cmd(shell(RESTART, "Restart i7mesh", "Close the program and start its new version").params(&[DISCARD]), |s, p| {
        if !guard(s, p, RESTART, Map::new()) {
            return Ok(ask());
        }
        s.request(AppRequest::Restart);
        Ok(CommandOutcome::unchanged("Restart"))
    }),
    cmd(shell("help.documentation", "Documentation", "Open the manual in the browser"), |s, _| {
        Ok(open(s, "Documentation", format!("{REPOSITORY}#readme")))
    }),
    cmd(shell("help.report_issue", "Report an Issue", "Tell the makers about a problem or a wish, in the browser"), |s, _| {
        // Only what every report needs. The person sees it before anything is sent.
        let body = format!("%0A%0A---%0Ai7mesh%20{}%20on%20{}", version(), std::env::consts::OS);
        Ok(open(s, "Report an issue", format!("{REPOSITORY}/issues/new?body={body}")))
    }),
];

const NO_UPDATER: &str = "Only the program in a window updates itself";

fn open(s: &mut Shell, what: &str, url: String) -> CommandOutcome {
    let shown = url.split('?').next().unwrap_or_default();
    let message = format!("{what}: {shown}");
    let data = json!({"url": url});
    s.request(AppRequest::OpenUrl(url));
    CommandOutcome { data, ..CommandOutcome::unchanged(message) }
}

impl Shell {
    /// Lets the program look for updates and install them.
    pub fn enable_updates(&mut self, updater: Updater) {
        self.updater = Some(updater);
    }

    /// The check at the start, if the person wants it. It fails silently. A development build does not
    /// look by itself: it would find something every time.
    pub fn check_updates_at_start(&mut self) {
        if let Some(u) = self.updater.as_mut().filter(|u| self.prefs.check_updates && u.setup().current.is_some()) {
            u.check(true);
        }
    }

    /// The program ends. Waits for files that are just being replaced.
    pub fn end_updates(&mut self) {
        self.updater = None;
    }

    /// Why one of the commands cannot run now.
    pub(crate) fn update_reason(&self, command: &str) -> Option<String> {
        if ![CHECK, INSTALL, CANCEL, RESTART].contains(&command) {
            return None;
        }
        let Some(u) = &self.updater else { return Some(NO_UPDATER.into()) };
        match command {
            INSTALL => u.refusal(),
            CANCEL if *u.state() != State::Installing => Some("No update is being installed".into()),
            RESTART if *u.state() != State::Installed => Some("No update has been installed".into()),
            _ => None,
        }
    }

    fn update_dto(&self) -> Value {
        let Some(u) = &self.updater else { return Value::Null };
        let state = match u.state() {
            State::Idle => "idle",
            State::Checking => "checking",
            State::Current => "current",
            State::Available => "available",
            State::Installing => "installing",
            State::Installed => "installed",
            State::Failed(_) => "failed",
        };
        json!({"state": state, "latest": u.latest().map(|r| r.version.to_string()), "version": version()})
    }

    /// Once per frame: takes what the updater has found.
    pub(crate) fn poll_updates(&mut self, ctx: &egui::Context) {
        let Some(u) = &mut self.updater else { return };
        let changed = u.poll();
        if u.is_busy() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if !changed {
            return;
        }
        ctx.request_repaint();
        let (installed, version) = (*u.state() == State::Installed, u.latest().map(|r| r.version));
        if let Some(v) = version.filter(|_| installed && !matches!(self.dialog, Some(Dialog::Updates))) {
            // The window was closed meanwhile, and nobody is interrupted for this.
            self.report(&Ok(CommandOutcome::unchanged(format!("i7mesh {v} is installed and starts next time"))));
        }
    }

    /// A short text for the status bar while there is something to do about an update.
    pub(crate) fn update_badge(&self) -> Option<String> {
        let u = self.updater.as_ref()?;
        match u.state() {
            State::Available if u.setup().current.is_some() => Some(format!("Update {}", u.latest()?.version)),
            State::Installing => Some("Updating...".into()),
            State::Installed => Some("Restart to update".into()),
            _ => None,
        }
    }
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1e6)
}

/// The window of Help > Check for Updates. Returns whether it stays open.
pub(crate) fn window(shell: &mut Shell, ui: &mut Ui) -> bool {
    let Some(u) = &shell.updater else { return false };
    let state = u.state().clone();
    let (latest, busy, progress) = (u.latest().cloned(), u.is_busy(), u.progress());
    let development = u.setup().current.is_none();
    let new = latest.as_ref().map(|r| r.version.to_string()).unwrap_or_default();
    ui.heading("Updates");
    ui.label(format!("This is i7mesh {}.", version()));
    let text = match &state {
        State::Idle => "Nothing is known about newer versions yet.".to_owned(),
        State::Checking => "Looking for a newer version...".into(),
        State::Current => "It is the newest version.".into(),
        State::Available if development => {
            format!("The newest release is {new}. A development build does not replace itself; get the release from its page.")
        }
        State::Available => format!("Version {new} is available."),
        State::Installing => format!("Installing version {new}. You can go on working."),
        State::Installed => format!("Version {new} is installed. It starts the next time, or now."),
        State::Failed(e) => format!("{e}."),
    };
    let label = if matches!(state, State::Failed(_)) {
        egui::RichText::new(&text).color(theme::of(ui.ctx()).error)
    } else {
        (&text).into()
    };
    ui.label(label).tag("dialog.updates.text", &text, "label");
    if let State::Failed(UpdateError::NotWritable(_)) = state {
        ui.label("Get the package from the page of the release, or ask whoever installed i7mesh here.");
    }
    if state == State::Checking {
        ui.spinner();
    }
    if let (State::Installing, Some((done, of))) = (&state, progress) {
        let part = of.map_or(0.0, |of| done as f32 / of as f32);
        let text = of.map_or_else(|| megabytes(done), |of| format!("{} of {}", megabytes(done), megabytes(of)));
        ui.add(ProgressBar::new(part).text(&text)).tag("dialog.updates.progress", &text, "label");
    }
    ui.add_space(8.0);
    let mut at_start = shell.prefs.check_updates;
    let r = ui.checkbox(&mut at_start, "Check for updates at the start");
    let r = r.tag_with(
        "dialog.updates.at_start",
        "Check for updates at the start",
        "checkbox",
        None,
        shell.prefs.check_updates.into(),
    );
    if r.help("Asks GitHub for the number of the newest release. It is only installed when you say so").changed() {
        shell.dispatch(&CommandCall::new(crate::prefs::COMMAND).with("check_updates", at_start)).ok();
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let run = |shell: &mut Shell, command: &str| drop(shell.dispatch(&CommandCall::new(command)));
        if state == State::Installed && button(ui, "dialog.updates.restart", "Restart Now", None) {
            // With unsaved work this opens the dialog that asks about it.
            run(shell, RESTART);
            return false;
        }
        let can_install = shell.availability(INSTALL, &Map::new()).enabled;
        let again = matches!(state, State::Failed(_));
        if can_install
            && button(ui, "dialog.updates.install", if again { "Try to Install Again" } else { "Download and Install" }, None)
        {
            run(shell, INSTALL);
        }
        if state == State::Installing && button(ui, "dialog.updates.cancel", "Cancel", None) {
            run(shell, CANCEL);
        }
        if !busy
            && matches!(state, State::Idle | State::Current | State::Failed(_))
            && button(ui, "dialog.updates.check", "Check Again", None)
        {
            run(shell, CHECK);
        }
        if let Some(r) = latest.filter(|_| state != State::Current)
            && button(ui, "dialog.updates.page", "Release Page", None)
        {
            shell.request(AppRequest::OpenUrl(r.page()));
        }
        !button(ui, "dialog.updates.close", "Close", None)
    })
    .inner
}
