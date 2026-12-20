use super::*;
use std::ops::Range;
pub(super) fn hover(
    cell: ControlDiv,
    owner: gpui::WeakEntity<GpuiWorkspace>,
    r: usize,
    c: usize,
) -> ControlDiv {
    cell.on_hover(move |inside, _, cx| {
        let _ = owner.update(cx, |v, cx| {
            let h = &mut v.panels.grid.hover;
            if *inside {
                *h = Some((r, c))
            } else if *h == Some((r, c)) {
                *h = None
            } else {
                return;
            }
            cx.notify()
        });
    })
}
pub(super) fn plane(row: Div, owner: gpui::WeakEntity<GpuiWorkspace>, index: usize) -> Div {
    row.on_scroll(move |e, _, cx| {
        let d = e.delta.pixel_delta(gpui::px(30.));
        let x = if e.modifiers.shift && d.x == gpui::px(0.) {
            d.y
        } else {
            d.x
        };
        if x != gpui::px(0.) {
            let _ = owner.update(cx, |v, cx| {
                v.panels.grid.shift(index, x < gpui::px(0.));
                cx.notify()
            });
            cx.stop_propagation()
        }
    })
}
impl Ui<'_> {
    pub(super) fn grid_scroll(
        &self,
        i: usize,
        caption: &str,
        all: Range<usize>,
        shown: Range<usize>,
    ) -> Div {
        row()
            .gap(self.skin.gap())
            .child(label(caption))
            .when(all != shown, |v| {
                v.child(self.btn("‹", shown.start > all.start, Event::Shift(i, false)))
                    .child(format!(
                        "{}–{} / {}",
                        shown.start - all.start + 1,
                        shown.end - all.start,
                        all.len()
                    ))
                    .child(self.btn("›", shown.end < all.end, Event::Shift(i, true)))
            })
    }
    pub(super) fn apply_hint(&self) -> Div {
        keycap(
            self.skin,
            if cfg!(target_os = "macos") {
                "⌘ Enter"
            } else {
                "Ctrl Enter"
            }
            .into(),
        )
    }
}
