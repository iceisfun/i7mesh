//! Colours and spacing, in one place: quiet greys with one accent. Preferences choose the theme and the
//! accent; everything that paints asks [`of`] for the colours in force.

use crate::prefs::ThemeKind;
use egui::{Color32, Context, CornerRadius, Id, Shadow, Stroke, Visuals};

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Colors {
    /// The one accent: what is selected, active or being changed.
    pub accent: Color32,
    pub accent_fill: Color32,
    pub error: Color32,
    pub pane_border: Color32,
    /// Panels and bars.
    pub panel: Color32,
    /// Bars that carry a title or tabs.
    pub bar: Color32,
    pub window: Color32,
    pub field: Color32,
    pub line: Color32,
    pub text: Color32,
    pub text_strong: Color32,
    /// Still legible on `panel`: labels and hints, not only decoration.
    pub text_weak: Color32,
    /// Red, green and blue of the X, Y and Z axes, as in the panes.
    pub axes: [Color32; 3],
    /// Faces of buttons: at rest, hovered, pressed, open; with the line around them.
    buttons: [(Color32, Color32); 4],
    stripe: Color32,
}

impl Colors {
    pub fn new(theme: ThemeKind, accent: Color32) -> Self {
        let axes = [rgb(224, 104, 104), rgb(134, 196, 104), rgb(110, 154, 236)];
        match theme {
            ThemeKind::Dark => Colors {
                accent,
                accent_fill: accent.lerp_to_gamma(Color32::BLACK, 0.54),
                error: rgb(240, 118, 106),
                pane_border: rgb(24, 26, 28),
                panel: rgb(46, 49, 53),
                bar: rgb(39, 42, 45),
                window: rgb(52, 55, 60),
                field: rgb(29, 31, 34),
                line: rgb(68, 72, 78),
                text: rgb(205, 208, 212),
                text_strong: rgb(240, 242, 244),
                text_weak: rgb(150, 155, 162),
                axes,
                buttons: [
                    (rgb(63, 67, 73), rgb(76, 81, 88)),
                    (rgb(78, 83, 90), rgb(104, 110, 118)),
                    (rgb(92, 98, 106), accent),
                    (rgb(72, 77, 84), rgb(68, 72, 78)),
                ],
                stripe: rgb(51, 54, 59),
            },
            ThemeKind::Light => {
                // Dark enough to be read as text on the light panels.
                let mut ink = accent;
                while luminance(ink) > 0.16 {
                    ink = ink.lerp_to_gamma(Color32::BLACK, 0.08);
                }
                Colors {
                    accent: ink,
                    accent_fill: accent.lerp_to_gamma(Color32::WHITE, 0.6),
                    error: rgb(176, 32, 24),
                    pane_border: rgb(150, 154, 160),
                    panel: rgb(222, 224, 227),
                    bar: rgb(207, 210, 214),
                    window: rgb(234, 235, 237),
                    field: rgb(252, 252, 253),
                    line: rgb(168, 172, 178),
                    text: rgb(40, 43, 47),
                    text_strong: rgb(8, 9, 10),
                    text_weak: rgb(90, 95, 102),
                    axes: axes.map(|c| c.lerp_to_gamma(Color32::BLACK, 0.25)),
                    buttons: [
                        (rgb(202, 205, 210), rgb(178, 182, 188)),
                        (rgb(188, 192, 198), rgb(140, 145, 152)),
                        (rgb(172, 177, 184), ink),
                        (rgb(192, 196, 202), rgb(150, 155, 162)),
                    ],
                    stripe: rgb(225, 227, 230),
                }
            }
            ThemeKind::HighContrast => Colors {
                accent,
                accent_fill: accent.lerp_to_gamma(Color32::BLACK, 0.7),
                error: rgb(255, 140, 128),
                pane_border: rgb(255, 255, 255),
                panel: Color32::BLACK,
                bar: Color32::BLACK,
                window: rgb(10, 10, 10),
                field: Color32::BLACK,
                line: rgb(170, 170, 170),
                text: Color32::WHITE,
                text_strong: Color32::WHITE,
                text_weak: rgb(215, 215, 215),
                axes: axes.map(|c| c.lerp_to_gamma(Color32::WHITE, 0.2)),
                buttons: [
                    (rgb(30, 30, 30), rgb(170, 170, 170)),
                    (rgb(62, 62, 62), Color32::WHITE),
                    (rgb(90, 90, 90), accent),
                    (rgb(50, 50, 50), Color32::WHITE),
                ],
                stripe: rgb(28, 28, 28),
            },
        }
    }
}

