//! Install workbench tokens in each independent UI context.
use super::{Accent, Density, Metrics, Palette, ThemeMode, color};
use egui::{Color32, Context, Id};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AccentColors {
    pub base: Color32,
    pub hover: Color32,
    pub soft: Color32,
    pub selected: Color32,
}

pub(crate) trait AccentUi {
    fn colors(self, mode: ThemeMode) -> AccentColors;
}
impl AccentUi for Accent {
    fn colors(self, mode: ThemeMode) -> AccentColors {
        let c = self.tones(mode);
        AccentColors {
            base: color(c.base),
            hover: color(c.hover),
            soft: color(c.soft),
            selected: color(c.selected),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Chrome {
    mode: ThemeMode,
    density: Density,
    accent: Accent,
}

fn id() -> Id {
    Id::unique("workbench.chrome")
}

pub(crate) fn apply_chrome(ctx: &Context, mode: ThemeMode, density: Density, accent: Accent) {
    let chrome = Chrome {
        mode,
        density,
        accent,
    };
    let changed = ctx.data_mut(|d| {
        if d.get_temp::<Chrome>(id()) == Some(chrome) {
            return false;
        }
        d.insert_temp(id(), chrome);
        true
    });
    if changed {
        ctx.set_theme(match mode {
            ThemeMode::Light => egui::Theme::Light,
            ThemeMode::Dark => egui::Theme::Dark,
        });
        ctx.global_style_mut(|s| {
            super::style_chrome(
                s,
                density.metrics(),
                accent.colors(mode),
                Palette::for_mode(mode),
            )
        });
        ctx.request_repaint();
    }
}

fn current(ctx: &Context) -> Chrome {
    ctx.data(|d| d.get_temp(id())).unwrap_or_default()
}

pub(crate) fn colors(ctx: &Context) -> AccentColors {
    let chrome = current(ctx);
    chrome.accent.colors(chrome.mode)
}
pub(crate) fn palette(ctx: &Context) -> &'static super::Palette {
    Palette::for_mode(current(ctx).mode)
}

pub(crate) fn metrics(ctx: &Context) -> Metrics {
    current(ctx).density.metrics()
}

pub(crate) fn accent(ctx: &Context) -> Accent {
    current(ctx).accent
}
