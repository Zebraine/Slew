//! Readers excluded from acyclic regions. Ordinals refer to execution groups,
//! so a text-only edit can move components without invalidating the binding.
use super::*;
use crate::{combinational::Analysis, execution::Entry};

#[derive(Clone, Copy)]
pub(super) enum Reader {
    Single(usize),
    Multiple(usize),
    Rom(usize),
    Switch(usize),
}

impl Reader {
    fn entry(self, sim: &Simulator) -> &Entry {
        match self {
            Self::Single(i) => &sim.plan.single[i],
            Self::Multiple(i) => &sim.plan.multiple[i],
            Self::Rom(i) => &sim.plan.memories[i],
            Self::Switch(i) => &sim.plan.controls[i],
        }
    }
}

pub(super) fn compile(
    sim: &Simulator,
    analysis: &Analysis,
    dependencies: &mut BTreeSet<(Port, Port)>,
) -> Box<[Reader]> {
    let excluded: BTreeSet<_> = analysis
        .boundaries
        .iter()
        .filter(|b| {
            matches!(
                b.reason,
                BoundaryReason::WidthMismatch | BoundaryReason::Feedback
            )
        })
        .map(|b| b.component)
        .collect();
    let mut readers = Vec::new();
    if !excluded.is_empty() {
        for reader in (0..sim.plan.single.len())
            .map(Reader::Single)
            .chain((0..sim.plan.multiple.len()).map(Reader::Multiple))
            .chain((0..sim.plan.memories.len()).map(Reader::Rom))
        {
            if excluded.contains(&sim.circuit.components[reader.entry(sim).component].id) {
                readers.push(reader);
            }
        }
    }
    readers.extend(
        sim.plan
            .controls
            .iter()
            .enumerate()
            .filter_map(|(i, entry)| {
                (sim.circuit.components[entry.component].kind == Kind::Switch)
                    .then_some(Reader::Switch(i))
            }),
    );
    for &reader in &readers {
        let c = &sim.circuit.components[reader.entry(sim).component];
        let ports = 0..c.ports().len();
        let outputs: Vec<_> = ports.clone().filter(|&i| c.drives_port(i)).collect();
        for input in ports.filter(|&i| !c.drives_port(i)) {
            for (_, source, _) in sim.network.port_sources((c.id, input)) {
                dependencies.extend(outputs.iter().map(|&output| (source, (c.id, output))));
            }
        }
    }
    readers.into_boxed_slice()
}

impl Simulator {
    pub(super) fn evaluate_iterative(&mut self, initial: bool) {
        let plan = self.stable_plan.as_ref().unwrap().as_ref().unwrap();
        // Dense unions both commits in this visit. The sparse fallback keeps
        // the larger closure-wide union until the next simultaneous sample.
        let dirty = (!initial).then(|| {
            self.dense
                .as_ref()
                .map_or(&plan.state_changes, |d| &d.changed)
        });
        let mut outputs = Vec::new();
        for &reader in &plan.template.iterative {
            let entry = reader.entry(self);
            if !entry.affected(dirty) {
                continue;
            }
            match reader {
                Reader::Single(_) => {
                    let (id, value) = self.single_output(entry);
                    outputs.push(((id, 0), value));
                }
                Reader::Multiple(_) => outputs.extend(self.multiple_outputs(entry)),
                Reader::Rom(_) => {
                    let c = &self.circuit.components[entry.component];
                    let value = crate::memory::rom(
                        &c.memory_logic().unwrap(),
                        &c.memory.contents,
                        &entry.sample(&self.values),
                    );
                    outputs.push(((c.id, 0), value));
                }
                Reader::Switch(_) => outputs.push(self.switch_output(entry)),
            }
        }
        for (port, value) in outputs {
            self.drive_port(port, value);
        }
    }
}
