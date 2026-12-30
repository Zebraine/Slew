//! Slice columns at whole-cell boundaries so header, cursor and row spine
//! stay aligned even when only a few of the 4096 rows are materialized.

use std::cell::Cell;
use std::ops::Range;

#[derive(Default)]
pub struct Grid {
    pub row: usize,
    pub col: usize,
    pub hover: Option<(usize, usize)>,
    pub reveal: Cell<Option<usize>>,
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
    /// Reserve one column for every nonempty plane, then lend unused space.
    pub fn capacities(inputs: usize, outputs: usize, budget: usize) -> [usize; 2] {
        let budget = budget.max(usize::from(inputs != 0) + usize::from(outputs != 0));
        let left = (budget / 2).min(inputs);
        let right = (budget - left).min(outputs);
        [(budget - right).min(inputs), right]
    }
    pub fn can_shift(&self, i: usize, right: bool) -> bool {
        let Some(plane) = self.planes.get(i) else {
            return false;
        };
        let range = plane.take();
        let first = self.first[i].get();
        let enabled = if right {
            first + self.visible[i].get() < range.end
        } else {
            first > range.start
        };
        plane.set(range);
        enabled
    }
    pub fn shift(&self, i: usize, right: bool) {
        if !self.can_shift(i, right) {
            return;
        }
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
        self.reveal.set(Some(row));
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
