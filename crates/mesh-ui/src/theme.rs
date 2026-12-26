//! Colours and spacing, in one place. A quiet dark theme with one warm accent.

use egui::{Color32, Context, CornerRadius, Shadow, Stroke, Visuals};

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// The one accent: what is selected, active or being changed.
pub(crate) const ACCENT: Color32 = rgb(250, 170, 64);
pub(crate) const ACCENT_FILL: Color32 = rgb(116, 78, 30);
pub(crate) const ERROR: Color32 = rgb(240, 118, 106);
pub(crate) const PANE_BORDER: Color32 = rgb(24, 26, 28);
/// Panels and bars.
pub(crate) const PANEL: Color32 = rgb(46, 49, 53);
/// Bars that carry a title or tabs.
pub(crate) const BAR: Color32 = rgb(39, 42, 45);
const WINDOW: Color32 = rgb(52, 55, 60);
const FIELD: Color32 = rgb(29, 31, 34);
const LINE: Color32 = rgb(68, 72, 78);
const TEXT: Color32 = rgb(205, 208, 212);
const TEXT_STRONG: Color32 = rgb(240, 242, 244);
/// Still legible on [`PANEL`]: labels and hints, not only decoration.
const TEXT_WEAK: Color32 = rgb(150, 155, 162);
/// Red, green and blue of the X, Y and Z axes, as in the panes.
pub(crate) const AXES: [Color32; 3] = [rgb(224, 104, 104), rgb(134, 196, 104), rgb(110, 154, 236)];

pub(crate) fn apply(ctx: &Context) {
    let mut v = Visuals::dark();
    v.panel_fill = PANEL;
    v.window_fill = WINDOW;
    v.window_stroke = Stroke::new(1.0, LINE);
    v.extreme_bg_color = FIELD;
    v.faint_bg_color = rgb(51, 54, 59);
    v.weak_text_color = Some(TEXT_WEAK);
    v.selection.bg_fill = ACCENT_FILL;
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.hyperlink_color = ACCENT;
    v.warn_fg_color = ACCENT;
    v.error_fg_color = ERROR;
    let round = CornerRadius::same(3);
    v.window_corner_radius = CornerRadius::same(5);
    v.menu_corner_radius = CornerRadius::same(4);
    let shadow = Shadow { offset: [0, 4], blur: 12, spread: 0, color: Color32::from_black_alpha(110) };
    v.window_shadow = shadow;
    v.popup_shadow = shadow;
    let w = &mut v.widgets;
    w.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    for (s, fill, line, text) in [
        (&mut w.inactive, rgb(63, 67, 73), rgb(76, 81, 88), TEXT),
        (&mut w.hovered, rgb(78, 83, 90), rgb(104, 110, 118), TEXT_STRONG),
        (&mut w.active, rgb(92, 98, 106), ACCENT, TEXT_STRONG),
        (&mut w.open, rgb(72, 77, 84), LINE, TEXT_STRONG),
    ] {
        s.bg_fill = fill;
        s.weak_bg_fill = fill;
        s.bg_stroke = Stroke::new(1.0, line);
        s.fg_stroke = Stroke::new(1.0, text);
        s.expansion = 0.0;
        s.corner_radius = round;
    }
    w.noninteractive.corner_radius = round;
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals_of(egui::Theme::Dark, v);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(6.0, 4.0);
        s.interaction.tooltip_delay = 0.5;
        // Nothing fades or slides: a control is where it is, at once.
        s.animation_time = 0.0;
    });
}
