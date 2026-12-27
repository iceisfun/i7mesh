//! Turns protocol requests into command calls and frames of input.

use crate::ClientId;
use egui::{Context, Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, Pos2, TouchPhase};
use mesh_control::{
    Button, ControlError, HelloDto, KeyAction, Method, Modifier, PROTOCOL_VERSION, Place, PointerAction, PointerParams,
    ResizeParams, ScreenshotParams,
};
use mesh_scene::{CommandError, CommandOutcome, JobId, SessionKind};
use mesh_ui::{Shell, control_error, widgets};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::time::Duration;

type Answer = Result<Value, ControlError>;

/// The input of one frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InputFrame {
    pub events: Vec<Event>,
    /// Seconds since the frame before. The headless host uses it as the clock; the window waits at
    /// least this long.
    pub seconds: f64,
}

/// What the host has to do for a request.
#[derive(Debug)]
pub enum Step {
    /// Show these frames, then more until the interface is at rest and the reply is known, then answer. With `wait`
    /// it is at rest when nothing is being computed any more. See [`PATIENCE`].
    Frames {
        frames: Vec<InputFrame>,
        reply: Reply,
        wait: bool,
    },
    /// Nothing on screen changes.
    Answer(Answer),
    Resize(ResizeParams),
    Screenshot(ScreenshotParams),
    Shutdown,
}

/// What the answer to a request is, once its frames are shown.
#[derive(Debug)]
pub enum Reply {
    /// The status line.
    Status,
    Ready(Answer),
    /// This, with what was found out about live booleans since.
    Outcome(CommandOutcome),
    /// How this command ended.
    Job(JobId),
    /// The edit in progress, or why its values are wrong. The serial number is that of one just begun, which goes away
    /// when it cannot be shown.
    Session(Option<u64>),
}

impl Reply {
    /// Whether what it tells is not known yet. While somebody drags, a result waits for the end of that.
    pub fn is_open(&self, shell: &Shell) -> bool {
        match self {
            Reply::Job(id) => shell.engine().pending() == Some(*id),
            Reply::Session(_) => shell.engine().session().is_some_and(|s| s.is_working()),
            Reply::Status | Reply::Ready(_) | Reply::Outcome(_) => false,
        }
    }

    pub fn give(self, shell: &mut Shell, ctx: &Context) -> Answer {
        match self {
            Reply::Status => json_of(json!({"status": shell.ui_dto(ctx).status})),
            Reply::Ready(a) => a,
            Reply::Outcome(o) => outcome(Ok(with_late(o, shell))),
            Reply::Job(id) => match shell.take_result(id) {
                Some(r) => outcome(r.map(|o| with_late(o, shell))),
                None => Err(ControlError::new("busy", "the result waits for the end of another edit")),
            },
            Reply::Session(begun) => {
                let session = shell.engine().session();
                let error = session.and_then(|s| s.error()).map(control_error);
                if error.is_some() && session.is_some_and(|s| Some(s.serial()) == begun) {
                    shell.engine_mut().cancel_session();
                }
                error.map_or_else(|| json_of(shell.session_dto()), Err)
            }
        }
    }
}

/// How long a request waits for what is being computed; then that is given up. A client may have less patience
/// than the MCP server, which has 180 s.
pub const PATIENCE: Duration = Duration::from_secs(150);

const FRAME: f64 = 1.0 / 60.0;
/// Between separate clicks, on top of the double-click time, so that they stay separate.
const CLICK_PAUSE: f64 = 0.1;

/// The simulated hand: where the pointer is and which modifier keys are held.
#[derive(Clone, Debug, Default)]
pub struct Driver {
    held: Modifiers,
    /// Other keys that were pressed and not yet released.
    keys: BTreeSet<Key>,
    pointer: Pos2,
    /// The drag session begun over the protocol: who began it, and which one it is.
    session: Option<(ClientId, u64)>,
    /// Filled in by the host.
    pub mode: String,
    pub adapter: String,
}

fn bad(m: impl Into<String>) -> ControlError {
    ControlError::new("bad_params", m)
}

fn json_of(v: impl serde::Serialize) -> Answer {
    serde_json::to_value(v).map_err(|e| ControlError::new("internal", e.to_string()))
}

