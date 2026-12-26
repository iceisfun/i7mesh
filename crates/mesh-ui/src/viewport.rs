//! Model panes: drawing, camera navigation, picking and manipulator drags.
//!
//! A [`Gesture`] starts at a press inside a pane and keeps that pane until the button goes up, no
//! matter where the pointer travels. It ends exactly once: release finishes, Escape cancels.

use crate::extend::Click;
use crate::prefs::CameraDrag;
use crate::radial::Mark;
use crate::tools::{drag_call, drag_text};
use crate::{Pane, PaneId, Shell, Tool, widgets};
use egui::emath::GuiRounding as _;
use egui::{Color32, Context, Modifiers, PointerButton, Pos2, Rect, Sense, Stroke, TextureId, Ui, UiBuilder, Vec2};
use egui_tiles::{Behavior, Container, SimplificationOptions, TileId, Tiles, UiResponse};
use egui_wgpu::RenderState;
use mesh_core::{DMat3, DVec2};
use mesh_scene::{CommandCall, SelectMode, SelectOp, SelectionItem, SessionKind};
use mesh_view::{
    Camera, DisplaySettings, Drag, Feature, FrameInput, Gizmo, GizmoDelta, GizmoKind, GridSettings, OverlayPrim, Palette,
    PickFilter, RenderStats, SnapHit, SnapKind, SnapSettings, View, ViewTarget, ViewportRenderer, pick_at, pick_rect, snap_at,
    support, wgpu,
};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

const HEADER: f32 = 22.0;
/// Less travel than this between press and release is a click.
const CLICK_TRAVEL: f32 = 4.0;

pub(crate) struct Gesture {
    pub pane: PaneId,
    button: PointerButton,
    start: Pos2,
    last: Pos2,
    /// Farthest distance from the start.
    travel: f32,
    modifiers: Modifiers,
    kind: GestureKind,
}

enum GestureKind {
    Tumble {
        before: Camera,
    },
    Track {
        before: Camera,
    },
    Dolly {
        before: Camera,
    },
    /// A click selects one thing, a drag a region.
    Select,
    Manipulate {
        drag: Box<Drag>,
        shown: Gizmo,
        /// The drag moves the pivot, not the selection.
        pivot: bool,
        /// The point the drag snapped to.
        snapped: Option<SnapHit>,
    },
    /// The right button: a marking menu.
    Mark(Mark),
}

/// What the hover highlight depends on. It is found again whenever this changes, so that it never
/// shows what a click would not pick.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct HoverKey {
    pane: PaneId,
    at: Pos2,
    revision: u64,
    view: View,
    display: DisplaySettings,
}

/// The wgpu side of the panes.
pub(crate) struct PaneRenderer {
    renderer: ViewportRenderer,
    panes: HashMap<PaneId, Drawn>,
}

struct Drawn {
    target: ViewTarget,
    texture: TextureId,
    /// What the texture shows.
    key: Option<Key>,
    stats: RenderStats,
}

#[derive(Clone, PartialEq)]
struct Key {
    revision: u64,
    view: View,
    display: DisplaySettings,
    grid: GridSettings,
    hover: Option<SelectionItem>,
    target: Option<mesh_core::NodeId>,
    overlay: Vec<OverlayPrim>,
    palette: Palette,
}

impl PaneRenderer {
    pub fn new(gpu: &RenderState) -> Self {
        PaneRenderer { renderer: ViewportRenderer::new(&gpu.device), panes: HashMap::new() }
    }

    /// Draws the pane into its texture unless nothing changed.
    fn draw(&mut self, shell: &Shell, gpu: &RenderState, id: PaneId, key: Key) -> (TextureId, RenderStats) {
        let pixels = key.view.size * key.view.pixels_per_point;
        let size = [pixels.x.round() as u32, pixels.y.round() as u32];
        let make = || ViewTarget::new(&gpu.device, size);
        let drawn = self.panes.entry(id).or_insert_with(|| {
            let target = make();
            let texture = gpu.renderer.write().register_native_texture(&gpu.device, target.view(), wgpu::FilterMode::Nearest);
            Drawn { target, texture, key: None, stats: RenderStats::default() }
        });
        if drawn.target.size() != size && drawn.key.as_ref().is_none_or(|k| *k != key) {
            drawn.target = make();
            gpu.renderer.write().update_egui_texture_from_wgpu_texture(
                &gpu.device,
                drawn.target.view(),
                wgpu::FilterMode::Nearest,
                drawn.texture,
            );
        }
        if drawn.key.as_ref() != Some(&key) {
            let input = FrameInput {
                document: shell.engine().document(),
                selection: &shell.drawn_selection(),
                view: &key.view,
                display: &key.display,
                grid: &key.grid,
                palette: &key.palette,
                hover: key.hover,
                overlay: &key.overlay,
            };
            drawn.stats = self.renderer.render(&gpu.device, &gpu.queue, &drawn.target, &input);
            drawn.key = Some(key);
        }
        (drawn.texture, drawn.stats)
    }
}

