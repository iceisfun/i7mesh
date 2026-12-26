//! The Hotkey Editor: every command and tool with its keys, by category.
//!
//! A key can be pressed, tapped or held, a command can have any number of them, and a key that is in
//! use changes its command only after a question. All changes are `keys.*` commands.

use crate::keymap::{CLASSIC, Slot, Trigger, allowed, can_be_held, is_modifier};
use crate::menus::{Entry, MENUS, Menu, OUTLINER_CONTEXT, PANE_MENUS};
use crate::prefs::Navigation;
use crate::widgets::Tag;
use crate::{Binding, KeyCombo, Keymap, Shell, theme};
use egui::{Button, Context, Key, Modifiers, RichText, ScrollArea, TextEdit, Ui, Window};
use mesh_scene::CommandCall;
use serde_json::{Map, Value};

#[derive(Debug)]
pub(crate) struct Shortcuts {
    filter: String,
    category: String,
    /// Only what this key does, however it is used.
    key: Option<KeyCombo>,
    capture: Option<Capture>,
    ask: Option<Question>,
    classic: Keymap,
    raise: bool,
}

impl Default for Shortcuts {
    fn default() -> Self {
        Shortcuts {
            filter: String::new(),
            category: ALL.into(),
            key: None,
            capture: None,
            ask: None,
            classic: Keymap::default(),
            raise: true,
        }
    }
}

/// Waiting for a key.
#[derive(Debug)]
struct Capture {
    /// `None` looks up what the key does.
    bind: Option<Target>,
    /// Why the last key is not possible.
    problem: Option<String>,
}

/// The entry that gets the next key.
#[derive(Clone, Debug)]
struct Target {
    command: String,
    params: Map<String, Value>,
    /// The key it replaces.
    old: Option<Slot>,
    on: Trigger,
}

/// Something that takes keys away from other commands.
#[derive(Debug)]
struct Question {
    text: String,
    yes: &'static str,
    then: CommandCall,
}

/// A command with fixed parameters.
struct Line {
    category: String,
    command: String,
    params: Map<String, Value>,
    title: String,
    /// The text in the menu, if it is another one.
    menu_text: &'static str,
}

const ALL: &str = "all";
const CUSTOMIZED: &str = "customized";
const UNBOUND: &str = "unbound";
const OTHER: &str = "other";
const MOUSE: &str = "mouse";
const ROW: f32 = 24.0;

/// `edit.undo`, or `select.mode:face` with fixed parameters.
fn key_of(command: &str, params: &Map<String, Value>) -> String {
    let values: Vec<_> = params.values().map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned)).collect();
    if values.is_empty() { command.to_owned() } else { format!("{command}:{}", values.join(",")) }
}

/// The label of the menu that runs a command.
fn menu_of(command: &str) -> Option<&'static str> {
    fn visit(m: &'static Menu, command: &str) -> Option<&'static str> {
        m.entries.iter().find_map(|e| match e {
            Entry::Sub(s) => visit(s, command),
            Entry::Run(c) | Entry::Named(c, _) if *c == command => Some(m.label),
            _ => None,
        })
    }
    MENUS.iter().find_map(|m| visit(m, command))
}

fn title(shell: &Shell, command: &str, params: &Map<String, Value>) -> String {
    // "OBJ" is in two menus; say which one when a name is there more than once.
    let label = |c: &str| {
        let Some(spec) = shell.registry().get(c) else { return c.to_owned() };
        let twice = shell.registry().iter().filter(|s| s.label == spec.label).count() > 1;
        match menu_of(c).filter(|_| twice) {
            Some(_) if c.starts_with("tool.") => format!("{} Tool", spec.label),
            Some(m) => format!("{m}: {}", spec.label),
            None => spec.label.to_owned(),
        }
    };
    if command == "window.options"
        && let Some(of) = params.get("command").and_then(Value::as_str)
    {
        return format!("{} Options", label(of));
    }
    let say = |(name, v): (&String, &Value)| match v {
        Value::String(s) => s.replace('_', " "),
        Value::Bool(true) => name.replace('_', " "),
        Value::Bool(false) => format!("not {}", name.replace('_', " ")),
        Value::Number(n) => n.as_f64().map_or_else(|| n.to_string(), |n| format!("{}", (n * 100.0).round() / 100.0)),
        v => v.to_string(),
    };
    let values: Vec<_> = params.iter().map(say).collect();
    let label = label(command);
    if values.is_empty() { label } else { format!("{label}: {}", values.join(", ")) }
}

