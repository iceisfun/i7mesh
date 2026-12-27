use crate::commands::SHELL_COMMANDS;
use crate::dialogs::Dialog;
use crate::hotbox::Hotbox;
use crate::input::Down;
use crate::menu_bar::{Palette, ShelfDrag};
use crate::option_box::OptionBox;
use crate::outliner::Outliner;
use crate::preferences::Preferences;
use crate::prefs::{Prefs, Snaps};
use crate::radial::ContextList;
use crate::recovery::Recovery;
use crate::scrub::Scrub;
use crate::settings_commands::SETTINGS_COMMANDS;
use crate::shortcuts::Shortcuts;
use crate::updates::UPDATE_COMMANDS;
use crate::viewport::{Gesture, HoverKey, PaneRenderer};
use crate::widgets::FieldEdit;
use crate::{Keymap, Layout, PaneId, Shelves, Tool, Workspace, prefs, widgets};
use egui::{CentralPanel, Panel, Ui};
use egui_wgpu::RenderState;
use mesh_ops::Diagnostic;
use mesh_scene::{Availability, CommandCall, CommandError, CommandOutcome, Engine, Registry, Scope, SelectionItem, Targets};
use mesh_store::Profile;
use mesh_view::{DisplaySettings, GridSettings};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

/// What only the host can do.
#[derive(Clone, Debug, PartialEq)]
pub enum AppRequest {
    /// Unsaved changes have been dealt with.
    Quit,
    /// The same, and then start again: another version is in the place of this program.
    Restart,
    /// Show a page in the browser.
    OpenUrl(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StatusLevel {
    #[default]
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub level: StatusLevel,
    pub message: String,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Panels {
    pub outliner: bool,
    pub channels: bool,
    pub shelf: bool,
    pub toolbox: bool,
}

impl Default for Panels {
    fn default() -> Self {
        Panels { outliner: true, channels: true, shelf: true, toolbox: true }
    }
}

/// The arrangement as it is kept between runs. Cameras belong to what was on screen and are left out.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct SavedWorkspace {
    layout: Layout,
    #[serde(default)]
    shares: Vec<f32>,
    active: PaneId,
    #[serde(default)]
    maximized: Option<PaneId>,
    #[serde(default)]
    panels: Panels,
    /// Pane and how it draws.
    #[serde(default, deserialize_with = "read_display")]
    display: Vec<(PaneId, DisplaySettings)>,
    /// Torn-off menus and their places.
    #[serde(default)]
    palettes: Vec<(String, Option<[f32; 2]>)>,
}

/// Before the axis lines had a switch of their own, that of the grid hid them as well. A pane saved
/// then looks as it did.
fn read_display<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<(PaneId, DisplaySettings)>, D::Error> {
    let saved = Vec::<(PaneId, Map<String, Value>)>::deserialize(d)?;
    let read = |(id, mut of): (PaneId, Map<String, Value>)| {
        if let Some(grid) = of.get("show_grid").cloned() {
            of.entry("show_axis_lines").or_insert(grid);
        }
        serde_json::from_value(Value::Object(of)).map(|d| (id, d)).map_err(serde::de::Error::custom)
    };
    saved.into_iter().map(read).collect()
}

fn shell_commands() -> impl Iterator<Item = &'static crate::commands::ShellCommand> {
    SHELL_COMMANDS.iter().chain(SETTINGS_COMMANDS).chain(UPDATE_COMMANDS)
}

/// The whole interface and the document behind it.
pub struct Shell {
    pub(crate) engine: Engine,
    registry: Registry,
    keymap: Keymap,
    pub(crate) workspace: Workspace,
    pub(crate) grid: GridSettings,
    pub(crate) prefs: Prefs,
    /// Snapping that was switched on.
    pub(crate) latched: Snaps,
    /// Snapping keys that are down.
    pub(crate) held: Snaps,
    pub(crate) tool: Tool,
    pub(crate) last_tool: Tool,
    pub(crate) panels: Panels,
    pub(crate) shelves: Shelves,
    pub(crate) option_boxes: Vec<OptionBox>,
    pub(crate) tear_offs: Vec<Palette>,
    pub(crate) outliner: Outliner,
    pub(crate) hotbox: Option<Hotbox>,
    pub(crate) context: Option<ContextList>,
    pub(crate) shortcuts: Option<Shortcuts>,
    pub(crate) preferences: Option<Preferences>,
    pub(crate) scrub: Option<Scrub>,
    pub(crate) shelf_drag: Option<ShelfDrag>,
    pub(crate) shelf_rect: Option<egui::Rect>,
    pub(crate) dialog: Option<Dialog>,
    pub(crate) hover: Option<SelectionItem>,
    pub(crate) hover_key: Option<HoverKey>,
    /// The last click in a pane that found a component.
    pub(crate) last_click: Option<crate::extend::Click>,
    /// Where a double click with Shift or Ctrl starts from.
    pub(crate) anchor: Option<crate::extend::Anchor>,
    /// What the last double click was on. A third click right after it does nothing.
    pub(crate) doubled: Option<SelectionItem>,
    /// A menu or list was open when this frame began.
    pub(crate) menu_was_open: bool,
    pub(crate) gesture: Option<Gesture>,
    /// Pane under the pointer.
    pub(crate) hovered_pane: Option<PaneId>,
    /// A text field had the keyboard at the end of the last frame.
    pub(crate) typing: bool,
    /// Keys that are down and mean something when tapped or held.
    pub(crate) down: Vec<Down>,
    /// What the last click on a button edited: a double click takes it back.
    pub(crate) button_edit: Option<crate::buttons::ButtonEdit>,
    /// Which mesh a command would change, for the panes.
    pub(crate) order: crate::order::Order,
    pub(crate) recovery: Recovery,
    /// `None` never uses the network.
    pub(crate) updater: Option<mesh_update::Updater>,
    pub(crate) results: crate::work::Results,
    /// What was found out about live booleans after the last command had ended.
    pub(crate) late: Vec<Diagnostic>,
    /// The commands used last, newest first.
    pub(crate) used: VecDeque<CommandCall>,
    /// Commands dispatched so far.
    pub(crate) ran: u64,
    /// The field being typed into. See [`Shell::finish_typing`].
    pub(crate) field_edit: Option<FieldEdit>,
    status: Status,
    pub(crate) help: String,
    pub(crate) file: Option<PathBuf>,
    /// The state of the file when it was last read or written here.
    pub(crate) on_disk: Option<crate::commands::Stamp>,
    /// The files opened last, newest first. The menu lists no more than the person prefers.
    pub(crate) recent: Vec<PathBuf>,
    requests: Vec<AppRequest>,
    renderer: Option<PaneRenderer>,
    /// From the last frame, for drawing outside of one.
    pub(crate) gpu: Option<RenderState>,
    pub(crate) pixels_per_point: f32,
    /// Theme, accent and tooltip delay in force.
    themed: Option<(crate::prefs::ThemeKind, egui::Color32, f64)>,
    /// The size of the window in points at a scale of 1.
    window_size: egui::Vec2,
    pub(crate) frame: u64,
}

impl Default for Shell {
    fn default() -> Self {
        let engine = Engine::default();
        let specs = engine.specs().copied().chain(shell_commands().map(|c| c.spec));
        let registry = Registry::new(specs).unwrap_or_else(|e| {
            debug_assert!(false, "{e}");
            Registry::default()
        });
        Shell {
            engine,
            registry,
            keymap: Keymap::default(),
            workspace: Workspace::default(),
            grid: GridSettings::default(),
            prefs: Prefs::default(),
            latched: Snaps::default(),
            held: Snaps::default(),
            tool: Tool::Select,
            last_tool: Tool::Select,
            panels: Panels::default(),
            shelves: Shelves::default(),
            option_boxes: Vec::new(),
            outliner: Outliner::default(),
            hotbox: None,
            context: None,
            shortcuts: None,
            preferences: None,
            scrub: None,
            shelf_drag: None,
            shelf_rect: None,
            tear_offs: Vec::new(),
            dialog: None,
            hover: None,
            hover_key: None,
            last_click: None,
            anchor: None,
            doubled: None,
            menu_was_open: false,
            gesture: None,
            hovered_pane: None,
            typing: false,
            down: Vec::new(),
            button_edit: None,
            order: crate::order::Order::default(),
            recovery: Recovery::default(),
            updater: None,
            results: VecDeque::new(),
            late: Vec::new(),
            used: VecDeque::new(),
            ran: 0,
            field_edit: None,
            status: Status { level: StatusLevel::Info, message: "Ready".into() },
            help: String::new(),
            file: None,
            on_disk: None,
            recent: Vec::new(),
            requests: Vec::new(),
            renderer: None,
            gpu: None,
            pixels_per_point: 1.0,
            themed: None,
            window_size: egui::vec2(1600.0, 1000.0),
            frame: 0,
        }
    }
}

impl Shell {
    pub fn engine(&self) -> &Engine {
        &self.engine
    }
    /// For sessions and option storage. Commands go through [`Shell::dispatch`].
    pub fn engine_mut(&mut self) -> &mut Engine {
        &mut self.engine
    }
    /// Document and shell commands.
    pub fn registry(&self) -> &Registry {
        &self.registry
    }
    pub fn keymap(&self) -> &Keymap {
        &self.keymap
    }
    pub(crate) fn keymap_mut(&mut self) -> &mut Keymap {
        &mut self.keymap
    }
    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }
    pub fn status(&self) -> &Status {
        &self.status
    }
    pub fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    pub fn title(&self) -> String {
        let name = self.file.as_ref().and_then(|f| f.file_name()).map_or("Untitled".into(), |n| n.to_string_lossy());
        format!("{}{name} - i7mesh", if self.engine.is_dirty() { "*" } else { "" })
    }

