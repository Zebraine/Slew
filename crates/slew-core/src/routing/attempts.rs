//! Bounded history of actual probes, retained across negotiation and reversal.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attempt {
    pub pass: u8,
    pub reversed: bool,
    pub kind: &'static str,
    pub bounds: (Point, Point),
    pub pops: usize,
    pub rejection: Option<&'static str>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Attempts {
    pub retries: usize,
    pub losing_score: Option<RouteScore>,
    pub failed_constraints: BTreeSet<&'static str>,
    pub samples: Vec<Attempt>,
    pub count: usize,
    pub pops: usize,
    pub blocker_count: usize,
    pub blockers: Vec<Blocker>,
    pub(super) component_hits: BTreeMap<Id, usize>,
    pub(super) wire_hits: BTreeSet<Id>,
    pub(super) neighbors: BTreeSet<usize>,
    pub(super) pass: u8,
    pub(super) reversed: bool,
}

impl Attempts {
    pub(super) fn append(&mut self, other: Self) {
        for (component, hits) in other.component_hits {
            *self.component_hits.entry(component).or_default() += hits;
        }
        self.wire_hits.extend(other.wire_hits);
        self.neighbors.extend(other.neighbors);
        self.retries += other.retries;
        self.losing_score = other.losing_score.or(self.losing_score);
        self.failed_constraints.extend(other.failed_constraints);
        self.count += other.count;
        self.pops += other.pops;
        self.blocker_count += other.blocker_count;
        self.samples
            .extend(other.samples.into_iter().take(32 - self.samples.len()));
        for blocker in other.blockers {
            // Preserve repeated evidence across separate trials.
            if self.blockers.len() < 8 {
                self.blockers.push(blocker);
            } else {
                sample(&mut self.blockers, &blocker);
            }
        }
    }

    pub(super) fn record(
        &mut self,
        kind: &'static str,
        bounds: (Point, Point),
        pops: usize,
        rejection: Option<&'static str>,
    ) {
        if let Some(reason) = rejection {
            self.failed_constraints.insert(reason);
        }
        self.count += 1;
        self.pops += pops;
        if self.samples.len() < 32 {
            self.samples.push(Attempt {
                pass: self.pass,
                reversed: self.reversed,
                kind,
                bounds,
                pops,
                rejection,
            });
        }
    }
    pub(super) fn reject(&mut self, blocker: &Blocker) {
        if let Some(id) = blocker.component {
            *self.component_hits.entry(id).or_default() += 1;
        }
        if let Some(id) = blocker.wire {
            self.wire_hits.insert(id);
        }
        self.blocker_count += 1;
        sample(&mut self.blockers, blocker);
    }
}

// An early run of body contacts must not hide a subsequent sealed corridor.
pub(super) fn sample(samples: &mut Vec<Blocker>, blocker: &Blocker) {
    if samples.len() < 8 && !samples.iter().any(|b| b.point == blocker.point) {
        samples.push(blocker.clone());
    } else if matches!(blocker.reason, "keepout" | "label_keepout")
        && !samples.iter().any(|b| b.reason == blocker.reason)
        && let Some(old) = samples
            .iter_mut()
            .rev()
            .find(|b| !matches!(b.reason, "keepout" | "label_keepout"))
    {
        *old = blocker.clone();
    }
}