/// Every command, in the order of the menus. What only scripts can use comes last.
fn lines(shell: &Shell, classic: &Keymap) -> Vec<Line> {
    fn visit(shell: &Shell, out: &mut Vec<Line>, category: &str, m: &'static Menu) {
        for e in m.entries {
            let (command, params, text) = match e {
                Entry::Sub(s) => {
                    visit(shell, out, category, s);
                    continue;
                }
                Entry::Run(c) => (*c, Map::new(), ""),
                Entry::Named(c, label) => (*c, Map::new(), *label),
                Entry::With { command, label, .. } => {
                    let Some(item) = e.item(shell, &Map::new()) else { continue };
                    (*command, item.call.params, *label)
                }
                Entry::RecentFiles | Entry::SavedSets | Entry::Line => continue,
            };
            add(shell, out, Some(category), command, params, text);
        }
    }
    fn add(
        shell: &Shell,
        out: &mut Vec<Line>,
        category: Option<&str>,
        command: &str,
        params: Map<String, Value>,
        menu_text: &'static str,
    ) {
        if out.iter().any(|l| l.command == command && l.params == params) {
            return;
        }
        // Beside its relatives when it is in no menu itself.
        let like = out.iter().rposition(|l| l.command == command);
        let category = category.map(str::to_owned).or_else(|| Some(out[like?].category.clone())).unwrap_or(OTHER.into());
        let title = title(shell, command, &params);
        let line = Line { category, command: command.to_owned(), params, title, menu_text };
        out.insert(like.map_or(out.len(), |i| i + 1), line);
    }
    let mut out = Vec::new();
    for m in MENUS {
        visit(shell, &mut out, m.id, m);
    }
    PANE_MENUS.iter().for_each(|m| visit(shell, &mut out, "display", m));
    visit(shell, &mut out, "edit", &OUTLINER_CONTEXT);
    // Also with parameters that no menu has.
    for b in classic.bindings().iter().chain(shell.keymap().bindings()) {
        add(shell, &mut out, None, &b.command, b.params.clone(), "");
    }
    for s in shell.registry().iter() {
        if !out.iter().any(|l| l.command == s.id) {
            add(shell, &mut out, None, s.id, Map::new(), "");
        }
    }
    let place = |l: &Line| MENUS.iter().position(|m| m.id == l.category).unwrap_or(MENUS.len());
    out.sort_by_key(place);
    out
}

fn category_label(id: &str) -> &str {
    match id {
        ALL => "All Commands",
        CUSTOMIZED => "Customized",
        UNBOUND => "Without a Key",
        OTHER => "Scripting and More",
        MOUSE => "Mouse and Fixed Keys",
        id => MENUS.iter().find(|m| m.id == id).map_or(id, |m| m.label),
    }
}

/// Input that is not in the key map.
fn fixed(shell: &Shell) -> Vec<(String, &'static str)> {
    let mut all: Vec<(String, &str)> = [
        ("Escape", "Cancel the drag, close the menu or the last window"),
        ("Enter", "Finish an open edit"),
        ("Tab", "Go to the next field or button"),
        ("Left", "Pick, or drag a handle; Shift toggles, Ctrl removes, Ctrl+Shift adds"),
        ("Double click", "Take all that is connected"),
        ("Right click", "List of pick modes and actions"),
        ("Right hold", "Marking menu: pick modes; Shift edits, Ctrl changes the selection"),
        ("Middle drag", "On a menu item: put it on the shelf"),
        ("Wheel", "Zoom"),
    ]
    .map(|(k, w)| (k.to_owned(), w))
    .into();
    if shell.prefs.navigation == Navigation::Custom {
        let [orbit, pan, zoom] = shell.prefs.drags.map(|d| d.to_string());
        all.extend([(orbit, "Orbit"), (pan, "Pan"), (zoom, "Zoom")]);
    } else {
        all.extend([("Alt+Left", "Orbit"), ("Alt+Middle", "Pan"), ("Alt+Right", "Zoom")].map(|(k, w)| (k.to_owned(), w)));
        if shell.prefs.navigation == Navigation::AltOrMiddle {
            all.push(("Middle".into(), "Orbit; with Shift pan, with Ctrl zoom"));
        }
    }
    all
}