fn outcome(r: Result<CommandOutcome, CommandError>) -> Answer {
    r.map_err(|e| control_error(&e)).and_then(json_of)
}

fn with_late(mut o: CommandOutcome, shell: &mut Shell) -> CommandOutcome {
    o.notes.extend(shell.take_late());
    o
}

fn reply_to(r: Result<CommandOutcome, CommandError>, wait: bool) -> Reply {
    match r {
        Ok(CommandOutcome { pending: Some(id), .. }) if wait => Reply::Job(id),
        Ok(o) => Reply::Outcome(o),
        Err(e) => Reply::Ready(Err(control_error(&e))),
    }
}

impl Driver {
    pub fn new(mode: &str, adapter: String) -> Self {
        Driver { mode: mode.into(), adapter, ..Self::default() }
    }

    /// A key is held down between requests.
    pub fn holds_keys(&self) -> bool {
        self.held.any() || !self.keys.is_empty()
    }

    /// Ends what a client that has gone away can no longer end itself. An edit left open would lock
    /// the document for everybody else.
    pub fn left(&mut self, shell: &mut Shell, client: ClientId) {
        let Some((_, serial)) = self.session.take_if(|(c, _)| *c == client) else { return };
        if shell.engine().session().is_some_and(|s| s.serial() == serial) {
            shell.engine_mut().cancel_session();
            shell.warn("Cancelled an edit whose control client is gone");
        }
    }

    pub fn start(&mut self, shell: &mut Shell, ctx: &Context, client: ClientId, method: Method) -> Step {
        let begins = matches!(method, Method::SessionBegin(_));
        let left_alone = shell.is_working();
        let mut step = self.plan(shell, ctx, method);
        if let Ok(Step::Frames { wait, .. }) = &mut step {
            // Not for something that nobody has waited for before: they want to go on meanwhile.
            *wait &= !left_alone;
        }
        if begins && step.is_ok() {
            // A failed begin leaves the one before, if any, alone.
            let now = shell.engine().session().filter(|s| s.kind() == SessionKind::Drag).map(|s| (client, s.serial()));
            if self.session.is_none_or(|(_, serial)| now.is_none_or(|(_, n)| n != serial)) {
                self.session = now;
            }
        }
        step.unwrap_or_else(|e| Step::Answer(Err(e)))
    }

