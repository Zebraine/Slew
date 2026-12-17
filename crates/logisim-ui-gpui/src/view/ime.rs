//! Terminal history belongs to simulation. Only the current UTF-16
//! composition is editable, and preedit never sends a simulation action.
use super::CanvasView;
use gpui::{
    Bounds, Context, EntityInputHandler, Pixels, Point, UTF16Selection, Window, point, px, size,
};
use std::ops::Range;

#[derive(Default)]
pub(super) struct Composition {
    pub text: Vec<u16>,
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
}

impl<const ART: bool> EntityInputHandler for CanvasView<ART> {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        String::from_utf16(self.ime.text.get(r)?).ok()
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.ime.selection.clone(),
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.ime.text.is_empty()).then_some(0..self.ime.text.len())
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.ime = Composition::default();
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        s: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.accepts_text_input(w, cx) && self.ime.replace(r, s, None) {
            let committed = String::from_utf16_lossy(&self.ime.text);
            self.ime = Composition::default();
            self.model.update(cx, |m, cx| {
                m.text(&committed);
                cx.notify()
            });
        }
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        s: &str,
        sel: Option<Range<usize>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.accepts_text_input(w, cx) && self.ime.replace(r, s, sel) {
            cx.notify()
        }
    }
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        b: Bounds<Pixels>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let editor = &self.model.read(cx).editor;
        let id = editor.simulation.keyboard_focus?;
        let p = self
            .viewport()
            .screen(editor.session.circuit.component(id)?.position);
        Some(Bounds::new(point(px(p.x), px(p.y)), size(px(1.), px(16.))).intersect(&b))
    }
    fn accepts_text_input(&self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let m = self.model.read(cx);
        !ART && self.focus.is_focused(w)
            && !m.disabled()
            && m.editor.simulation.keyboard_focus.is_some()
    }
    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod tests;