pub(crate) fn show(shell: &mut Shell, ctx: &Context) {
    let Some(mut state) = shell.shortcuts.take() else { return };
    let (mut open, mut close) = (true, false);
    if state.raise && state.capture.is_some() {
        // It was started from elsewhere, and a field with the keyboard would end it.
        drop_focus(ctx);
    }
    let screen = ctx.content_rect();
    let size = egui::vec2(840.0, 560.0).min(screen.size() - egui::vec2(24.0, 60.0));
    let r = Window::new("Hotkey Editor")
        .id(egui::Id::unique("dialog.shortcuts"))
        .open(&mut open)
        .collapsible(false)
        .default_size(size)
        .max_size(screen.size() - egui::vec2(16.0, 40.0))
        .default_pos(screen.center() - size * 0.5 - egui::vec2(0.0, 20.0))
        .show(ctx, |ui| contents(shell, ui, &mut state, &mut close));
    if let Some(r) = r {
        let r = r.response;
        if std::mem::take(&mut state.raise) {
            ctx.move_to_top(r.layer_id);
        }
        let value = state.category.as_str().into();
        crate::widgets::mark(ctx, r.layer_id, "dialog.shortcuts", "Hotkey Editor", "window", r.rect, value);
    }
    if open && !close {
        shell.shortcuts = Some(state);
    }
}

fn contents(shell: &mut Shell, ui: &mut Ui, state: &mut Shortcuts, close: &mut bool) {
    let small = |ui: &mut Ui, id: &str, text: &str, help: &str| {
        ui.button(text).tag(format!("dialog.shortcuts.{id}"), text, "button").help(help).clicked()
    };
    ui.horizontal(|ui| {
        let r = ui.add(TextEdit::singleline(&mut state.filter).hint_text("Search commands and keys").desired_width(220.0));
        r.tag_with("dialog.shortcuts.filter", "Search", "field", None, state.filter.as_str().into());
        if small(ui, "find", "Find by Key", "Press a key to see what it does") {
            state.start(ui.ctx(), None);
        }
        if let Some(k) = state.key {
            let text = format!("Only {k}  x");
            let r = ui.button(&text).tag_with("dialog.shortcuts.key", &text, "button", None, k.to_string().into());
            if r.help("Show all keys again").clicked() {
                state.key = None;
            }
        }
        let changed = *shell.keymap() != state.classic;
        let text = if changed { format!("{CLASSIC}, customized") } else { CLASSIC.to_owned() };
        ui.weak(&text).tag("dialog.shortcuts.profile", &text, "label");
    });
    prompt(shell, ui, state);
    ui.separator();
    let all = lines(shell, &state.classic);
    let (mut left, mut right) = crate::widgets::split(ui, 170.0);
    categories(&mut left, state);
    table(shell, &mut right, state, &all);
    ui.separator();
    ui.horizontal(|ui| {
        *close = small(ui, "close", "Close", "");
        if small(ui, "import", "Import...", "Replace all keys by those of a file") {
            shell.dispatch(&CommandCall::new("keys.import")).ok();
        }
        if small(ui, "export", "Export...", "Write all keys to a file") {
            shell.dispatch(&CommandCall::new("keys.export")).ok();
        }
        if small(ui, "reset_all", "Reset All", "Back to the keys of the Classic Modeling profile") {
            state.capture = None;
            let text = format!("Give up all changes and use the keys of {CLASSIC}?");
            state.ask = Some(Question { text, yes: "Reset All", then: CommandCall::new("keys.reset") });
        }
    });
}