impl Shell {
    /// The pane as an image, without selection, handles and hover.
    pub(crate) fn capture(&mut self, id: PaneId, scale: u32, grid: bool) -> Result<image::RgbaImage, String> {
        let gpu = self.gpu.clone().ok_or("Nothing has been drawn yet")?;
        let max = gpu.device.limits().max_texture_dimension_2d;
        // A pane that is not shown has no size of its own.
        let size = self.workspace.pane(id).rect.map_or(Vec2::new(800.0, 600.0), |r| r.size());
        let pane = self.workspace.pane(id);
        let view = View::new(pane.camera, dvec(size), f64::from(self.pixels_per_point) * f64::from(scale));
        let pixels = (view.size * view.pixels_per_point).round();
        if pixels.max_element() > f64::from(max) {
            return Err(format!("The image would be larger than {max} pixels; choose a smaller size factor"));
        }
        let target = ViewTarget::new(&gpu.device, [pixels.x as u32, pixels.y as u32]);
        let display = DisplaySettings {
            show_grid: grid && pane.display.show_grid,
            show_axis_lines: grid && pane.display.show_axis_lines,
            ..pane.display
        };
        let input = FrameInput {
            document: &self.engine().committed().doc,
            selection: &mesh_scene::Selection::default(),
            view: &view,
            display: &display,
            grid: &self.grid,
            palette: &self.prefs.palette(),
            hover: None,
            overlay: &[],
        };
        // Its own renderer: the shared one may be drawing right now.
        ViewportRenderer::new(&gpu.device).render(&gpu.device, &gpu.queue, &target, &input);
        let data = mesh_view::read_rgba(&gpu.device, &gpu.queue, target.texture()).map_err(|e| e.to_string())?;
        let [w, h] = target.size();
        image::RgbaImage::from_raw(w, h, data).ok_or_else(|| "The image has an unexpected size".to_owned())
    }
}

struct Panes<'a> {
    shell: &'a mut Shell,
    renderer: &'a mut PaneRenderer,
    gpu: &'a RenderState,
}

impl Behavior<PaneId> for Panes<'_> {
    fn pane_ui(&mut self, ui: &mut Ui, _: TileId, pane: &mut PaneId) -> UiResponse {
        show_pane(self.shell, self.renderer, ui, self.gpu, *pane);
        UiResponse::None
    }
    fn tab_title_for_pane(&mut self, pane: &PaneId) -> egui::WidgetText {
        pane.id().into()
    }
    fn gap_width(&self, _: &egui::Style) -> f32 {
        4.0
    }
    fn simplification_options(&self) -> SimplificationOptions {
        SimplificationOptions { all_panes_must_have_tabs: false, ..SimplificationOptions::OFF }
    }
}

pub(crate) fn show_panes(shell: &mut Shell, renderer: &mut PaneRenderer, ui: &mut Ui, gpu: &RenderState) {
    for p in shell.workspace.panes_mut() {
        p.rect = None;
    }
    shell.hovered_pane = None;
    ui.painter().rect_filled(ui.max_rect(), 0.0, crate::theme::of(ui.ctx()).pane_border);
    if let Some(pane) = shell.workspace.maximized {
        show_pane(shell, renderer, ui, gpu, pane);
    } else {
        let mut tree = std::mem::replace(&mut shell.workspace.tree, egui_tiles::Tree::empty(egui::Id::unique("panes")));
        tree.ui(&mut Panes { shell, renderer, gpu }, ui);
        shell.workspace.tree = tree;
        mark_dividers(shell, ui.ctx(), ui.layer_id());
    }
    if shell.hovered_pane.is_none() && shell.gesture.is_none() {
        shell.clear_hover();
    }
}

