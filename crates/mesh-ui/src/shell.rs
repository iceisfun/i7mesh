use crate::commands::SHELL_COMMANDS;
use crate::dialogs::Dialog;
use crate::hotbox::Hotbox;
use crate::menu_bar::{Palette, ShelfDrag};
use crate::option_box::OptionBox;
use crate::outliner::Outliner;
use crate::prefs::{Prefs, Snaps};
use crate::radial::ContextList;
use crate::scrub::Scrub;
use crate::shortcuts::Shortcuts;
use crate::viewport::{Gesture, HoverKey, PaneRenderer};
use crate::widgets::FieldEdit;
use crate::{Keymap, Layout, PaneId, Shelves, Tool, Workspace, prefs, widgets};
use egui::{CentralPanel, Panel, Ui};
use egui_wgpu::RenderState;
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
    #[serde(default)]
    display: Vec<(PaneId, DisplaySettings)>,
    /// Torn-off menus and their places.
    #[serde(default)]
    palettes: Vec<(String, Option<[f32; 2]>)>,
}

/// The whole interface and the document behind it.
pub struct Shell {
    engine: Engine,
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
    pub(crate) scrub: Option<Scrub>,
    pub(crate) shelf_drag: Option<ShelfDrag>,
    pub(crate) shelf_rect: Option<egui::Rect>,
    pub(crate) dialog: Option<Dialog>,
    pub(crate) hover: Option<SelectionItem>,
    pub(crate) hover_key: Option<HoverKey>,
    /// The component picked by the last click in a pane, for the double click it may become.
    pub(crate) last_click: Option<SelectionItem>,
    /// A menu or list was open when this frame began.
    pub(crate) menu_was_open: bool,
    pub(crate) gesture: Option<Gesture>,
    /// Pane under the pointer.
    pub(crate) hovered_pane: Option<PaneId>,
    /// A text field had the keyboard at the end of the last frame.
    pub(crate) typing: bool,
    /// Since when Space is held, while nothing else has happened.
    pub(crate) space: Option<f64>,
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
    pub(crate) recent: Vec<PathBuf>,
    requests: Vec<AppRequest>,
    renderer: Option<PaneRenderer>,
    /// From the last frame, for drawing outside of one.
    pub(crate) gpu: Option<RenderState>,
    pub(crate) pixels_per_point: f32,
    themed: bool,
    pub(crate) frame: u64,
}

impl Default for Shell {
    fn default() -> Self {
        let engine = Engine::default();
        let specs = engine.specs().copied().chain(SHELL_COMMANDS.iter().map(|c| c.spec));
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
            scrub: None,
            shelf_drag: None,
            shelf_rect: None,
            tear_offs: Vec::new(),
            dialog: None,
            hover: None,
            hover_key: None,
            last_click: None,
            menu_was_open: false,
            gesture: None,
            hovered_pane: None,
            typing: false,
            space: None,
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
            themed: false,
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
    /// does to the document goes through here or through an `Engine` session.
    ///
    /// A value that is still being typed is applied first, to what it was typed for: the command may
    /// change the selection, or be the click that ends the typing.
    pub fn dispatch(&mut self, call: &CommandCall) -> Result<CommandOutcome, CommandError> {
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
            return self.engine.run(call);
        }
        if let Some(why) = (spec.support)().reason().or(self.value_support(&call.command, &call.params).reason()) {
            return Err(CommandError::Unavailable(why.to_owned()));
        }
        let cmd =
            SHELL_COMMANDS.iter().find(|c| c.spec.id == spec.id).ok_or_else(|| CommandError::Unknown(call.command.clone()))?;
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

    /// Whether a command can run now with these parameters, and why not.
    pub fn availability(&self, command: &str, params: &Map<String, Value>) -> Availability {
        let Some(spec) = self.registry.get(command) else {
            return Availability::disabled(format!("There is no command '{command}'"));
        };
        if spec.scope == Scope::Document {
            return self.engine.availability(command);
        }
        let of = Availability::of(spec, self.engine.document(), self.engine.selection());
        match self.value_support(command, params).reason() {
            Some(why) if of.enabled => Availability::disabled(why),
            _ => of,
        }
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
            ("keymap", serde_json::to_value(&self.keymap)),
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
        self.recent = p.recent_files;
        self.adopt_options();
        let read = |name: &str| p.sections.get(name).cloned();
        if let Some(v) = read("keymap") {
            serde_json::from_value(v).map(|k| self.keymap = k).unwrap_or_else(|e| bad.push(format!("keymap: {e}")));
        }
        if let Some(v) = read("shelves") {
            serde_json::from_value(v).map(|s| self.shelves = s).unwrap_or_else(|e| bad.push(format!("shelves: {e}")));
        }
        if let Some(v) = read("workspace") {
            serde_json::from_value(v).map(|w| self.restore_workspace(w)).unwrap_or_else(|e| bad.push(format!("workspace: {e}")));
        }
        bad
    }

    /// Grid and preferences live in the saved options of their commands.
    fn adopt_options(&mut self) {
        for id in ["display.grid", prefs::COMMAND] {
            if self.engine.options.get(id).is_some() && self.execute(&CommandCall::new(id)).is_err() {
                self.engine.options.reset(id);
            }
        }
    }

    pub(crate) fn set_prefs(&mut self, new: Prefs) {
        self.prefs = new;
        // The options always say what is in force.
        self.engine.options.save(prefs::COMMAND, prefs::PARAMS, &new.params());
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

    // Frame.

    /// Draws the interface and handles the input of one frame. `gpu` must be the same every time.
    pub fn ui(&mut self, ui: &mut Ui, gpu: &RenderState) {
        let ctx = ui.ctx().clone();
        if !self.themed {
            crate::theme::apply(&ctx);
            self.themed = true;
        }
        self.gpu.get_or_insert_with(|| gpu.clone());
        self.pixels_per_point = ctx.pixels_per_point();
        self.frame += 1;
        self.help = widgets::help(&ctx).unwrap_or_default();
        widgets::begin(&ctx);
        self.menu_was_open = egui::Popup::is_any_open(&ctx) || self.context.is_some();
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
        crate::hotbox::show(self, &ctx);
        crate::radial::show_context_list(self, &ctx);
        crate::menu_bar::drag_to_shelf(self, &ctx);
        crate::dialogs::show(self, &ctx);
        if self.field_edit.as_ref().is_some_and(|e| e.pass != ctx.cumulative_pass_nr()) {
            // The field is gone, so nothing else would end the typing.
            self.finish_typing().ok();
        }
        self.typing = ctx.text_edit_focused();
    }
}