    // Commands.

    /// Runs any command and reports the result in the status line. Everything the user or a script
    /// does to the document goes through here or through an `Engine` session. What takes long is computed while the
    /// interface goes on; the outcome is `pending` then, and [`Shell::poll_work`] reports the end.
    ///
    /// A value that is still being typed is applied first, to what it was typed for: the command may
    /// change the selection, or be the click that ends the typing.
    pub fn dispatch(&mut self, call: &CommandCall) -> Result<CommandOutcome, CommandError> {
        self.late.clear();
        let typed = self.finish_typing();
        let r = self.execute(call);
        self.report(&r.clone().map_err(|e| self.in_words(&call.command, e)));
        if let (Ok(_), Err(e)) = (&r, typed) {
            // Otherwise nobody would learn that the value was refused.
            self.report(&Err(e));
        }
        self.ran += 1;
        if r.is_ok() && self.registry.get(&call.command).is_some_and(|s| s.repeatable || s.id.starts_with("create.")) {
            self.note_use(call);
        }
        r
    }

    fn execute(&mut self, call: &CommandCall) -> Result<CommandOutcome, CommandError> {
        let spec = *self.registry.get(&call.command).ok_or_else(|| CommandError::Unknown(call.command.clone()))?;
        if spec.scope == Scope::Document {
            return self.engine.start(call);
        }
        if let Some(why) = (spec.support)().reason().or(self.value_support(&call.command, &call.params).reason()) {
            return Err(CommandError::Unavailable(why.to_owned()));
        }
        if let Some(why) = self.update_reason(spec.id) {
            return Err(CommandError::Unavailable(why));
        }
        let cmd = shell_commands().find(|c| c.spec.id == spec.id).ok_or_else(|| CommandError::Unknown(call.command.clone()))?;
        if let Some(why) = spec.needs.missing(self.engine.selection(), self.engine.document()) {
            return Err(CommandError::NeedsSelection(why));
        }
        let params = self.engine.resolve(&spec, call)?;
        (cmd.run)(self, &params)
    }