/// Relative luminance as in the web's contrast rules.
fn luminance(c: Color32) -> f32 {
    let l = |v: u8| egui::ecolor::linear_f32_from_gamma_u8(v);
    0.2126 * l(c.r()) + 0.7152 * l(c.g()) + 0.0722 * l(c.b())
}

fn key() -> Id {
    Id::unique("i7mesh colors")
}

/// The colours in force.
pub(crate) fn of(ctx: &Context) -> Colors {
    ctx.data(|d| d.get_temp(key())).unwrap_or_else(|| Colors::new(ThemeKind::Dark, crate::prefs::Prefs::default().accent))
}

pub(crate) fn apply(ctx: &Context, theme: ThemeKind, accent: Color32, tooltip_delay: f32) {
    let c = Colors::new(theme, accent);
    ctx.data_mut(|d| d.insert_temp(key(), c));
    let light = theme == ThemeKind::Light;
    let mut v = if light { Visuals::light() } else { Visuals::dark() };
    v.panel_fill = c.panel;
    v.window_fill = c.window;
    v.window_stroke = Stroke::new(1.0, c.line);
    v.extreme_bg_color = c.field;
    v.faint_bg_color = c.stripe;
    v.weak_text_color = Some(c.text_weak);
    v.selection.bg_fill = c.accent_fill;
    v.selection.stroke = Stroke::new(1.0, c.accent);
    v.hyperlink_color = c.accent;
    v.warn_fg_color = c.accent;
    v.error_fg_color = c.error;
    let round = CornerRadius::same(3);
    v.window_corner_radius = CornerRadius::same(5);
    v.menu_corner_radius = CornerRadius::same(4);
    let shadow = Shadow { offset: [0, 4], blur: 12, spread: 0, color: Color32::from_black_alpha(if light { 60 } else { 110 }) };
    v.window_shadow = shadow;
    v.popup_shadow = shadow;
    let w = &mut v.widgets;
    w.noninteractive.bg_stroke = Stroke::new(1.0, c.line);
    w.noninteractive.fg_stroke = Stroke::new(1.0, c.text);
    let texts = [c.text, c.text_strong, c.text_strong, c.text_strong];
    let states = [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open];
    for ((s, (fill, line)), text) in states.into_iter().zip(c.buttons).zip(texts) {
        s.bg_fill = fill;
        s.weak_bg_fill = fill;
        s.bg_stroke = Stroke::new(1.0, line);
        s.fg_stroke = Stroke::new(1.0, text);
        s.expansion = 0.0;
        s.corner_radius = round;
    }
    w.noninteractive.corner_radius = round;
    let base = if light { egui::Theme::Light } else { egui::Theme::Dark };
    ctx.set_theme(base);
    ctx.set_visuals_of(base, v);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(6.0, 4.0);
        s.interaction.tooltip_delay = tooltip_delay;
        // Nothing fades or slides: a control is where it is, at once.
        s.animation_time = 0.0;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1 is none, 21 is black on white.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
        a.max(b) / a.min(b)
    }

    #[test]
    fn text_can_be_read_in_every_theme() {
        let accents = [rgb(250, 170, 64), rgb(80, 160, 255), rgb(120, 220, 120)];
        for theme in [ThemeKind::Dark, ThemeKind::Light, ThemeKind::HighContrast] {
            for accent in accents {
                let c = Colors::new(theme, accent);
                for ground in [c.panel, c.bar, c.window, c.buttons[0].0] {
                    assert!(contrast(c.text, ground) > 6.0, "{theme:?} text on {ground:?}: {}", contrast(c.text, ground));
                    for weak in [c.text_weak, c.error, c.accent] {
                        assert!(contrast(weak, ground) > 3.0, "{theme:?} {weak:?} on {ground:?}: {}", contrast(weak, ground));
                    }
                }
                assert!(contrast(c.accent, c.accent_fill) > 2.5, "{theme:?} {accent:?}: {}", contrast(c.accent, c.accent_fill));
            }
        }
        let c = Colors::new(ThemeKind::HighContrast, accents[0]);
        assert!(contrast(c.text, c.panel) > 20.0);
    }
}