fn categories(ui: &mut Ui, state: &mut Shortcuts) {
    let ids = [ALL].into_iter().chain(MENUS.iter().map(|m| m.id)).chain([OTHER, CUSTOMIZED, UNBOUND, MOUSE]);
    ScrollArea::vertical().id_salt("shortcut categories").show(ui, |ui| {
        ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
            for id in ids {
                let on = state.category == id;
                let label = category_label(id);
                let r = ui.selectable_label(on, label);
                if r.tag_with(format!("dialog.shortcuts.category.{id}"), label, "button", None, on.into()).clicked() {
                    id.clone_into(&mut state.category);
                }
            }
        });
    });
}

fn table(shell: &mut Shell, ui: &mut Ui, state: &mut Shortcuts, all: &[Line]) {
    enum Row<'a> {
        Head(&'a str),
        Line(&'a Line),
        Fixed(String, &'static str),
    }
    let filter = state.filter.trim().to_lowercase();
    let wanted = |l: &Line| {
        let keys = shell.keymap().of(&l.command, &l.params);
        let here = match state.category.as_str() {
            ALL => true,
            CUSTOMIZED => shell.keymap().is_changed(&state.classic, &l.command, &l.params),
            UNBOUND => keys.is_empty(),
            c => l.category == c,
        };
        let text = || {
            let keys: Vec<_> = keys.iter().map(|b| b.keys.to_string()).collect();
            let group = category_label(&l.category);
            format!("{group} {} {} {} {}", l.title, l.menu_text, l.command, keys.join(" ")).to_lowercase()
        };
        here && state.key.is_none_or(|k| keys.iter().any(|b| b.keys.keys == k))
            && filter.split_whitespace().all(|word| text().contains(word))
    };
    let mut rows: Vec<Row<'_>> = Vec::new();
    let mut last = "";
    for l in all.iter().filter(|l| wanted(l)) {
        if l.category != last {
            last = &l.category;
            rows.push(Row::Head(category_label(last)));
        }
        rows.push(Row::Line(l));
    }
    if matches!(state.category.as_str(), ALL | MOUSE) && state.key.is_none() {
        let more = fixed(shell).into_iter().filter(|(k, w)| format!("{k} {w}").to_lowercase().contains(&filter));
        let more: Vec<_> = more.map(|(k, w)| Row::Fixed(k, w)).collect();
        if !more.is_empty() {
            rows.push(Row::Head(category_label(MOUSE)));
            rows.extend(more);
        }
    }
    crate::widgets::scroll_beside(ui);
    let mut act = None;
    ui.spacing_mut().interact_size.y = ROW - 4.0;
    let area = ScrollArea::vertical().id_salt(("shortcuts", &state.category, &filter));
    if rows.is_empty() {
        area.auto_shrink(false).show(ui, |ui| ui.weak("Nothing fits."));
        return;
    }
    area.auto_shrink(false).show_rows(ui, ROW, rows.len(), |ui, range| {
        for (i, row) in range.clone().zip(&rows[range]) {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW), egui::Sense::hover());
            if i % 2 == 1 && !matches!(row, Row::Head(_)) {
                ui.painter().rect_filled(rect, 0.0, ui.visuals().faint_bg_color);
            }
            let mut ui = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(i)
                    .max_rect(rect.shrink2(egui::vec2(4.0, 0.0)))
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            match row {
                Row::Head(h) => drop(ui.label(RichText::new(*h).strong().color(theme::of(ui.ctx()).accent))),
                Row::Fixed(keys, what) => {
                    column(&mut ui, 250.0, |ui| ui.label(*what));
                    ui.monospace(keys);
                }
                Row::Line(l) => act = act.take().or(line(shell, &mut ui, l, &state.classic)),
            }
        }
    });
    match act {
        Some(Act::Capture(t)) => state.start(ui.ctx(), Some(t)),
        Some(Act::Run(call)) => drop(shell.dispatch(&call)),
        Some(Act::Reset(call)) => {
            state.ask = shell.keys_in_the_way(&call).map(|text| Question {
                text,
                yes: "Replace",
                then: call.clone().with("replace", true),
            });
            if state.ask.is_none() {
                shell.dispatch(&call).ok();
            }
        }
        None => {}
    }
}

enum Act {
    Capture(Target),
    Run(CommandCall),
    Reset(CommandCall),
}

