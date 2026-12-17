//! Slice columns at whole-cell boundaries so header, cursor and row spine
//! stay aligned even when only a few of the 4096 rows are materialized.
use super::*;
use std::cell::Cell;
use std::ops::Range;

#[derive(Default)]
pub(super) struct Grid {
    pub row: usize,
    pub col: usize,
    pub hover: Option<(usize, usize)>,
    pub list: gpui::UniformListScrollHandle,
    first: [Cell<usize>; 2],
    visible: [Cell<usize>; 2],
    planes: [Cell<Range<usize>>; 2],
}
impl Grid {
    pub fn window(&self, i: usize, range: Range<usize>, capacity: usize) -> Range<usize> {
        let count = capacity.max(1).min(range.len());
        let start = self.first[i].get().clamp(range.start, range.end - count);
        self.visible[i].set(count);
        self.first[i].set(start);
        self.planes[i].set(range);
        start..start + count
    }
    pub fn shift(&self, i: usize, right: bool) {
        let range = self.planes[i].take();
        let delta = if right { 1 } else { -1 };
        self.first[i].set(
            self.first[i]
                .get()
                .saturating_add_signed(delta)
                .clamp(range.start, range.end - self.visible[i].get()),
        );
        self.planes[i].set(range);
    }
    pub fn select(&mut self, row: usize, col: usize) {
        self.row = row;
        self.col = col;
        self.list.scroll_to_item(row, gpui::ScrollStrategy::Center);
        for i in 0..2 {
            let range = self.planes[i].take();
            if range.contains(&col) {
                self.first[i].set(
                    self.first[i]
                        .get()
                        .clamp((col + 1).saturating_sub(self.visible[i].get()), col),
                );
            }
            self.planes[i].set(range)
        }
    }
    pub fn navigate(&mut self, k: &str, rows: usize, cols: Range<usize>) -> bool {
        if rows == 0 || cols.is_empty() {
            return false;
        }
        let mut r = self.row;
        let mut c = self.col.clamp(cols.start, cols.end - 1);
        match k {
            "up" => r = r.saturating_sub(1),
            "down" => r += 1,
            "left" => c = c.saturating_sub(1),
            "right" => c += 1,
            "pageup" | "page_up" => r = r.saturating_sub(10),
            "pagedown" | "page_down" => r += 10,
            "home" => r = 0,
            "end" => r = rows - 1,
            _ => return false,
        }
        self.select(r.min(rows - 1), c.clamp(cols.start, cols.end - 1));
        true
    }
    pub fn cross(&self, r: usize, c: usize) -> bool {
        self.hover.is_some_and(|(y, x)| y == r || x == c)
    }
}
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
