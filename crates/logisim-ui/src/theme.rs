//! Shared desktop chrome. Document artwork supplies its own colors and fonts.
use egui::{Color32, Context, FontId, Response, Stroke, StrokeKind, TextStyle, Ui, vec2};

mod chrome;
pub(crate) use chrome::{AccentUi, apply_chrome, colors, metrics, palette};
pub(crate) use logisim_editor::theme::{ANIMATION_SECONDS, Metrics};
pub use logisim_editor::theme::{Accent, Density, SignalPalette, ThemeMode};
mod signal;
pub(crate) use signal::{SignalPaletteUi, active_palette, signal, signal_text};

fn color(c: logisim_editor::Rgba8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)
}

#[cfg(test)]
fn rgb(hex: u32) -> Color32 {
    color(logisim_editor::theme::rgb(hex))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Palette {
    pub mode: ThemeMode,
    pub canvas: Color32,
    pub surface: Color32,
    pub chrome: Color32,
    pub sunken: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub danger: Color32,
}

impl Palette {
    fn new(mode: ThemeMode) -> Self {
        let p = mode.palette();
        Self {
            mode,
            canvas: color(p.canvas),
            surface: color(p.surface),
            chrome: color(p.chrome),
            sunken: color(p.sunken),
            border: color(p.border),
            border_strong: color(p.border_strong),
            ink: color(p.ink),
            muted: color(p.muted),
            faint: color(p.faint),
            success: color(p.success),
            warning: color(p.warning),
            danger: color(p.danger),
        }
    }

    pub(crate) fn for_mode(mode: ThemeMode) -> &'static Self {
        use std::sync::LazyLock;
        static LIGHT: LazyLock<Palette> = LazyLock::new(|| Palette::new(ThemeMode::Light));
        static DARK: LazyLock<Palette> = LazyLock::new(|| Palette::new(ThemeMode::Dark));
        match mode {
            ThemeMode::Light => &LIGHT,
            ThemeMode::Dark => &DARK,
        }
    }
    pub(crate) fn grid(&self) -> Color32 {
        color(self.mode.palette().grid())
    }
    pub(crate) fn button_shadow(&self) -> Color32 {
        color(self.mode.palette().button_shadow())
    }
    pub(crate) fn component_ink(&self, rgb: [u8; 3], alpha: u8) -> Color32 {
        color(self.mode.palette().component_ink(rgb, alpha))
    }
}