fn column(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui) -> egui::Response) -> egui::Response {
    let left = ui.cursor().left();
    let r = ui.scope(|ui| {
        ui.set_max_width(width);
        add(ui)
    });
    ui.add_space((left + width - ui.cursor().left()).max(0.0));
    r.inner
}

fn line(shell: &Shell, ui: &mut Ui, l: &Line, classic: &Keymap) -> Option<Act> {
    let mut act = None;
    let spec = shell.registry().get(&l.command);
    let planned = spec.and_then(|s| (s.support)().reason());
    let key = key_of(&l.command, &l.params);
    let text = RichText::new(&l.title);
    let text = if planned.is_some() || spec.is_none() { text.weak() } else { text };
    let help = planned.or(spec.map(|s| s.help)).unwrap_or("This command is not installed");
    let r = column(ui, 250.0, |ui| ui.add(egui::Label::new(text).truncate()));
    r.tag_with(format!("dialog.shortcuts.entry.{key}"), &l.title, "label", None, l.category.as_str().into())
        .help(help)
        .on_hover_text(format!("{help}\n{}", l.command));
    // Both buttons come before the keys, so that they stay in view however many there are.
    let r = ui.add_enabled(spec.is_some(), Button::new("+").small());
    let why = spec.is_none().then_some("This command is not installed");
    let r = r.tag_with(format!("dialog.shortcuts.add.{key}"), format!("Add a key for {}", l.title), "button", why, Value::Null);
    if r.help("Add a key").clicked() {
        act = Some(Act::Capture(Target { command: l.command.clone(), params: l.params.clone(), old: None, on: Trigger::Press }));
    }
    if spec.is_some() && shell.keymap().is_changed(classic, &l.command, &l.params) {
        let r = ui.add(Button::new("Reset").small()).tag(format!("dialog.shortcuts.reset.{key}"), "Reset", "button");
        if r.help("Back to the keys this came with").clicked() {
            act = Some(Act::Reset(with_params(CommandCall::new("keys.reset").with("command", l.command.as_str()), &l.params)));
        }
    }
    for b in shell.keymap().of(&l.command, &l.params) {
        let keys = b.keys.to_string();
        let r = ui.add(Button::new(RichText::new(&keys).monospace()).small());
        let r = r.tag_with(format!("dialog.shortcuts.keys.{keys}"), &l.title, "button", None, keys.as_str().into());
        if r.help("Click to use another key instead").clicked() {
            act = Some(Act::Capture(Target {
                command: l.command.clone(),
                params: l.params.clone(),
                old: Some(b.keys),
                on: b.keys.on,
            }));
        }
        let r = ui.add(Button::new(RichText::new("x").weak()).small().frame_when_inactive(false));
        let r = r.tag(format!("dialog.shortcuts.remove.{keys}"), format!("Remove {keys}"), "button");
        if r.help("Take this key away").clicked() {
            act = Some(Act::Run(CommandCall::new("keys.unbind").with("keys", keys)));
        }
    }
    act
}

