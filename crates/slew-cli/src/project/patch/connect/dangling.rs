//! Compare operation-local normalized contacts without publishing IDs or cuts.
use super::*;
use crate::project::journal;
use slew_core::{Circuit, GRID, Point, routing::DanglingWireEnd};
use std::collections::BTreeSet;

pub(super) struct Before {
    points: BTreeSet<Point>,
    pub(super) frozen: usize,
}

fn normalized(c: &Circuit, owner: Id, ids: &BatchIds, frozen: usize) -> Result<Circuit> {
    let mut scratch = c.clone();
    // Selective rerouting leaves unrelated prefix wires untouched.
    let prefix: Vec<_> = scratch.wires.drain(..frozen).collect();
    scratch
        .normalize_with_evidence(
            ids.stops.get(&owner).unwrap_or(&BTreeSet::new()),
            journal::LIMIT,
        )
        .map_err(|context| journal::admission(context, "normalization"))?;
    scratch.wires.extend(prefix);
    Ok(scratch)
}

impl Before {
    pub(super) fn capture(c: &Circuit, owner: Id, ids: &BatchIds) -> Result<Self> {
        let points = if c.wires.is_empty() {
            BTreeSet::new()
        } else {
            normalized(c, owner, ids, 0)?
                .dangling_ends()
                .into_iter()
                .collect()
        };
        Ok(Self { points, frozen: 0 })
    }

    pub(super) fn additions(
        &self,
        c: &Circuit,
        owner: Id,
        ids: &BatchIds,
    ) -> Result<(Circuit, Vec<DanglingWireEnd>)> {
        let after = normalized(c, owner, ids, self.frozen)?;
        // Merges and splits can change the surviving wire ID at an old open end.
        let points: BTreeSet<_> = after
            .dangling_ends()
            .into_iter()
            .filter(|p| !self.points.contains(p))
            .collect();
        let mut added = Vec::new();
        for w in &after.wires {
            for p in [w.a, w.b] {
                if points.contains(&p) {
                    added.push(DanglingWireEnd {
                        wire_id: w.id,
                        point: point(p),
                    });
                }
            }
        }
        Ok((after, added))
    }
}

pub(super) fn blocked(
    c: &Circuit,
    owner: Id,
    index: usize,
    request: &routing::NetRequest,
    ends: &[DanglingWireEnd],
) -> Error {
    let mut e = Error::new(
        "route_blocked",
        "The route introduces an open wire end. Shorten the trunk or allow dangling ends.",
    );
    let trunk = request.guide.as_ref().and_then(|g| g.trunk.as_ref());
    e.details = json!({"phase":"normalize","reason":"dangling_wire_end","dangling_ends":ends,
        "field_path":if trunk.is_some() {"trunk"} else {"forbid_dangling"},
        "net_index":index,"circuit":owner,"ports":request.endpoints,"conflict_point":ends[0].point});
    if let Some(trunk) = trunk
        && let Some(suggestion) = clamp(c, request, trunk, ends)
    {
        e.details["suggested_trunk"] = json!(suggestion);
    }
    e
}

fn clamp(
    c: &Circuit,
    request: &routing::NetRequest,
    trunk: &RouteTrunk,
    ends: &[DanglingWireEnd],
) -> Option<RouteTrunk> {
    let axis = |i: usize, v: i32| {
        if !ends.iter().any(|e| e.point[i] == v) {
            return None;
        }
        let mut values = request
            .endpoints
            .iter()
            .map(|&(id, port)| point(c.component(id).unwrap().ports()[port])[i]);
        let first = values.next()?;
        let (lo, hi) = values.fold((first, first), |(lo, hi), n| (lo.min(n), hi.max(n)));
        let inset = if hi - lo >= 2 * GRID { GRID } else { 0 };
        (v < lo || v > hi).then(|| v.clamp(lo + inset, hi - inset))
    };
    match trunk {
        RouteTrunk::X(x) => axis(0, *x).map(RouteTrunk::X),
        RouteTrunk::Y(y) => axis(1, *y).map(RouteTrunk::Y),
        RouteTrunk::Polyline(points) => {
            let mut result = points.clone();
            for i in [0, points.len() - 1] {
                let p = points[i];
                if let Some(e) = ends.iter().find(|e| e.point == point(p)) {
                    let w = c
                        .wires
                        .iter()
                        .find(|w| w.id == e.wire_id && (w.a == p || w.b == p))?;
                    result[i] = if w.a == p { w.b } else { w.a };
                }
            }
            result.dedup();
            (result.len() > 1 && result != *points).then_some(RouteTrunk::Polyline(result))
        }
    }
}