/// Registers the gaps between panes, so that they can be found and dragged.
fn mark_dividers(shell: &Shell, ctx: &Context, layer: egui::LayerId) {
    let tiles: &Tiles<PaneId> = &shell.workspace.tree.tiles;
    let mut n = 0;
    let mut visit = vec![shell.workspace.tree.root()];
    while let Some(id) = visit.pop() {
        let Some(id) = id else { continue };
        let Some(egui_tiles::Tile::Container(Container::Linear(l))) = tiles.get(id) else { continue };
        for pair in l.children.windows(2) {
            if let (Some(a), Some(b)) = (tiles.rect(pair[0]), tiles.rect(pair[1])) {
                let gap = if l.dir == egui_tiles::LinearDir::Horizontal {
                    Rect::from_min_max(a.right_top(), b.left_bottom())
                } else {
                    Rect::from_min_max(a.left_bottom(), b.right_top())
                };
                widgets::mark(ctx, layer, format!("divider.{n}"), "Pane divider", "handle", gap, Value::Null);
                n += 1;
            }
        }
        visit.extend(l.children.iter().map(|c| Some(*c)));
    }
}

fn dvec(p: Vec2) -> DVec2 {
    DVec2::new(p.x.into(), p.y.into())
}

impl Pane {
    /// `None` while the pane is not shown.
    pub fn view(&self, pixels_per_point: f32) -> Option<View> {
        Some(View::new(self.camera, dvec(self.rect?.size()), pixels_per_point.into()))
    }
}