/// What is being waited for: a key, or an answer.
fn prompt(shell: &mut Shell, ui: &mut Ui, state: &mut Shortcuts) {
    let accent = theme::of(ui.ctx()).accent;
    if let Some(q) = &state.ask {
        let mut answer = None;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&q.text).color(accent)).tag("dialog.shortcuts.capture", &q.text, "label");
            if ui.button(q.yes).tag("dialog.shortcuts.replace", q.yes, "button").clicked() {
                answer = Some(true);
            }
            if ui.button("Keep").tag("dialog.shortcuts.keep", "Keep", "button").clicked() {
                answer = Some(false);
            }
        });
        if let Some(yes) = answer
            && let Some(q) = state.ask.take().filter(|_| yes)
        {
            shell.dispatch(&q.then).ok();
        }
        return;
    }
    let Some(c) = &mut state.capture else { return };
    let text = match (&c.bind, &c.problem) {
        (None, None) => "Press the key to look for, or Escape.".to_owned(),
        (None, Some(p)) => format!("{p} Press another key to look for."),
        (Some(t), Some(p)) => format!("{p} Press another key for {}.", title(shell, &t.command, &t.params)),
        (Some(t), None) => format!("Press the key for {}, or Escape.", title(shell, &t.command, &t.params)),
    };
    let mut cancel = false;
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(&text).color(accent)).tag("dialog.shortcuts.capture", &text, "label");
        if let Some(t) = &mut c.bind {
            for on in Trigger::ALL {
                let (id, label, help) = match on {
                    Trigger::Press => ("press", "Press", "Runs when the key goes down"),
                    Trigger::Tap => (
                        "tap",
                        "Tap",
                        "Runs when the key goes up after a short press; the same key can be held for something else",
                    ),
                    Trigger::Hold => ("hold", "Hold", "Works for as long as the key is down"),
                };
                let why = (on == Trigger::Hold && !can_be_held(&t.command)).then_some("This command happens at once");
                let r = ui.add_enabled(why.is_none(), Button::new(label).small().selected(t.on == on));
                let r = r.tag_with(format!("dialog.shortcuts.on.{id}"), label, "button", why, (t.on == on).into());
                if r.help(why.unwrap_or(help)).clicked() {
                    t.on = on;
                    c.problem = None;
                    // The next key is for the capture, not for this button.
                    drop_focus(ui.ctx());
                }
            }
        }
        cancel = ui.small_button("Cancel").tag("dialog.shortcuts.cancel_capture", "Cancel", "button").clicked();
    });
    if cancel {
        state.capture = None;
    }
}

fn drop_focus(ctx: &Context) {
    ctx.memory_mut(|m| m.focused().into_iter().for_each(|f| m.surrender_focus(f)));
}

fn with_params(call: CommandCall, params: &Map<String, Value>) -> CommandCall {
    if params.is_empty() { call } else { call.with("params", Value::Object(params.clone())) }
}

impl Shortcuts {
    fn start(&mut self, ctx: &Context, bind: Option<Target>) {
        drop_focus(ctx);
        self.ask = None;
        self.capture = Some(Capture { bind, problem: None });
    }
}

impl Target {
    fn call(&self, keys: Slot) -> CommandCall {
        let call = CommandCall::new("keys.bind").with("keys", keys.to_string()).with("command", self.command.as_str());
        let call = with_params(call, &self.params);
        match self.old {
            Some(old) => call.with("instead_of", old.to_string()),
            None => call,
        }
    }
}

impl Shell {
    pub(crate) fn describe(&self, b: &Binding) -> String {
        title(self, &b.command, &b.params)
    }

    pub(crate) fn open_shortcuts(&mut self, search: Option<&str>) {
        let s = self.shortcuts.get_or_insert_default();
        s.raise = true;
        if let Some(text) = search {
            (s.filter, s.category, s.key) = (text.to_owned(), ALL.into(), None);
        }
    }

    /// Opens the editor and waits for a key for the command.
    pub(crate) fn capture_shortcut(&mut self, command: &str, params: Map<String, Value>) {
        let label = self.registry().get(command).map(|s| s.label);
        self.open_shortcuts(label);
        let bind = Target { command: command.to_owned(), params, old: None, on: Trigger::Press };
        if let Some(s) = &mut self.shortcuts {
            s.ask = None;
            s.capture = Some(Capture { bind: Some(bind), problem: None });
        }
    }

    pub(crate) fn is_capturing(&self) -> bool {
        self.shortcuts.as_ref().is_some_and(|s| s.capture.is_some())
    }

    /// Stops waiting for a key.
    pub(crate) fn end_capture(&mut self) {
        if let Some(s) = &mut self.shortcuts {
            s.capture = None;
        }
    }

    /// Answers an open question with no. False when there is none.
    pub(crate) fn drop_question(&mut self) -> bool {
        self.shortcuts.as_mut().is_some_and(|s| s.ask.take().is_some())
    }

