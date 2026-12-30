//! Pure routing geometry. The caller chooses the source of the rectangles.
use super::*;
use serde::Serialize;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RouteLabel {
    pub owner: Option<Id>,
    pub branch: Option<usize>,
    pub port_index: Option<usize>,
    pub kind: &'static str,
    pub source: &'static str,
    pub soft: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LabelHit {
    #[serde(flatten)]
    pub label: RouteLabel,
    pub relation: &'static str,
    pub bounds: [[i32; 2]; 2],
    pub from: [i32; 2],
    pub to: [i32; 2],
    pub distance: u64,
    pub penalty: u64,
}

#[derive(Clone, Copy)]
struct Caption {
    rect: Rect,
    label: RouteLabel,
    own: bool,
    escape: Option<Point>,
}

type Edge = (Point, Point);

impl Caption {
    fn clip(self, (a, b): Edge) -> Option<Edge> {
        if !self.rect.touches(Rect::new(a, b)) {
            return None;
        }
        let (x, y) = (self.rect.nearest(a), self.rect.nearest(b));
        (x != y).then_some((x, y))
    }

    fn price(self, distance: u64, entry: bool) -> u64 {
        if self.own {
            distance + 8 * u64::from(entry)
        } else {
            distance * 3 + 48 * u64::from(entry)
        }
    }

    // Walk only the contiguous part of this leg inside the box. A later
    // re-entry, even on the same net, pays the full price again.
    fn escaping(self, path: &[Edge], i: usize) -> bool {
        let Some(port) = self.escape else {
            return false;
        };
        for reverse in [false, true] {
            let mut j = i;
            loop {
                let p = if reverse { path[j].1 } else { path[j].0 };
                if p == port {
                    return true;
                }
                if !self.rect.contains(p) {
                    break;
                }
                if reverse && j + 1 < path.len() && path[j + 1].0 == p {
                    j += 1;
                } else if !reverse && j > 0 && path[j - 1].1 == p {
                    j -= 1;
                } else {
                    break;
                }
            }
        }
        false
    }
}

#[derive(Clone, Default)]
pub(super) struct TextMap {
    items: Vec<Caption>,
    index: Columns,
}

impl TextMap {
    pub fn insert(&mut self, rect: Rect, label: RouteLabel, binding: Option<&Option<Point>>) {
        let escape = binding
            .copied()
            .flatten()
            .filter(|&point| rect.contains(point));
        self.index.insert(self.items.len(), rect);
        self.items.push(Caption {
            rect,
            label,
            own: binding.is_some(),
            escape,
        });
    }

    pub fn enabled(&self) -> bool {
        !self.items.is_empty()
    }

    fn touching(&self, edge: Edge) -> impl Iterator<Item = (Caption, Edge)> {
        self.index
            .candidates(Rect::new(edge.0, edge.1))
            .filter_map(move |i| {
                let c = self.items[i];
                Some((c, c.clip(edge)?))
            })
    }

    // Text is independent of the foreign-wire crossing predicate. Inspect
    // the prefix only in an actual terminal's own containing box.
    pub fn step(
        &self,
        previous: Option<Point>,
        a: Point,
        b: Point,
        prefix: impl Fn() -> Vec<Edge>,
    ) -> u64 {
        if !self.enabled() {
            return 0;
        }
        self.touching((a, b))
            .map(|(c, (x, y))| {
                if c.escape.is_some() {
                    let mut path = prefix();
                    path.insert(0, (b, a));
                    if c.escaping(&path, 0) {
                        return 0;
                    }
                }
                let entry = x != a || previous.is_none_or(|p| c.clip((p, a)).is_none());
                c.price(metrics::length(x, y), entry)
            })
            .sum()
    }

    pub fn assess(&self, path: &[Edge], mut report: impl FnMut(LabelHit)) -> u64 {
        if !self.enabled() {
            return 0;
        }
        let xy = |p: Point| [p.x, p.y];
        let mut total = 0;
        for (i, &edge) in path.iter().enumerate() {
            for (c, (x, y)) in self.touching(edge) {
                let entry =
                    x != edge.0 || i == 0 || path[i - 1].1 != x || c.clip(path[i - 1]).is_none();
                let distance = metrics::length(x, y);
                let penalty = if c.escaping(path, i) {
                    0
                } else {
                    c.price(distance, entry)
                };
                total += penalty;
                report(LabelHit {
                    label: c.label,
                    relation: if !c.own {
                        "unrelated"
                    } else if c.label.branch.is_some() {
                        "self_branch_caption"
                    } else if c.label.kind == "width_caption" {
                        "self_width_caption"
                    } else {
                        "self_label"
                    },
                    bounds: [xy(c.rect.min), xy(c.rect.max)],
                    from: xy(x),
                    to: xy(y),
                    distance,
                    penalty,
                });
            }
        }
        total
    }
}
