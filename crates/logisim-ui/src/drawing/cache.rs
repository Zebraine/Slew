//! Invalidate the editor geometry cache when backend font metrics change.
use super::*;

#[derive(Default)]
pub(crate) struct CircuitCache {
    pub geometry: logisim_editor::drawing::CircuitCache,
    fonts: Option<egui::FontDefinitions>,
    text_options: Option<egui::epaint::text::TextOptions>,
    discovered_fonts: usize,
}

impl CircuitCache {
    pub(super) fn prepare(&mut self, p: &Painter) {
        let fonts_changed = p.fonts(|f| {
            let changed = self.fonts.as_ref() != Some(f.definitions())
                || self.text_options.as_ref() != Some(f.options())
                || self.discovered_fonts != f.discovered_fonts().len();
            if changed {
                self.fonts = Some(f.definitions().clone());
                self.text_options = Some(*f.options());
                self.discovered_fonts = f.discovered_fonts().len();
            }
            changed
        });
        if fonts_changed {
            self.geometry.invalidate_bounds();
        }
    }
}
#[cfg(test)]
mod tests;
