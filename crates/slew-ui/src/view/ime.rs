//! Terminal history belongs to simulation. Only the current UTF-16
//! composition is editable, and preedit never sends a simulation action.
use super::CanvasView;
use gpui::{
    Bounds, Context, EntityInputHandler, Pixels, Point, UTF16Selection, Window, point, px, size,
};
use std::ops::Range;

use slew_app::input::{accepts_text_input, caret_bounds};
use slew_editor::{RectF, Vec2F};
impl<const ART: bool> EntityInputHandler for CanvasView<ART> {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        self.ime.text_for_range(r)
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.ime.selection(),
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.ime.marked_text_range()
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.ime.unmark();
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        s: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.accepts_text_input(w, cx)
            && let Some(committed) = self.ime.commit(r, s)
        {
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
        let bounds = RectF::from_min_size(
            crate::input::logical(b.origin),
            Vec2F::new(b.size.width.into(), b.size.height.into()),
        );
        let r = caret_bounds(self.model.read(cx), self.viewport(), bounds)?;
        Some(Bounds::new(
            point(px(r.min.x), px(r.min.y)),
            size(px(r.width()), px(r.height())),
        ))
    }
    fn accepts_text_input(&self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        accepts_text_input::<ART>(self.model.read(cx), self.focus.is_focused(w))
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