    fn plan(&mut self, shell: &mut Shell, ctx: &Context, method: Method) -> Result<Step, ControlError> {
        let then = |reply: Reply| Step::Frames { frames: Vec::new(), reply, wait: true };
        let settle = |answer: Answer| then(Reply::Ready(answer));
        Ok(match method {
            Method::Hello(_) => Step::Answer(json_of(HelloDto {
                protocol: PROTOCOL_VERSION,
                app: "i7mesh".into(),
                version: mesh_control::version().into(),
                mode: self.mode.clone(),
                adapter: self.adapter.clone(),
            })),
            Method::CommandRun(p) => {
                let wait = p.wait;
                let r = shell.dispatch(&Shell::call_from(p)?);
                Step::Frames { frames: Vec::new(), reply: reply_to(r, wait), wait }
            }
            Method::CommandList(p) => Step::Answer(json_of(shell.commands_dto(&p.prefix))),
            Method::SessionBegin(p) => {
                let wait = p.wait;
                let call = Shell::call_from(p)?;
                shell.finish_typing().map_err(|e| control_error(&e))?;
                match shell.engine_mut().begin_session(SessionKind::Drag, call) {
                    Ok(()) if wait => then(Reply::Session(shell.engine().session().map(|s| s.serial()))),
                    Ok(()) => Step::Frames { frames: Vec::new(), reply: Reply::Ready(json_of(shell.session_dto())), wait },
                    Err(e) => settle(Err(control_error(&e))),
                }
            }
            Method::SessionUpdate(p) => {
                let r = shell.engine_mut().update_session(p.params);
                r.map_or_else(|e| settle(Err(control_error(&e))), |()| then(Reply::Session(None)))
            }
            Method::SessionCommit(_) => {
                shell.take_late();
                then(reply_to(shell.engine_mut().commit_session(), true))
            }
            Method::SessionCancel(_) => {
                shell.engine_mut().cancel_session();
                settle(json_of(shell.session_dto()))
            }
            Method::SceneGet(_) => Step::Answer(json_of(shell.scene_dto())),
            Method::MeshGet(p) => Step::Answer(shell.mesh_dto(&p.node).and_then(json_of)),
            Method::SelectionGet(_) => Step::Answer(json_of(shell.selection_dto())),
            Method::HistoryGet(_) => Step::Answer(json_of(shell.history_dto())),
            Method::UiState(_) => Step::Answer(json_of(shell.ui_dto(ctx))),
            Method::UiWidgets(p) => {
                let label = p.label.to_lowercase();
                let mut all = widgets::all(ctx);
                all.retain(|w| w.id.starts_with(&p.prefix) && w.label.to_lowercase().contains(&label));
                Step::Answer(json_of(all))
            }
            Method::UiLocate(p) => Step::Answer(shell.locate(ctx, &p.at).map(|p| json!({"x": p.x, "y": p.y}))),
            Method::UiPointer(p) => self.pointer(shell, ctx, &p)?,
            Method::UiScroll(p) => {
                let at = self.place(shell, ctx, p.at.as_ref())?;
                self.pointer = at;
                let m = self.with(&p.modifiers);
                let wheel = Event::MouseWheel {
                    unit: MouseWheelUnit::Line,
                    delta: p.lines.into(),
                    phase: TouchPhase::Move,
                    source: MouseWheelSource::Wheel,
                    modifiers: m,
                };
                self.frames(m, vec![vec![Event::PointerMoved(at)], vec![wheel]])
            }
            Method::UiKey(p) => self.key(&p.key, p.action, &p.modifiers)?,
            Method::UiText(p) => {
                if !ctx.text_edit_focused() {
                    return Err(ControlError::new("not_found", "no text field has the keyboard; click one first"));
                }
                self.frames(self.held, vec![vec![Event::Text(p.text)]])
            }
            Method::UiStep(p) => {
                if p.frames > 10_000 || !(0.0..=60.0).contains(&p.seconds) {
                    return Err(bad("at most 10000 frames of at most 60 seconds"));
                }
                let frame = InputFrame { events: Vec::new(), seconds: p.seconds };
                Step::Frames { frames: vec![frame; p.frames as usize], reply: Reply::Status, wait: false }
            }
            Method::UiResize(p) => Step::Resize(p),
            Method::Screenshot(p) => Step::Screenshot(p),
            Method::Shutdown(_) => Step::Shutdown,
        })
    }

    fn with(&self, extra: &[Modifier]) -> Modifiers {
        extra.iter().fold(self.held, |m, e| m | modifier(*e))
    }

    fn place(&self, shell: &Shell, ctx: &Context, at: Option<&Place>) -> Result<Pos2, ControlError> {
        at.map_or(Ok(self.pointer), |p| shell.locate(ctx, p))
    }

    /// One frame per list of events, with the modifiers held around them.
    fn frames(&self, m: Modifiers, lists: Vec<Vec<Event>>) -> Step {
        let mut frames: Vec<InputFrame> = lists.into_iter().map(|events| InputFrame { events, seconds: FRAME }).collect();
        if m != self.held {
            let change = |from, to| InputFrame { events: change(from, to), seconds: FRAME };
            frames.insert(0, change(self.held, m));
            frames.push(change(m, self.held));
        }
        Step::Frames { frames, reply: Reply::Status, wait: true }
    }

