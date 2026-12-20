//! Terminal history belongs to simulation. Only the current UTF-16
//! composition is editable, and preedit never sends a simulation action.
use crate::WorkspaceState;
use slew_editor::{RectF, Vec2F, drawing::Viewport};
use std::ops::Range;
#[derive(Default)]
pub struct Composition {
    text: Vec<u16>,
    selection: Range<usize>,
}
impl Composition {
    pub fn replace(
        &mut self,
        range: Option<Range<usize>>,
        s: &str,
        selection: Option<Range<usize>>,
    ) -> bool {
        let span = range.unwrap_or(0..self.text.len());
        if self.text.get(span.clone()).is_none() {
            return false;
        }
        let mut units = self.text.clone();
        let n = s.encode_utf16().count();
        units.splice(span.clone(), s.encode_utf16());
        if String::from_utf16(&units).is_err() {
            return false;
        }
        self.text = units;
        let selected = selection.unwrap_or(n..n);
        let end = selected.end.min(n);
        self.selection = span.start + selected.start.min(end)..span.start + end;
        true
    }

    pub fn text_for_range(&self, r: Range<usize>) -> Option<String> {
        String::from_utf16(self.text.get(r)?).ok()
    }
    pub fn marked_text_range(&self) -> Option<Range<usize>> {
        (!self.text.is_empty()).then_some(0..self.text.len())
    }
    pub fn selection(&self) -> Range<usize> {
        self.selection.clone()
    }
    pub fn unmark(&mut self) {
        *self = Self::default()
    }
    pub fn commit(&mut self, range: Option<Range<usize>>, s: &str) -> Option<String> {
        if !self.replace(range, s, None) {
            return None;
        }
        let text = String::from_utf16(&self.text).ok()?;
        self.unmark();
        Some(text)
    }
}

pub fn accepts_text_input<const ART: bool>(m: &WorkspaceState, focused: bool) -> bool {
    !ART && focused && !m.disabled() && m.editor.simulation.text_target().is_some()
}

pub fn caret_bounds(m: &WorkspaceState, viewport: Viewport, bounds: RectF) -> Option<RectF> {
    let id = m.editor.simulation.text_target()?;
    let p = viewport.screen(m.editor.session.circuit.component(id)?.position);
    Some(RectF::from_min_size(p, Vec2F::new(1., 16.)).intersect(bounds))
}
#[cfg(test)]
mod tests;