    /// An error of a command as the interface words it: with the labels of the parameters.
    pub(crate) fn in_words(&self, command: &str, e: CommandError) -> CommandError {
        e.in_words(self.registry.get(command).into_iter().flat_map(|s| s.params))
    }

    /// Applies what is being typed into a field of the channel box or the outliner. The error is
    /// already in the words of the interface.
    pub fn finish_typing(&mut self) -> Result<(), CommandError> {
        self.field_edit.take().map_or(Ok(()), |e| self.apply_typed(e))
    }

    /// The field as in [`widgets::commit_field`]; `call` makes the command for a text.
    pub(crate) fn value_field(
        &mut self,
        ui: &mut Ui,
        id: &str,
        label: &str,
        current: &str,
        width: f32,
        call: impl FnOnce(String) -> CommandCall,
    ) {
        let before = self.field_edit.as_ref().is_some_and(|e| e.id == id);
        let done = widgets::commit_field(ui, &mut self.field_edit, id, label, current, width, call);
        if let Some(e) = self.field_edit.as_mut().filter(|e| !before && e.id == id) {
            e.objects = self.engine.selection().objects().to_vec();
        }
        if let Some(e) = done {
            // Another field may have the keyboard already; its text waits.
            let next = self.field_edit.take();
            self.apply_typed(e).ok();
            self.field_edit = next;
        }
    }

