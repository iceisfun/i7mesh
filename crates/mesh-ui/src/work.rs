//! What is computed on another thread: taking the results over, waiting for them, and showing that it goes on.

use crate::Shell;
use crate::widgets::Tag;
use egui::{Context, ProgressBar, RichText, Ui};
use mesh_ops::Diagnostic;
use mesh_scene::{CommandCall, CommandError, CommandOutcome, JobId, Work, WorkEvent};
use std::collections::VecDeque;
use std::time::Duration;

/// How often a window looks whether a result is there.
const LOOK: Duration = Duration::from_millis(15);

/// The last results, for clients that wait for one.
pub(crate) type Results = VecDeque<(JobId, Result<CommandOutcome, CommandError>)>;

impl Shell {
    /// Whether something is being computed.
    pub fn is_working(&self) -> bool {
        self.engine().work().is_some()
    }

    /// Takes over what is done. To be called in every frame, and also while the window is not drawn. Whether anything
    /// has changed.
    pub fn poll_work(&mut self, ctx: &Context) -> bool {
        let before = self.engine().revision();
        let events = self.engine_mut().poll();
        let changed = !events.is_empty() || self.engine().revision() != before;
        self.take_over(events);
        if self.is_working() {
            ctx.request_repaint_after(LOOK);
        }
        if changed {
            ctx.request_repaint();
        }
        changed
    }

    /// Waits until everything is computed. What takes longer than `limit` is given up.
    pub fn finish_work(&mut self, limit: Duration) {
        let events = self.engine_mut().finish(Some(limit));
        self.take_over(events);
    }

    /// Stops what is being computed because it takes too long.
    pub fn give_up_work(&mut self) {
        self.engine_mut().give_up_work();
        let events = self.engine_mut().poll();
        self.take_over(events);
    }

    /// How a command ended that was pending, once.
    pub fn take_result(&mut self, id: JobId) -> Option<Result<CommandOutcome, CommandError>> {
        let i = self.results.iter().position(|r| r.0 == id)?;
        self.results.remove(i).map(|r| r.1)
    }

    /// What was found out about live booleans since the last command, once.
    pub fn take_late(&mut self) -> Vec<Diagnostic> {
        std::mem::take(&mut self.late)
    }

    fn take_over(&mut self, events: Vec<WorkEvent>) {
        for e in events {
            self.job_ended(&e);
            match &e.result {
                _ if e.told => {}
                // What it was about has changed; nothing went wrong.
                Err(why @ CommandError::Cancelled(_)) => self.warn(why.to_string()),
                r => self.report(r),
            }
            if self.results.len() == 8 {
                self.results.pop_front();
            }
            self.results.push_back((e.id, e.result));
        }
        let notices = self.engine_mut().take_notices();
        if !notices.is_empty() {
            let text: Vec<&str> = notices.iter().map(|n| n.message.as_str()).collect();
            self.warn(text.join(". "));
            self.late.extend(notices);
        }
    }
}

fn text(w: &Work) -> String {
    let step = if w.of > 1 { format!(" {} of {}", w.step, w.of) } else { String::new() };
    format!("{}{step}, {:.0} s", w.label, w.seconds.floor())
}

/// At the right end of the status line, from right to left.
pub(crate) fn show(shell: &mut Shell, ui: &mut Ui) {
    let Some(w) = shell.engine().work() else { return };
    let r = ui.small_button("Cancel").tag("status.work.cancel", "Cancel", "button");
    if r.help("Stop what is being computed; the scene stays as it is").clicked() {
        shell.dispatch(&CommandCall::new("edit.cancel_work")).ok();
    }
    let text = text(&w);
    ui.label(RichText::new(&text)).tag("status.work", &text, "label");
    ui.add(ProgressBar::new(w.progress).desired_width(48.0).desired_height(8.0));
    ui.separator();
}
