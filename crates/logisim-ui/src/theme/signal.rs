//! Signal ink is resolved per egui context; document artwork keeps its own colors.
use crate::SignalTone;
use egui::{Color32, Context, Id};

use super::{SignalPalette, ThemeMode, color};

pub(crate) trait SignalPaletteUi {
    fn color(self, mode: ThemeMode, tone: SignalTone) -> Color32;
    fn text_color(self, mode: ThemeMode, tone: SignalTone) -> Color32;
    fn apply(self, ctx: &Context);
}
impl SignalPaletteUi for SignalPalette {
    fn color(self, mode: ThemeMode, tone: SignalTone) -> Color32 {
        color(self.ink(mode, tone))
    }
    fn text_color(self, mode: ThemeMode, tone: SignalTone) -> Color32 {
        color(self.text_ink(mode, tone))
    }
    fn apply(self, ctx: &Context) {
        ctx.data_mut(|d| *d.get_temp_mut_or_default::<Self>(palette_id()) = self);
    }
}

fn palette_id() -> Id {
    Id::unique("appearance.signal_palette")
}

pub(crate) fn active_palette(ctx: &Context) -> SignalPalette {
    ctx.data(|d| d.get_temp(palette_id())).unwrap_or_default()
}

pub(crate) fn signal(ctx: &Context, tone: SignalTone) -> Color32 {
    active_palette(ctx).color(super::palette(ctx).mode, tone)
}

pub(crate) fn signal_text(ctx: &Context, tone: SignalTone) -> Color32 {
    active_palette(ctx).text_color(super::palette(ctx).mode, tone)
}