    fn apply_typed(&mut self, e: FieldEdit) -> Result<(), CommandError> {
        if self.outliner.is_renaming(self.engine.document(), &e.id) {
            self.outliner.end_rename();
        }
        if e.text == e.original {
            return Ok(());
        }
        let mut call = e.call;
        if call.targets.is_none() && self.engine.selection().objects() != e.objects {
            call.targets = Some(Targets::nodes(e.objects));
        }
        self.dispatch(&call).map(drop).map_err(|e| self.in_words(&call.command, e))
    }

    /// The result of a command with its notes, warnings first.
    pub(crate) fn report(&mut self, r: &Result<CommandOutcome, CommandError>) {
        self.status = match r {
            Ok(o) => {
                let (bad, good): (Vec<_>, Vec<_>) = o.notes.iter().partition(|n| n.warning);
                let level = if bad.is_empty() { StatusLevel::Info } else { StatusLevel::Warning };
                let notes = bad.into_iter().chain(good).map(|n| n.message.as_str());
                Status { level, message: std::iter::once(o.message.as_str()).chain(notes).collect::<Vec<_>>().join(". ") }
            }
            Err(e) => Status { level: StatusLevel::Error, message: e.to_string() },
        };
    }

    pub fn warn(&mut self, message: impl Into<String>) {
        self.status = Status { level: StatusLevel::Warning, message: message.into() };
    }

    /// Says something in a window that has to be closed.
    pub fn notice(&mut self, heading: &'static str, text: impl Into<String>) {
        self.dialog = Some(Dialog::Notice { heading, text: text.into() });
    }

    /// The file to begin with when none is named, if that is what the person prefers.
    pub fn file_to_reopen(&self) -> Option<PathBuf> {
        self.recent.first().filter(|f| self.prefs.open_last && f.is_file()).cloned()
    }

    /// Whether a command can run now with these parameters, and why not.
    pub fn availability(&self, command: &str, params: &Map<String, Value>) -> Availability {
        let Some(spec) = self.registry.get(command) else {
            return Availability::disabled(format!("There is no command '{command}'"));
        };
        if spec.scope == Scope::Document {
            return self.engine.availability(command);
        }
        let of = Availability::of(spec, self.engine.document(), self.engine.selection());
        if !of.enabled {
            return of;
        }
        let why = self.value_support(command, params).reason().map(str::to_owned).or_else(|| self.update_reason(command));
        why.map_or(of, Availability::disabled)
    }

    pub(crate) fn request(&mut self, r: AppRequest) {
        self.requests.push(r);
    }
    /// Requests since the last call.
    pub fn take_requests(&mut self) -> Vec<AppRequest> {
        std::mem::take(&mut self.requests)
    }

    // Profile.

    /// What to keep between runs.
    pub fn profile(&self) -> Profile {
        let mut p = Profile { options: self.engine.options.clone(), recent_files: self.recent.clone(), ..Profile::default() };
        for (name, v) in [
            ("keymap", Ok(self.keymap.changes())),
            ("shelves", serde_json::to_value(&self.shelves)),
            ("workspace", serde_json::to_value(self.saved_workspace())),
        ] {
            p.sections.extend(v.ok().map(|v| (name.to_owned(), v)));
        }
        p
    }

