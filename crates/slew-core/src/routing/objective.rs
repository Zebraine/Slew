//! History-free pricing shared by tree legs and complete negotiated candidates.
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteQuality {
    #[default]
    Legacy,
    Tidy,
}

impl RouteQuality {
    pub fn legacy(&self) -> bool {
        *self == Self::Legacy
    }
}

/// Every field except total is a contribution in world-length units.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize)]
pub struct RouteScore {
    pub length: u64,
    pub turns: u64,
    pub crossings: u64,
    pub detour: u64,
    pub forward_backtracks: u64,
    pub boundary_hug: u64,
    pub soft_text: u64,
    pub total: u64,
}

pub(super) fn detour(length: u64, span: Option<u64>) -> u64 {
    span.map_or(0, |d| (2 * length).saturating_sub(3 * d))
}

impl RoutePreset {
    pub(super) fn prices(self) -> (u64, u64) {
        match self {
            Self::Compact => (3, 25),
            Self::LowCrossing => (80, 10),
            _ => (8, 15),
        }
    }
}

impl RouteScore {
    pub(super) fn price(
        &mut self,
        preset: RoutePreset,
        length: u64,
        crossings: usize,
        bends: usize,
        forward: usize,
        span: Option<u64>,
    ) {
        let (crossing, turn) = preset.prices();
        self.length = length;
        self.turns = turn * bends as u64;
        self.crossings = crossing * crossings as u64;
        self.forward_backtracks = 2 * turn * forward as u64;
        self.detour = detour(length, span);
        self.total = self.length
            + self.turns
            + self.crossings
            + self.detour
            + self.forward_backtracks
            + self.boundary_hug
            + self.soft_text;
    }

    pub(super) fn flagged(&self) -> bool {
        self.crossings > 0 || self.forward_backtracks > 0 || self.detour > 0
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Objective {
    pub preset: RoutePreset,
    pub pair: Option<[Point; 2]>,
    pub crossing_limit: Option<u32>,
    pub length_limit: Option<u32>,
}

impl Objective {
    pub fn span(self) -> Option<u64> {
        self.pair.map(|[a, b]| metrics::length(a, b))
    }

    pub fn legal(self, score: RouteScore) -> bool {
        self.crossing_limit
            .is_none_or(|x| score.crossings <= u64::from(x) * self.preset.prices().0)
            && self
                .length_limit
                .is_none_or(|l| score.length <= u64::from(l))
    }
}

impl Layout<'_> {
    pub(super) fn forward_normal(&self, p: Point) -> Option<Facing> {
        let [a, b] = self.objective?.pair?;
        let peer = if p == a {
            b
        } else if p == b {
            a
        } else {
            return None;
        };
        let normal = *self.normals.get(&p)?;
        metrics::direction(p, peer, normal)
            .is_gt()
            .then_some(normal)
    }

    pub(super) fn backtrack(&self, p: Point, first: Point, third: Point) -> bool {
        self.forward_normal(p).is_some_and(|normal| {
            metrics::direction(p, first, normal).is_gt()
                && metrics::direction(p, third, normal).is_lt()
        })
    }

    pub(super) fn boundary_cost(&self, path: &[(Point, Point)]) -> u64 {
        let mut cost = 0;
        for &(a, b) in path {
            if !self.hugs_any_body(a, b) {
                continue;
            }
            let step = Point::new((b.x - a.x).signum() * GRID, (b.y - a.y).signum() * GRID);
            let mut p = a;
            for _ in 0..metrics::length(a, b).div_ceil(GRID as u64) {
                let q = Rect::new(p, b).nearest(p + step);
                if self.hugs_any_body(p, q) {
                    cost += search::BOUNDARY_HUG;
                }
                p = q;
            }
        }
        cost
    }

    pub(super) fn price_leg(&self, path: &[(Point, Point)]) -> RouteScore {
        let objective = self.objective.expect("tidy leg");
        let mut crossed = BTreeSet::new();
        let mut length = 0;
        for &(a, b) in path {
            length += metrics::length(a, b);
            for (i, w) in self.circuit.wires.iter().enumerate() {
                if let Some(p) = metrics::intersection(a, b, *w)
                    && !self.requested.contains(&self.nets.wire_nets[i])
                {
                    crossed.insert(p);
                }
            }
        }
        let mut score = RouteScore {
            soft_text: self.text.assess(path, |_| {}),
            boundary_hug: self.boundary_cost(path),
            ..Default::default()
        };
        let n = path.len();
        let forward = if n >= 3 {
            usize::from(self.backtrack(path[0].0, path[0].1, path[2].1))
                + usize::from(self.backtrack(path[n - 1].1, path[n - 1].0, path[n - 3].0))
        } else {
            0
        };
        score.price(
            objective.preset,
            length,
            crossed.len(),
            n.saturating_sub(1),
            forward,
            objective.span(),
        );
        score
    }
}