    fn pointer(&mut self, shell: &Shell, ctx: &Context, p: &PointerParams) -> Result<Step, ControlError> {
        let at = self.place(shell, ctx, p.at.as_ref())?;
        let m = self.with(&p.modifiers);
        let button = match p.button {
            Button::Left => PointerButton::Primary,
            Button::Middle => PointerButton::Middle,
            Button::Right => PointerButton::Secondary,
        };
        let press = |pos, pressed| vec![Event::PointerButton { pos, button, pressed, modifiers: m }];
        let mut list = vec![vec![Event::PointerMoved(at)]];
        let mut end = at;
        match p.action {
            PointerAction::Move => {}
            PointerAction::Press => list.push(press(at, true)),
            PointerAction::Release => list.push(press(at, false)),
            PointerAction::Click => list.extend([press(at, true), press(at, false)]),
            PointerAction::DoubleClick => list.extend([press(at, true), press(at, false), press(at, true), press(at, false)]),
            PointerAction::Drag => {
                end = self.place(shell, ctx, Some(p.to.as_ref().ok_or_else(|| bad("a drag needs 'to'"))?))?;
                let steps = if p.steps == 0 { 10 } else { p.steps.min(10_000) };
                list.push(press(at, true));
                list.extend((1..=steps).map(|i| vec![Event::PointerMoved(at.lerp(end, i as f32 / steps as f32))]));
                list.push(press(end, false));
            }
        }
        if p.pause.is_some_and(|s| !(0.0..=10.0).contains(&s)) {
            return Err(bad("'pause' is at most 10 seconds"));
        }
        self.pointer = end;
        let mut step = self.frames(m, list);
        if let Step::Frames { frames, .. } = &mut step
            && matches!(p.action, PointerAction::Press | PointerAction::Click | PointerAction::DoubleClick | PointerAction::Drag)
            && let Some(first) = frames.first_mut()
        {
            let apart = || ctx.options(|o| o.input_options.max_double_click_delay) + CLICK_PAUSE;
            first.seconds = p.pause.map_or_else(apart, f64::from).max(FRAME);
        }
        Ok(step)
    }

    fn key(&mut self, name: &str, action: KeyAction, extra: &[Modifier]) -> Result<Step, ControlError> {
        let held = match name.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => Some(Modifier::Ctrl),
            "shift" => Some(Modifier::Shift),
            "alt" => Some(Modifier::Alt),
            _ => None,
        };
        if let Some(k) = held {
            let (one, before) = (modifier(k), self.held);
            match action {
                KeyAction::Press => self.held |= one,
                KeyAction::Release => self.held = without(self.held, k),
                KeyAction::Tap => {
                    return Ok(self.frames(self.held, vec![change(before, before | one), change(before | one, before)]));
                }
            }
            return Ok(self.frames(self.held, vec![change(before, self.held)]));
        }
        let key = Key::from_name(name).ok_or_else(|| bad(format!("there is no key '{name}'")))?;
        if action == KeyAction::Press {
            self.keys.insert(key);
        } else {
            self.keys.remove(&key);
        }
        let m = self.with(extra);
        let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: m };
        let mut down = vec![event(true)];
        // A real keyboard also reports the character it types.
        let typed = key.symbol_or_name();
        if !m.ctrl && !m.alt && typed.chars().count() == 1 && typed.is_ascii() {
            down.push(Event::Text(if m.shift { typed.to_owned() } else { typed.to_lowercase() }));
        } else if key == Key::Space && !m.ctrl && !m.alt {
            down.push(Event::Text(" ".into()));
        }
        Ok(self.frames(
            m,
            match action {
                KeyAction::Tap => vec![down, vec![event(false)]],
                KeyAction::Press => vec![down],
                KeyAction::Release => vec![vec![event(false)]],
            },
        ))
    }
}

/// What the window system says when modifiers go down and up: they are also keys of their own.
fn change(from: Modifiers, to: Modifiers) -> Vec<Event> {
    let keys = [(from.ctrl, to.ctrl, Key::ControlLeft), (from.shift, to.shift, Key::ShiftLeft), (from.alt, to.alt, Key::AltLeft)];
    let mut events: Vec<Event> = keys
        .into_iter()
        .filter(|(was, is, _)| was != is)
        .map(|(_, pressed, key)| Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: from })
        .collect();
    events.push(Event::ModifiersChanged(to));
    events
}

fn modifier(m: Modifier) -> Modifiers {
    match m {
        // Outside macOS, the command modifier is Ctrl.
        Modifier::Ctrl => Modifiers { ctrl: true, command: true, ..Modifiers::NONE },
        Modifier::Shift => Modifiers::SHIFT,
        Modifier::Alt => Modifiers::ALT,
    }
}

fn without(m: Modifiers, k: Modifier) -> Modifiers {
    match k {
        Modifier::Ctrl => Modifiers { ctrl: false, command: false, ..m },
        Modifier::Shift => Modifiers { shift: false, ..m },
        Modifier::Alt => Modifiers { alt: false, ..m },
    }
}