    /// Sections that cannot be read are left at their defaults and named in the result.
    pub fn apply_profile(&mut self, p: Profile) -> Vec<String> {
        let mut bad = Vec::new();
        self.engine.options = p.options;
        let known: Vec<_> = self.registry.iter().copied().collect();
        for s in known {
            let wrong = self.engine.options.drop_invalid(s.id, s.params);
            bad.extend(wrong.into_iter().map(|e| format!("options of {}: {e}", s.id)));
        }
        self.recent = p.recent_files;
        self.adopt_options(&mut bad);
        let read = |name: &str| p.sections.get(name).cloned();
        if let Some(v) = read("keymap") {
            match Keymap::from_changes(&v) {
                Ok((k, wrong)) => {
                    self.keymap = k;
                    bad.extend(wrong.into_iter().map(|e| format!("keymap: {e}")));
                }
                Err(e) => bad.push(format!("keymap: {e}")),
            }
        }
        if let Some(v) = read("shelves") {
            serde_json::from_value(v).map(|s| self.shelves = s).unwrap_or_else(|e| bad.push(format!("shelves: {e}")));
            self.shelves.active = self.shelves.active.min(self.shelves.shelves.len().saturating_sub(1));
        }
        if let Some(v) = read("workspace") {
            serde_json::from_value(v).map(|w| self.restore_workspace(w)).unwrap_or_else(|e| bad.push(format!("workspace: {e}")));
        }
        bad
    }

    /// Grid and preferences live in the saved options of their commands.
    fn adopt_options(&mut self, bad: &mut Vec<String>) {
        for id in ["display.grid", prefs::COMMAND] {
            if self.engine.options.get(id).is_none() {
                continue;
            }
            // Values that are each allowed may still not go together, or not be a colour.
            while let Err(e) = self.execute(&CommandCall::new(id)) {
                bad.push(format!("options of {id}: {e}"));
                let mut left = self.engine.options.get(id).cloned().unwrap_or_default();
                let named = matches!(&e, CommandError::BadParameter { name, .. } if left.remove(name).is_some());
                if named {
                    self.engine.options.put(id, left);
                } else {
                    self.engine.options.reset(id);
                    break;
                }
            }
        }
        // Settings are read before a file is, so this is the empty scene of the start.
        if self.file.is_none() && !self.engine.is_dirty() {
            let doc = self.new_document();
            self.engine.load_document(doc, false);
        }
    }

    /// Puts the grid on screen as its saved options say.
    pub(crate) fn apply_grid_options(&mut self) {
        let visible = self.grid.visible;
        self.execute(&CommandCall::new("display.grid")).ok();
        self.grid.visible = visible;
    }

    /// An empty scene in the preferred unit.
    pub(crate) fn new_document(&self) -> mesh_scene::Document {
        let mut doc = mesh_scene::Document::new();
        doc.display_unit = self.prefs.new_scene_unit;
        doc
    }

    pub(crate) fn set_prefs(&mut self, new: Prefs) {
        self.prefs = new;
        // The options always say what is in force, and only what is not as it came. Those of a newer
        // version are not ours to drop.
        let mut kept = self.engine.options.get(prefs::COMMAND).cloned().unwrap_or_default();
        kept.retain(|name, _| prefs::PARAMS.iter().all(|p| p.name != name));
        kept.extend(new.changed().0);
        self.engine.options.put(prefs::COMMAND, kept);
    }

    fn saved_workspace(&self) -> SavedWorkspace {
        let w = &self.workspace;
        SavedWorkspace {
            layout: w.layout,
            shares: w.shares(),
            active: w.active,
            maximized: w.maximized,
            panels: self.panels,
            display: w.panes().iter().map(|p| (p.id, p.display)).collect(),
            palettes: self.tear_offs.iter().map(|p| (p.menu.to_owned(), p.at.map(Into::into))).collect(),
        }
    }

    fn restore_workspace(&mut self, s: SavedWorkspace) {
        self.workspace.active = s.active;
        self.workspace.set_layout(s.layout);
        self.workspace.set_shares(&s.shares);
        self.workspace.maximized = s.maximized;
        self.panels = s.panels;
        for (id, display) in s.display {
            self.workspace.pane_mut(id).display = display;
        }
        self.tear_offs.clear();
        for (name, at) in s.palettes {
            // Menus of another version are left out; a place off the screen is moved back by egui.
            if let Some(menu) = crate::menus::find(&name).filter(|m| !self.is_torn_off(m.id)) {
                let at = at.map(egui::Pos2::from).filter(|p| p.is_finite());
                self.tear_offs.push(Palette { menu: menu.id, at });
            }
        }
    }