fn show_pane(shell: &mut Shell, renderer: &mut PaneRenderer, ui: &mut Ui, gpu: &RenderState, id: PaneId) {
    let ctx = ui.ctx().clone();
    let full = ui.max_rect().round_to_pixels(ctx.pixels_per_point());
    let (header, body) = full.split_top_bottom_at_y(full.top() + HEADER);
    ui.painter().rect_filled(header, 0.0, ui.visuals().panel_fill);
    let mut bar = ui.new_child(UiBuilder::new().max_rect(header.shrink2(egui::vec2(6.0, 1.0))).id_salt(("header", id)));
    egui::MenuBar::new().ui(&mut bar, |ui| {
        let extra = Map::from_iter([("pane".to_owned(), json!(id.id()))]);
        let prefix = format!("pane.{}.", id.id());
        for menu in crate::menus::PANE_MENUS {
            let r = ui.menu_button(menu.label, |ui| crate::menu_bar::entries(shell, ui, menu, &prefix, &extra));
            widgets::Tag::tag(r.response, format!("{prefix}menu.{}", menu.id), menu.label, "menu");
        }
        ui.weak(shell.workspace.pane(id).camera.preset.label());
    });
    if body.width() < 1.0 || body.height() < 1.0 {
        return;
    }
    shell.workspace.pane_mut(id).rect = Some(body);
    let response = ui.interact(body, ui.scope_id().with(("body", id)), Sense::click_and_drag());
    widgets::mark(
        &ctx,
        ui.layer_id(),
        format!("pane.{}", id.id()),
        shell.workspace.pane(id).camera.preset.label(),
        "pane",
        body,
        Value::Null,
    );
    if response.contains_pointer() {
        shell.hovered_pane = Some(id);
    }
    interact(shell, &ctx, id, body, response.contains_pointer());

    let Some(view) = shell.workspace.pane(id).view(ctx.pixels_per_point()) else { return };
    let mut overlay = Vec::new();
    if let Some(gizmo) = shell.gizmo() {
        let captured = shell.gesture.as_ref().and_then(|g| match &g.kind {
            GestureKind::Manipulate { drag, shown, .. } => Some((drag.handle, *shown)),
            _ => None,
        });
        let hot = ctx.pointer_latest_pos().filter(|_| shell.hovered_pane == Some(id) && captured.is_none());
        let hot = hot.and_then(|p| gizmo.hit_test(&view, dvec(p - body.min), shell.prefs.handle_reach));
        let shown = captured.map_or(gizmo, |(_, g)| g);
        overlay = shown.geometry(&view, hot, captured.map(|(h, _)| h));
        for h in shown.handles() {
            if let Some(at) = shown.handle_anchor(&view, *h) {
                let at = body.min + egui::vec2(at.x as f32, at.y as f32);
                let rect = Rect::from_center_size(at, Vec2::splat(6.0));
                widgets::mark(
                    &ctx,
                    ui.layer_id(),
                    format!("pane.{}.gizmo.{}", id.id(), h.id()),
                    h.id(),
                    "handle",
                    rect,
                    Value::Null,
                );
            }
        }
    }
    if let Some(Gesture { kind: GestureKind::Manipulate { drag, snapped, .. }, .. }) = &shell.gesture {
        // The guide goes under the handles.
        overlay.splice(0..0, drag.guide(&view));
        overlay.extend(snapped.iter().flat_map(|hit| hit.marker(&view)));
    }
    let pane = shell.workspace.pane(id);
    let key = Key {
        revision: shell.engine().revision(),
        view,
        display: pane.display,
        grid: shell.grid,
        hover: shell.hover,
        target: shell.shown_target(),
        overlay,
        palette: shell.prefs.palette(),
    };
    let (texture, stats) = renderer.draw(shell, gpu, id, key);
    let painter = ui.painter_at(full);
    painter.image(texture, body, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
    if shell.workspace.active == id {
        painter.rect_stroke(full, 0.0, Stroke::new(1.0, crate::theme::of(ui.ctx()).accent), egui::StrokeKind::Inside);
    }
    crate::order::label(shell, ui, id, &view, body);
    if pane.display.show_statistics {
        statistics(shell, ui, body);
    }
    if let Some(text) = left_out(&stats) {
        let at = body.min + egui::vec2(8.0, if pane.display.show_statistics { 56.0 } else { 6.0 });
        painter.text(at, egui::Align2::LEFT_TOP, text, egui::FontId::proportional(11.0), text_color(shell));
    }
    if let Some(Gesture { pane, kind: GestureKind::Select, start, last, travel, .. }) = &shell.gesture
        && *pane == id
        && *travel >= CLICK_TRAVEL
        && support(Feature::RegionPick).is_ready()
    {
        let r = Rect::from_two_pos(*start, *last);
        painter.rect(
            r,
            0.0,
            crate::theme::of(ui.ctx()).accent.gamma_multiply(0.12),
            Stroke::new(1.0, crate::theme::of(ui.ctx()).accent),
            egui::StrokeKind::Inside,
        );
    }
}

/// What the picture does not show although it should, so that nobody takes it for the scene.
fn left_out(stats: &RenderStats) -> Option<String> {
    let objects = |n: usize| if n == 1 { "1 object".to_owned() } else { format!("{n} objects") };
    let mut lines = Vec::new();
    if stats.boxed > 0 {
        lines.push(format!("{} shown as a box: no room on the graphics device", objects(stats.boxed)));
    }
    if stats.unsmoothed > 0 {
        lines.push(format!("{} not shown smooth: too dense, or it cannot be smoothed", objects(stats.unsmoothed)));
    }
    // Two pixels are hardly to be seen.
    if stats.coarse > 2 {
        lines.push("Fine details are left out to keep the display quick".to_owned());
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// Readable on the background of the panes.
fn text_color(shell: &Shell) -> Color32 {
    let [r, g, b] = shell.prefs.palette().background;
    Color32::from_gray(if r + g + b > 1.5 { 30 } else { 210 })
}

fn statistics(shell: &Shell, ui: &Ui, body: Rect) {
    let doc = shell.engine().document();
    let count = |nodes: &mut dyn Iterator<Item = mesh_core::NodeId>| {
        nodes
            .filter_map(|n| doc.mesh_of(n))
            .fold([0; 3], |[v, e, f], m| [v + m.vertices().len(), e + m.edges().len(), f + m.faces().len()])
    };
    let all = count(&mut doc.nodes().map(|n| n.id).filter(|n| doc.is_shown(*n)));
    let selected = count(&mut shell.engine().selection().objects().iter().copied());
    let line = |name: &str, i: usize| format!("{name:<6} {:>8} {:>8}\n", all[i], selected[i]);
    let text = format!("{}{}{}", line("Verts", 0), line("Edges", 1), line("Faces", 2));
    let at = body.min + egui::vec2(8.0, 6.0);
    ui.painter().text(at, egui::Align2::LEFT_TOP, text, egui::FontId::monospace(11.0), text_color(shell));
}

fn interact(shell: &mut Shell, ctx: &Context, id: PaneId, body: Rect, hovered: bool) {
    struct Now {
        pos: Option<Pos2>,
        modifiers: Modifiers,
        pressed: Option<PointerButton>,
        released: Vec<PointerButton>,
        /// Of the primary button: 2 for the second click of a double click.
        clicks: u8,
        time: f64,
        wheel: f32,
    }
    const BUTTONS: [PointerButton; 3] = [PointerButton::Primary, PointerButton::Middle, PointerButton::Secondary];
    let now = ctx.input(|i| Now {
        pos: i.pointer.latest_pos(),
        modifiers: i.modifiers,
        pressed: BUTTONS.into_iter().find(|b| i.pointer.button_pressed(*b)),
        released: BUTTONS.into_iter().filter(|b| i.pointer.button_released(*b)).collect(),
        clicks: match (
            i.pointer.button_double_clicked(PointerButton::Primary),
            i.pointer.button_triple_clicked(PointerButton::Primary),
        ) {
            (_, true) => 3,
            (true, _) => 2,
            _ => 1,
        },
        time: i.time,
        // Raw steps, not egui's smoothed value: zooming must not depend on the frame rate.
        wheel: i
            .events
            .iter()
            .map(|e| match e {
                egui::Event::MouseWheel { unit, delta, .. } => match unit {
                    egui::MouseWheelUnit::Line => delta.y,
                    egui::MouseWheelUnit::Point => delta.y / 40.0,
                    egui::MouseWheelUnit::Page => delta.y * 10.0,
                },
                _ => 0.0,
            })
            .sum(),
    });
    let Some(pos) = now.pos else { return };
    let ppp = ctx.pixels_per_point();
    let local = dvec(pos - body.min);

    if hovered && shell.gesture.is_none() {
        if now.wheel != 0.0 {
            shell.no_tap();
            let prefs = shell.prefs;
            let turn = f64::from(now.wheel) * prefs.zoom_speed * if prefs.wheel_reversed { -1.0 } else { 1.0 };
            let pane = shell.workspace.pane_mut(id);
            if let Some(view) = pane.view(ppp) {
                let before = pane.camera;
                let at = if prefs.zoom_to_pointer { local } else { view.size * 0.5 };
                pane.camera = view.zoomed_at(0.88f64.powf(turn), at);
                pane.remember(before);
            }
        }
        // The click that closes a menu does nothing else.
        let closes_menu = shell.menu_was_open && now.pressed == Some(PointerButton::Primary);
        if let Some(button) = now.pressed.filter(|_| !closes_menu) {
            shell.workspace.active = id;
            // Enter, Space and the arrows belong to the pane again.
            ctx.memory_mut(|m| m.focused().into_iter().for_each(|f| m.surrender_focus(f)));
            let press = ctx.input(|i| i.pointer.press_origin()).unwrap_or(pos);
            let kind = begin(shell, id, ppp, button, now.modifiers, dvec(press - body.min), now.time);
            shell.gesture = kind.map(|kind| Gesture {
                pane: id,
                button,
                start: press,
                last: press,
                travel: 0.0,
                modifiers: now.modifiers,
                kind,
            });
        }
    }
    gesture(shell, ctx, id, body, pos, &now.released, now.clicks, now.time);
    // Last, so that it shows what the gesture left behind.
    match &shell.gesture {
        None if hovered => shell.update_hover(id, ppp, pos, local),
        Some(g) if g.pane == id && !(matches!(g.kind, GestureKind::Select) && g.travel < CLICK_TRAVEL) => shell.clear_hover(),
        _ => {}
    }
}

/// Carries on with the gesture of this pane, and ends it with its button.
#[allow(clippy::too_many_arguments, reason = "the input of one frame")]
fn gesture(
    shell: &mut Shell,
    ctx: &Context,
    id: PaneId,
    body: Rect,
    pos: Pos2,
    released: &[PointerButton],
    clicks: u8,
    time: f64,
) {
    let ppp = ctx.pixels_per_point();
    let Some(mut g) = shell.gesture.take_if(|g| g.pane == id) else { return };
    g.travel = g.travel.max(pos.distance(g.start));
    step(shell, &mut g, body, pos, ppp);
    g.last = pos;
    if let GestureKind::Mark(m) = &g.kind {
        crate::radial::draw(shell, ctx, *m, g.start, pos);
    }
    if released.contains(&g.button) {
        finish(shell, g, body, ppp, time, clicks);
    } else {
        shell.gesture = Some(g);
    }
}

fn begin(
    shell: &mut Shell,
    id: PaneId,
    ppp: f32,
    button: PointerButton,
    m: Modifiers,
    at: DVec2,
    time: f64,
) -> Option<GestureKind> {
    let before = shell.workspace.pane(id).camera;
    if let Some(motion) = shell.prefs.camera_drag(button, m) {
        return Some(match motion {
            CameraDrag::Orbit => GestureKind::Tumble { before },
            CameraDrag::Pan => GestureKind::Track { before },
            CameraDrag::Zoom => GestureKind::Dolly { before },
        });
    }
    let view = shell.workspace.pane(id).view(ppp)?;
    if button == PointerButton::Secondary {
        return Some(GestureKind::Mark(Mark::begin(shell, &view, at, m, time)));
    }
    if button != PointerButton::Primary {
        return None;
    }
    if let Some(gizmo) = shell.gizmo()
        && let Some(handle) = gizmo.hit_test(&view, at, shell.prefs.handle_reach)
    {
        return match gizmo.begin_drag(&view, handle, at) {
            Ok(drag) => Some(GestureKind::Manipulate {
                shown: drag.start,
                drag: Box::new(drag),
                pivot: shell.edits_pivot(),
                snapped: None,
            }),
            Err(e) => {
                shell.warn(e.to_string());
                None
            }
        };
    }
    Some(GestureKind::Select)
}

fn step(shell: &mut Shell, g: &mut Gesture, body: Rect, pos: Pos2, ppp: f32) {
    let delta = dvec(pos - g.last);
    let height = f64::from(body.height());
    let speed = (shell.prefs.orbit_speed, shell.prefs.zoom_speed);
    let snap = shell.prefs.snapping(&shell.grid, shell.snapping_on());
    let pane = shell.workspace.pane_mut(g.pane);
    match &mut g.kind {
        GestureKind::Tumble { .. } => pane.camera.tumble(delta * speed.0),
        GestureKind::Track { .. } => pane.camera.track(delta, height),
        GestureKind::Dolly { .. } => pane.camera.dolly((-(delta.x + delta.y) * 0.006 * speed.1).exp()),
        GestureKind::Select | GestureKind::Mark(_) => {}
        GestureKind::Manipulate { drag, shown, pivot, snapped } => {
            // Until then it can still become a click, which moves nothing.
            if g.travel < CLICK_TRAVEL || pos == g.last {
                return;
            }
            let Some(view) = pane.view(ppp) else { return };
            let at = dvec(pos - body.min);
            // Only moves can land on a point.
            let hit = if matches!(drag.start.kind, GizmoKind::Move) { shell.snap_target(&view, at, *pivot) } else { None };
            let snap = SnapSettings { to_point: hit.map(|h| h.world), ..snap };
            *snapped = hit;
            let delta = match drag.update(&view, at, &snap) {
                Ok(d) => d,
                Err(e) => return shell.warn(e.to_string()),
            };
            *shown = drag.gizmo(&delta);
            let call = match &delta {
                GizmoDelta::Move { delta } if *pivot => {
                    CommandCall::new("modify.set_pivot").with("position", (drag.start.origin + *delta).to_array().to_vec())
                }
                _ => drag_call(&delta),
            };
            let unit = shell.engine().document().display_unit;
            let text = drag_text(drag.handle, &delta, *pivot, unit);
            shell.report(&Ok(mesh_scene::CommandOutcome::unchanged(text)));
            shell.drag_command(call);
        }
    }
}

fn finish(shell: &mut Shell, g: Gesture, body: Rect, ppp: f32, time: f64, clicks: u8) {
    let first = shell.last_click.take().filter(|c| c.began(g.pane, g.start));
    let doubled = shell.doubled.take();
    match g.kind {
        GestureKind::Tumble { before } | GestureKind::Track { before } | GestureKind::Dolly { before } => {
            shell.workspace.pane_mut(g.pane).remember(before);
        }
        GestureKind::Mark(m) => m.release(shell, g.pane, g.start, g.last - g.start, g.travel, time),
        // The handles lie over what is selected. A click on one of them moves nothing, so with Shift or
        // Ctrl it is for what lies below, and a double click always is.
        GestureKind::Manipulate { .. } if g.travel < CLICK_TRAVEL => {
            let changes = g.modifiers.shift || g.modifiers.ctrl || g.modifiers.command;
            click(shell, &g, body, ppp, clicks, first, doubled, changes);
        }
        GestureKind::Manipulate { .. } => shell.end_drag(),
        GestureKind::Select if g.travel < CLICK_TRAVEL => click(shell, &g, body, ppp, clicks, first, doubled, true),
        GestureKind::Select => {
            let Some(view) = shell.workspace.pane(g.pane).view(ppp) else { return };
            let r = Rect::from_two_pos(g.start, g.last);
            let enclosed = shell.prefs.marquee_encloses;
            let items = shell.with_filter(g.pane, |doc, f| {
                pick_rect(&view, doc, &PickFilter { enclosed, ..*f }, dvec(r.min - body.min), dvec(r.max - body.min))
            });
            match items {
                Ok(items) => shell.select(&items, op_of(g.modifiers)),
                Err(e) => shell.warn(e.to_string()),
            }
        }
    }
}

/// A click in a pane. `selects` is off for a plain click on a handle: it picks nothing, but it can be
/// the first of a double click.
#[allow(clippy::too_many_arguments, reason = "the clicks before this one")]
fn click(
    shell: &mut Shell,
    g: &Gesture,
    body: Rect,
    ppp: f32,
    clicks: u8,
    first: Option<Click>,
    doubled: Option<SelectionItem>,
    selects: bool,
) {
    // What the first click found counts, even if the second one, a little beside it, finds something else.
    // A quick click somewhere else before the two makes egui count three. After a double click there is no
    // `first`, so a third click at the same place does not come here.
    if let Some(first) = first.filter(|_| clicks >= 2 && shell.prefs.double_click_extends) {
        shell.doubled = Some(first.item);
        return shell.select_connected(first, g.modifiers);
    }
    let Some(view) = shell.workspace.pane(g.pane).view(ppp) else { return };
    let at = dvec(g.start - body.min);
    let hit = shell.pick(g.pane, &view, at);
    if clicks == 3 && doubled.is_some() && hit == doubled {
        shell.doubled = doubled;
        return;
    }
    let now = hit.and_then(|i| shell.note_click(i, g.pane, g.start));
    shell.last_click = now;
    if !selects || (hit.is_none() && shell.explain_miss(&view, at)) {
        return;
    }
    let op = op_of(g.modifiers);
    shell.select(hit.as_slice(), op);
    if let Some(item) = hit {
        shell.set_anchor(item, now.and_then(|c| c.from).filter(|_| op != SelectOp::Replace));
    }
}

/// Plain replaces, Shift toggles, Ctrl removes, Ctrl+Shift adds.
pub(crate) fn op_of(m: Modifiers) -> SelectOp {
    match (m.ctrl || m.command, m.shift) {
        (false, false) => SelectOp::Replace,
        (false, true) => SelectOp::Toggle,
        (true, false) => SelectOp::Remove,
        (true, true) => SelectOp::Add,
    }
}

impl Shell {
    /// Undoes a gesture in progress. False when there is none.
    pub(crate) fn cancel_gesture(&mut self) -> bool {
        let Some(g) = self.gesture.take() else { return false };
        match g.kind {
            GestureKind::Tumble { before } | GestureKind::Track { before } | GestureKind::Dolly { before } => {
                self.workspace.pane_mut(g.pane).camera = before;
            }
            // Only the session of this drag; the preview of an open option box is not ours.
            GestureKind::Manipulate { .. } if self.engine().session().is_some_and(|s| s.kind() == SessionKind::Drag) => {
                self.engine_mut().cancel_session();
            }
            GestureKind::Select | GestureKind::Mark(_) | GestureKind::Manipulate { .. } => {}
        }
        self.report(&Ok(mesh_scene::CommandOutcome::unchanged("Cancelled")));
        true
    }

    /// Picks what the pane shows: through X-ray surfaces, not on hidden back faces.
    fn with_filter<R>(&self, pane: PaneId, f: impl FnOnce(&mesh_scene::Document, &PickFilter<'_>) -> R) -> R {
        let sel = self.engine().selection();
        // Without an edited object, a component mode can pick from any mesh.
        let within = Some(sel.objects()).filter(|o| sel.mode != SelectMode::Object && !o.is_empty());
        let d = &self.workspace.pane(pane).display;
        let filter = PickFilter {
            within,
            through: d.xray,
            cull_backfaces: d.backface_cull,
            wireframe: d.shading == mesh_view::Shading::Wireframe,
            tolerance: self.prefs.pick_reach,
            ..PickFilter::new(sel.mode)
        };
        f(self.engine().document(), &filter)
    }

    fn update_hover(&mut self, id: PaneId, ppp: f32, pos: Pos2, local: DVec2) {
        if !self.prefs.hover_highlight {
            return self.clear_hover();
        }
        let pane = self.workspace.pane(id);
        let Some(view) = pane.view(ppp) else { return };
        let key = HoverKey { pane: id, at: pos, revision: self.engine().revision(), view, display: pane.display };
        if self.hover_key != Some(key) {
            self.hover = self.pick(id, &view, local);
            self.hover_key = Some(key);
        }
    }

    pub(crate) fn clear_hover(&mut self) {
        self.hover = None;
        self.hover_key = None;
    }

    /// In a component mode a click on an object that is not being edited picks nothing. Says what
    /// to do instead of dropping the picked components. False when the click missed everything.
    fn explain_miss(&mut self, view: &View, at: DVec2) -> bool {
        let sel = self.engine().selection();
        if sel.mode == SelectMode::Object || sel.objects().is_empty() {
            return false;
        }
        let Some(other) = self.object_at(view, at).filter(|n| !self.engine().selection().objects().contains(n)) else {
            return false;
        };
        let name = self.engine().document().node(other).map_or_else(String::new, |n| n.name.clone());
        self.warn(format!("{name} is not being edited; hold the right button on it to pick there"));
        true
    }

    fn pick(&self, pane: PaneId, view: &View, at: DVec2) -> Option<SelectionItem> {
        self.with_filter(pane, |doc, f| pick_at(view, doc, f, at)).first().map(|h| h.item)
    }

    /// The object under a point, whatever the selection mode.
    pub(crate) fn object_at(&self, view: &View, at: DVec2) -> Option<mesh_core::NodeId> {
        pick_at(view, self.engine().document(), &PickFilter::new(SelectMode::Object), at).first().map(|h| h.item.node)
    }

    /// Snapping that is on or held.
    pub(crate) fn snapping_on(&self) -> crate::prefs::Snaps {
        self.latched.or(self.held)
    }

    /// Dragging moves the pivot. Only objects have one.
    pub(crate) fn edits_pivot(&self) -> bool {
        self.snapping_on().pivot && self.engine().selection().mode == SelectMode::Object
    }

    /// The vertex, pivot or edge near the pointer, on what is not being moved. The document from before
    /// the drag counts, so the target stays still.
    fn snap_target(&self, view: &View, at: DVec2, pivot: bool) -> Option<SnapHit> {
        let on = self.snapping_on();
        let state = self.engine().committed();
        // The object stays when its pivot moves, so its own corners are the best targets of all.
        let nothing = mesh_scene::Selection::default();
        let moving = if pivot { &nothing } else { &state.selection };
        let kinds = [(on.vertex, SnapKind::Vertex), (on.edge, SnapKind::Edge)];
        kinds.iter().filter(|(on, _)| *on).find_map(|(_, k)| snap_at(view, &state.doc, *k, moving, at, self.prefs.snap_reach))
    }

    pub(crate) fn select(&mut self, items: &[SelectionItem], op: SelectOp) {
        use mesh_core::ComponentId::{Edge, Face, Vertex};
        let items: Vec<Value> = items
            .iter()
            .map(|i| match i.component {
                None => json!({"nodes": [i.node]}),
                Some(Vertex(v)) => json!({"nodes": [i.node], "vertices": [v]}),
                Some(Edge(e)) => json!({"nodes": [i.node], "edges": [e]}),
                Some(Face(f)) => json!({"nodes": [i.node], "faces": [f]}),
            })
            .collect();
        self.dispatch(&CommandCall::new("select.set").with("items", items).with("op", json!(op))).ok();
    }

    /// The manipulator of the active tool at the selection.
    fn gizmo(&self) -> Option<Gizmo> {
        // Pivot editing brings its own handles, whatever the tool.
        let tool = if self.edits_pivot() { Tool::Move } else { self.tool };
        let kind: GizmoKind = tool.gizmo().filter(|_| tool.support().is_ready())?;
        let (doc, sel) = (self.engine().document(), self.engine().selection());
        if sel.is_empty() {
            return None;
        }
        let origin = sel.world_pivot(doc)?;
        // Scaling happens along the object's own axes.
        let basis = match (kind, sel.active_object()) {
            (GizmoKind::Scale, Some(n)) => {
                let (_, r, _) = doc.world_matrix(n).to_scale_rotation_translation();
                DMat3::from_quat(r)
            }
            _ => DMat3::IDENTITY,
        };
        Some(Gizmo { kind, origin, basis, size: self.prefs.handle_size })
    }
}
