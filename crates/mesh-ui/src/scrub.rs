//! Labels that change their number when dragged sideways.

use crate::widgets::Tag;
use crate::{Shell, prefs::Prefs};
use egui::{CursorIcon, Label, Response, RichText, Sense, Ui};
use mesh_core::LengthUnit;
use mesh_scene::{ParamKind, SessionKind};

/// A drag on a label.
#[derive(Clone, Debug)]
pub(crate) struct Scrub {
    id: String,
    /// The value at the press, for callers that set absolute values.
    pub base: f64,
    /// Travel so far, after the speed modifiers.
    travel: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ScrubStep {
    /// The total travel in points and the value at the press.
    Move { travel: f64, base: f64 },
    /// The button went up after at least one move.
    End,
}

/// Shift is ten times faster, Ctrl ten times finer.
pub(crate) fn label(
    ui: &mut Ui,
    scrub: &mut Option<Scrub>,
    prefs: &Prefs,
    id: &str,
    text: RichText,
    help: &str,
    base: f64,
) -> (Response, Option<ScrubStep>) {
    // Not focusable: Tab goes from field to field.
    let name = text.text().to_owned();
    let r = ui.add(Label::new(text).selectable(false).sense(Sense::DRAG)).on_hover_cursor(CursorIcon::ResizeHorizontal);
    let r = r.tag(format!("{id}.scrub"), &name, "scrub").help(help);
    if r.drag_started_by(egui::PointerButton::Primary) {
        // A field that is being typed into finishes first.
        ui.memory_mut(|m| m.stop_text_input());
        *scrub = Some(Scrub { id: id.to_owned(), base, travel: 0.0 });
    }
    let step = match scrub {
        Some(s) if s.id == id => {
            let m = ui.input(|i| i.modifiers);
            let speed = if m.shift { 10.0 } else { 1.0 } * if m.ctrl || m.command { 0.1 } else { 1.0 };
            let moved = f64::from(r.drag_motion().x) * speed * prefs.scrub_speed;
            s.travel += moved;
            let (travel, base) = (s.travel, s.base);
            if r.drag_stopped() || !r.dragged() {
                *scrub = None;
                Some(ScrubStep::End)
            } else {
                (moved != 0.0).then_some(ScrubStep::Move { travel, base })
            }
        }
        _ => None,
    };
    (r, step)
}

/// How much one point of travel changes a value: metres, degrees or a plain number.
pub(crate) fn per_point(kind: ParamKind, unit: LengthUnit) -> f64 {
    match kind {
        ParamKind::Length | ParamKind::Point => match unit {
            LengthUnit::Mm => 0.0002,
            LengthUnit::Cm => 0.0005,
            LengthUnit::M => 0.01,
            LengthUnit::In | LengthUnit::Ft => 0.02 * unit.metres(),
        },
        ParamKind::Angle | ParamKind::Angles => 0.5,
        ParamKind::Integer => 0.125,
        _ => 0.01,
    }
}

/// The change for a travel, in whole steps so that the numbers stay short.
pub(crate) fn change(kind: ParamKind, unit: LengthUnit, travel: f64) -> f64 {
    let step = per_point(kind, unit);
    let raw = travel * step;
    let grain = if kind == ParamKind::Integer { 1.0 } else { step * 0.1 };
    (raw / grain).round() * grain
}

impl Shell {
    /// Undoes a scrub in progress. False when there is none.
    pub(crate) fn cancel_scrub(&mut self) -> bool {
        if self.scrub.take().is_none() {
            return false;
        }
        if self.engine().session().is_some_and(|s| s.kind() == SessionKind::Drag) {
            self.engine_mut().cancel_session();
        }
        self.report(&Ok(mesh_scene::CommandOutcome::unchanged("Cancelled")));
        true
    }

    /// Shows a scrub as a preview; [`Shell::end_drag`] makes it one undo entry.
    pub(crate) fn drag_command(&mut self, call: mesh_scene::CommandCall) {
        let running = self.engine().session().is_some_and(|s| s.kind() == SessionKind::Drag && s.call().command == call.command);
        let command = call.command.clone();
        let r = if running {
            self.engine_mut().update_session(call.params)
        } else {
            self.engine_mut().begin_session(SessionKind::Drag, call)
        };
        if let Err(e) = r {
            self.warn(self.in_words(&command, e).to_string());
        }
    }

    /// Commits a drag session, or drops it when its last state is not valid.
    pub(crate) fn end_drag(&mut self) {
        if self.engine().session().is_some_and(|s| s.kind() == SessionKind::Drag) {
            let r = self.engine_mut().commit_session();
            if r.is_err() {
                self.engine_mut().cancel_session();
            }
            self.report(&r);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_are_round_numbers() {
        assert_eq!(change(ParamKind::Integer, LengthUnit::Mm, 20.0), 3.0);
        assert!((change(ParamKind::Length, LengthUnit::Mm, 25.0) - 0.005).abs() < 1e-12);
        assert_eq!(LengthUnit::Mm.format(change(ParamKind::Length, LengthUnit::Mm, 7.13)), "1.42 mm");
        assert!((change(ParamKind::Angle, LengthUnit::Mm, -30.0) + 15.0).abs() < 1e-9);
    }
}