    /// The largest scale that leaves the window enough points to be worked in.
    pub(crate) fn largest_scale(&self) -> f64 {
        let s = self.window_size / egui::vec2(640.0, 400.0);
        f64::from(s.min_elem()).clamp(1.0, 3.0)
    }

    /// The scale of the interface: as preferred, unless the window is too small for it.
    pub(crate) fn effective_scale(&self) -> f64 {
        self.prefs.ui_scale.min(self.largest_scale())
    }

    // Frame.

    /// Draws the interface and handles the input of one frame. `gpu` must be the same every time.
    pub fn ui(&mut self, ui: &mut Ui, gpu: &RenderState) {
        let ctx = ui.ctx().clone();
        let look = (self.prefs.theme, self.prefs.accent, self.prefs.tooltip_delay);
        if self.themed.replace(look) != Some(look) {
            crate::theme::apply(&ctx, look.0, look.1, look.2 as f32);
            // The keys for it are in the key map.
            ctx.options_mut(|o| o.zoom_with_keyboard = false);
        }
        let clicks = self.prefs.double_click_time;
        if ctx.options(|o| o.input_options.max_double_click_delay) != clicks {
            ctx.options_mut(|o| o.input_options.max_double_click_delay = clicks);
        }
        self.window_size = ctx.content_rect().size() * ctx.zoom_factor();
        let scale = self.effective_scale() as f32;
        if ctx.zoom_factor() != scale {
            ctx.set_zoom_factor(scale);
        }
        self.gpu.get_or_insert_with(|| gpu.clone());
        self.pixels_per_point = ctx.pixels_per_point();
        self.frame += 1;
        self.help = widgets::help(&ctx).unwrap_or_default();
        widgets::begin(&ctx);
        self.begin_order();
        self.menu_was_open = egui::Popup::is_any_open(&ctx) || self.context.is_some();
        self.poll_updates(&ctx);
        self.poll_work(&ctx);
        crate::input::handle(self, &ctx);

        crate::menu_bar::show(self, ui);
        crate::status_bar::show_top(self, ui);
        self.shelf_rect = None;
        if self.panels.shelf {
            Panel::top("shelf").show(ui, |ui| crate::shelf::show(self, ui));
        }
        crate::status_bar::show_bottom(self, ui);
        if self.panels.toolbox {
            Panel::left("toolbox")
                .resizable(false)
                .exact_size(crate::toolbox::WIDTH)
                .show(ui, |ui| crate::toolbox::show(self, ui));
        }
        if self.panels.outliner {
            Panel::left("outliner").default_size(200.0).min_size(120.0).show(ui, |ui| crate::outliner::show(self, ui));
        }
        if self.panels.channels {
            Panel::right("channels")
                .default_size(crate::channel_box::WIDTH)
                .min_size(crate::channel_box::WIDTH)
                .show(ui, |ui| crate::channel_box::show(self, ui));
        }
        let mut renderer = self.renderer.take().unwrap_or_else(|| PaneRenderer::new(gpu));
        CentralPanel::no_frame().show(ui, |ui| crate::viewport::show_panes(self, &mut renderer, ui, gpu));
        self.renderer = Some(renderer);

        crate::menu_bar::show_tear_offs(self, &ctx);
        crate::option_box::show(self, &ctx);
        crate::shortcuts::show(self, &ctx);
        crate::preferences::show(self, &ctx);
        crate::hotbox::show(self, &ctx);
        crate::radial::show_context_list(self, &ctx);
        crate::menu_bar::drag_to_shelf(self, &ctx);
        crate::dialogs::show(self, &ctx);
        if self.field_edit.as_ref().is_some_and(|e| e.pass != ctx.cumulative_pass_nr()) {
            // The field is gone, so nothing else would end the typing.
            self.finish_typing().ok();
        }
        self.end_order(&ctx);
        self.typing = ctx.text_edit_focused();
        self.keep_recovery_copy(&ctx);
    }
}