    /// While a key is being asked for, it goes there and nowhere else. False when none is. `with_super`
    /// says that the Super key is down, which is not one of the modifiers.
    pub(crate) fn feed_capture(&mut self, key: Key, m: Modifiers, with_super: bool) -> bool {
        let Some(waiting) = self.shortcuts.as_mut().filter(|s| s.capture.is_some()) else { return false };
        if is_modifier(key) {
            // The key it is held for is still to come.
            return true;
        }
        if with_super && key != Key::Escape {
            if let Some(c) = &mut waiting.capture {
                c.problem = Some("Keys with Super belong to the desktop.".into());
            }
            return true;
        }
        let Some(mut c) = waiting.capture.take().filter(|_| key != Key::Escape) else { return true };
        let keys = KeyCombo::of(key, m);
        let mut ask = None;
        let looked_up = c.bind.is_none().then_some(keys);
        if let Some(t) = &c.bind {
            let slot = Slot { keys, on: t.on };
            c.problem = allowed(slot, &t.command).err();
            if c.problem.is_none() {
                let mine = |b: &&Binding| !b.runs(&t.command, &t.params) && Some(b.keys) != t.old;
                let users: Vec<_> = self.keymap().in_the_way(slot).filter(mine).map(|b| (b.keys, self.describe(b))).collect();
                let call = t.call(slot);
                if users.is_empty() {
                    self.dispatch(&call).ok();
                } else {
                    let text = users.iter().map(|(k, u)| format!("{k} runs {u} now.")).collect::<Vec<_>>().join(" ");
                    ask = Some(Question { text, yes: "Replace", then: call.with("replace", true) });
                }
            }
        }
        if let Some(s) = &mut self.shortcuts {
            if looked_up.is_some() {
                (s.key, s.category) = (looked_up, ALL.into());
                s.filter.clear();
            }
            if c.problem.is_some() {
                s.capture = Some(c);
            } else if ask.is_some() {
                s.ask = ask;
            }
        }
        true
    }

    /// The commands that have to give up keys for `keys.reset` of one command, in words.
    fn keys_in_the_way(&self, call: &CommandCall) -> Option<String> {
        let command = call.params.get("command").and_then(Value::as_str)?;
        let params = call.params.get("params").and_then(Value::as_object).cloned().unwrap_or_default();
        let classic = Keymap::default();
        let own = classic.of(command, &params);
        let taken = own.iter().flat_map(|b| self.keymap().in_the_way(b.keys)).filter(|b| !b.runs(command, &params));
        let text: Vec<_> = taken.map(|b| format!("{} runs {} now.", b.keys, self.describe(b))).collect();
        (!text.is_empty()).then(|| text.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_and_every_key_has_a_line() {
        let shell = Shell::default();
        let all = lines(&shell, &Keymap::default());
        for s in shell.registry().iter() {
            assert!(all.iter().any(|l| l.command == s.id), "{} is missing", s.id);
        }
        for b in shell.keymap().bindings() {
            assert_eq!(all.iter().filter(|l| b.runs(&l.command, &l.params)).count(), 1, "{}", b.keys);
        }
        let mut keys: Vec<_> = all.iter().map(|l| key_of(&l.command, &l.params)).collect();
        keys.sort();
        let count = keys.len();
        keys.dedup();
        assert_eq!(keys.len(), count, "one id per line");
        for l in &all {
            assert!(l.category == OTHER || MENUS.iter().any(|m| m.id == l.category), "{}", l.category);
        }
    }

    #[test]
    fn entries_read_well() {
        let shell = Shell::default();
        let name = |c: &str, p: serde_json::Value| title(&shell, c, p.as_object().unwrap());
        assert_eq!(name("view.frame_all", serde_json::json!({"all_panes": true})), "Frame All: all panes");
        assert_eq!(name("window.options", serde_json::json!({"command": "edit.duplicate_special"})), "Duplicate Special Options");
        assert_eq!(name("file.export_obj", serde_json::json!({})), "Export: OBJ");
        let all = lines(&shell, &Keymap::default());
        for (i, l) in all.iter().enumerate() {
            let twin = all[..i].iter().find(|o| o.title == l.title);
            assert!(twin.is_none(), "{} and {} are both called {}", l.command, twin.unwrap().command, l.title);
        }
        assert_eq!(name("tool.handle_size", serde_json::json!({"factor": 1.0 / 1.2})), "Manipulator Size: 0.83");
    }
}