fn contrast(a: Color32, b: Color32) -> f32 {
    let luminance = |c| {
        let rgb = egui::Rgba::from(c);
        0.2126 * rgb.r() + 0.7152 * rgb.g() + 0.0722 * rgb.b()
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// A one-device-pixel edge, independent of camera zoom and UI scale.
#[derive(Clone, Copy)]
pub(crate) struct ArtworkContrast {
    canvas: Color32,
    pub edge: Stroke,
}

impl ArtworkContrast {
    pub fn new(paint: &Palette, pixels_per_point: f32, enabled: bool) -> Option<Self> {
        (enabled && paint.mode == ThemeMode::Dark).then(|| Self {
            canvas: paint.canvas,
            edge: Stroke::new(
                pixels_per_point.recip(),
                paint.border_strong.lerp_to_gamma(paint.ink, 0.16),
            ),
        })
    }

    pub fn low_contrast(self, color: Color32) -> bool {
        contrast(color, self.canvas) < 3.0
    }
}

/// Install the default workbench style before opening a workspace or host dialog.
pub fn configure(ctx: &Context) {
    crate::fonts::install_serif(ctx);
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
    apply_chrome(ctx, ThemeMode::Light, Density::default(), Accent::default());
}

fn style_chrome(style: &mut egui::Style, m: Metrics, colors: chrome::AccentColors, p: &Palette) {
    style.text_styles.extend([
        (TextStyle::Body, FontId::proportional(13.0)),
        (TextStyle::Button, FontId::proportional(13.0)),
        (TextStyle::Small, FontId::proportional(12.0)),
        (TextStyle::Heading, FontId::proportional(16.0)),
        (TextStyle::Monospace, FontId::monospace(12.0)),
    ]);
    style.spacing.window_margin = 16.into();
    style.spacing.menu_margin = 4.into();
    style.spacing.scroll.bar_width = 6.0;
    style.animation_time = ANIMATION_SECONDS;
    let v = &mut style.visuals;
    v.panel_fill = p.chrome;
    v.window_fill = p.surface;
    v.window_stroke = Stroke::new(1.0, p.border_strong);
    v.window_corner_radius = 8.into();
    v.menu_corner_radius = 8.into();
    v.window_highlight_topmost = false;
    v.faint_bg_color = p.sunken;
    v.extreme_bg_color = p.surface;
    v.text_edit_bg_color = Some(p.surface);
    if p.mode == ThemeMode::Dark {
        v.code_bg_color = p.sunken;
        v.text_cursor.stroke.color = colors.base;
        v.ime_composition.active_underline_stroke.color = colors.base;
        v.ime_composition.inactive_underline_stroke.color = p.muted;
    }
    v.weak_text_color = Some(p.muted);
    v.warn_fg_color = p.warning;
    v.error_fg_color = p.danger;
    v.disabled_alpha = 0.64;
    style.spacing.item_spacing = vec2(4., f32::from(m.gap));
    style.spacing.button_padding = vec2(f32::from(m.card_margin), f32::from(m.gap));
    style.spacing.interact_size.y = m.control;
    v.hyperlink_color = colors.base;
    v.selection.bg_fill = colors.selected;
    // egui also uses this stroke for text on selected tabs and list items.
    v.selection.stroke = Stroke::new(2.0, colors.hover);
    for (widget, fill, border, ink) in [
        (&mut v.widgets.noninteractive, p.chrome, p.border, p.ink),
        (&mut v.widgets.inactive, p.surface, p.border_strong, p.ink),
        (
            &mut v.widgets.hovered,
            colors.soft,
            p.border_strong,
            colors.hover,
        ),
        (
            &mut v.widgets.open,
            colors.selected,
            colors.base,
            colors.hover,
        ),
        (&mut v.widgets.active, colors.selected, colors.base, p.ink),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.bg_stroke = Stroke::new(1.0, border);
        widget.fg_stroke = Stroke::new(1.5, ink);
        widget.corner_radius = 4.into();
        widget.expansion = 0.0;
    }
    v.widgets.active.bg_stroke.width = 2.0;
}

pub(crate) fn focus_ring(ui: &Ui, response: &Response) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect,
            4,
            Stroke::new(2.0, colors(ui.ctx()).base),
            StrokeKind::Inside,
        );
    }
}

pub(crate) fn section(ui: &mut Ui, label: &str) -> Response {
    ui.label(
        egui::RichText::new(label.to_uppercase())
            .size(12.0)
            .extra_letter_spacing(0.4)
            .strong()
            .color(palette(ui.ctx()).muted),
    )
}

pub(crate) fn chip(ui: &mut Ui, label: &str) -> Response {
    egui::Frame::NONE
        .fill(palette(ui.ctx()).sunken)
        .corner_radius(4)
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(label)
                    .size(12.0)
                    .color(palette(ui.ctx()).muted),
            )
        })
        .response
}

pub(crate) fn card<R>(ui: &mut Ui, label: &str, body: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::NONE
        .fill(palette(ui.ctx()).surface)
        .stroke(Stroke::new(1.0, palette(ui.ctx()).border))
        .corner_radius(6)
        .inner_margin(metrics(ui.ctx()).card_margin)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            section(ui, label);
            ui.add_space(2.0);
            body(ui)
        })
        .inner
}

#[cfg(test)]
mod tests;
