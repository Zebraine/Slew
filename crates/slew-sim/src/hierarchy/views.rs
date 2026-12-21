//! A child view is a projection of committed evaluator slots, never a second
//! evaluation. Exclusive scheduler access invalidates the lazy cache, so a
//! borrowed Simulator stays valid for the full lifetime of view(&self).
use super::*;
use crate::{combinational::Evaluator, network::Resolution, work::WorkSet};
use std::cell::OnceCell;

#[derive(Default)]
pub(super) struct Views {
    pub active: bool,
    cache: OnceCell<Vec<OnceCell<Box<Simulator>>>>,
}

impl Views {
    pub fn clear_cache(&mut self) {
        self.cache.take();
    }

    pub fn cached(&self) -> impl Iterator<Item = &Simulator> {
        self.cache
            .get()
            .into_iter()
            .flatten()
            .filter_map(|c| c.get().map(Box::as_ref))
    }
}

impl Simulator {
    fn project_drives(&self, evaluator: &Evaluator, offset: usize) -> Self {
        let drives: BTreeMap<_, _> = self
            .network
            .drivers
            .iter()
            .enumerate()
            .map(|(i, &p)| (p, evaluator.hidden_drive(offset + i)))
            .collect();
        let resolution = Resolution::new(&self.network, &drives);
        Self {
            headless: self.headless,
            defer_visuals: self.defer_visuals,
            plugins: self.plugins.clone(),
            circuit: self.circuit.clone(),
            network: self.network.clone(),
            plan: self.plan.clone(),
            initial_resolution: self.initial_resolution.clone(),
            stable_template: self.stable_template.clone(),
            inputs: self
                .inputs
                .keys()
                .map(|&id| (id, drives[&(id, 0)]))
                .collect(),
            values: resolution.values(&self.network),
            resolution,
            drives,
            changed_nets: WorkSet::new(self.network.nets.len()),
            enabled: self.enabled,
            limited: self.limited,
            display_ticks: self.display_ticks,
            progress: self.progress.clone(),
            ..Self::default()
        }
    }
}

impl ProjectSimulator {
    fn projection(
        &self,
        path: &[Id],
    ) -> Option<(&schedule::Schedule, &schedule::Projection, &Evaluator)> {
        if !self.views.active || path.is_empty() {
            return None;
        }
        let schedule = self.template.as_ref()?.schedule().ok()?;
        let entry = schedule.inlined.get(path)?;
        let values = self.states[&path[..entry.owner_depth]]
            .sim
            .stable_values()?;
        Some((schedule, entry, values))
    }

    pub(super) fn descendant_problems(
        &self,
        path: &[Id],
        sim: &Simulator,
        mut report: impl FnMut(Problem),
    ) {
        if let Some((_, entry, values)) = self.projection(path) {
            sim.network
                .projected_problems(|driver, bit| values.hidden_bit(entry.offset + driver, bit))
                .for_each(&mut report);
            if sim.limited() {
                report(Problem::PropagationLimit);
            }
        } else {
            for issue in sim.diagnostics() {
                report(issue.problem);
            }
        }
    }

    pub(super) fn projected_view(&self, path: &[Id], state: &Instance) -> Option<&Simulator> {
        let (schedule, entry, values) = self.projection(path)?;
        let cache = self.views.cache.get_or_init(|| {
            (0..schedule.inlined.len())
                .map(|_| OnceCell::new())
                .collect()
        });
        Some(
            cache[entry.index]
                .get_or_init(|| Box::new(state.sim.project_drives(values, entry.offset))),
        )
    }

    pub(super) fn materialize_views(&mut self) {
        if !self.views.active {
            return;
        }
        let schedule = self.template.as_ref().unwrap().schedule().unwrap();
        for path in schedule.inlined.keys() {
            self.view(path);
        }
        if let Some(mut views) = self.views.cache.take() {
            for (path, entry) in &schedule.inlined {
                if let Some(view) = views[entry.index].take() {
                    self.states.get_mut(path).unwrap().sim = *view;
                }
            }
        }
        self.views.active = false;
    }
}
