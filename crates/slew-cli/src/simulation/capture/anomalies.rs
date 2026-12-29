//! Monitor fixed net prefixes. A bus shared by many contacts needs just one
//! previous word. Expand to individual terminals only on an issue transition.
use super::*;

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Mode {
    #[default]
    Incremental,
    FullScan,
}

struct Instance {
    path: Box<[Id]>,
    circuit: Id,
    base: usize,
    nets: usize,
    last_ports: usize,
}

#[derive(Default)]
pub(super) struct Scan {
    instances: Vec<Instance>,
    nets: usize,
    pub ports: usize,
    pub total_ports: usize,
    pub scope_instances: usize,
    pub truncated: bool,
    pub mode: Mode,
}

impl Scan {
    pub fn compile(
        project: &Project,
        sim: &ProjectSimulator,
        scope: &mut Scope<'_>,
        config: &Config,
    ) -> Self {
        let mut scan = Self {
            mode: config.mode,
            ..Self::default()
        };
        if config.abnormal_changes {
            let subtree = matches!(config.scope, Extent::Subtree);
            for (path, count) in sim.instance_port_counts() {
                if path == scope.path || (subtree && path.starts_with(&scope.path)) {
                    scan.scope_instances += 1;
                    scan.total_ports += count;
                }
            }
            let mut remaining = SCAN_WORK;
            scan.truncated = !scan.visit(
                project,
                sim,
                &mut scope.path,
                scope.def,
                subtree,
                &mut remaining,
            ) || scan.total_ports > scan.ports;
        }
        scan
    }

    fn visit(
        &mut self,
        project: &Project,
        sim: &ProjectSimulator,
        path: &mut Vec<Id>,
        def: &slew_core::CircuitDefinition,
        subtree: bool,
        remaining: &mut usize,
    ) -> bool {
        let Some(view) = sim.view(path) else {
            return false;
        };
        self.instances.push(Instance {
            path: path.as_slice().into(),
            circuit: def.id,
            base: self.nets,
            nets: 0,
            last_ports: 0,
        });
        let instance = self.instances.last_mut().unwrap();
        for net in view.signal_nets() {
            if *remaining == 0 {
                return false;
            }
            *remaining -= 1;
            instance.nets += 1;
            self.nets += 1;
            instance.last_ports = net.ports.len().min(MAX_PORTS - self.ports);
            self.ports += instance.last_ports;
            if instance.last_ports < net.ports.len() {
                return false;
            }
        }
        if subtree {
            for part in &def.circuit.components {
                if *remaining == 0 {
                    return false;
                }
                *remaining -= 1;
                if let Kind::Subcircuit(id) = part.kind {
                    let Some(child) = project.circuit(id) else {
                        return false;
                    };
                    if path.len() == super::super::target::MAX_DEPTH {
                        return false;
                    }
                    path.push(part.id);
                    let complete = self.visit(project, sim, path, child, true, remaining);
                    path.pop();
                    if !complete {
                        return false;
                    }
                }
            }
        }
        true
    }

    pub fn bytes(&self) -> usize {
        self.instances.capacity() * size_of::<Instance>()
            + self
                .instances
                .iter()
                .map(|i| size_of_val(&*i.path))
                .sum::<usize>()
    }

    pub fn bind(&self, sim: &mut ProjectSimulator) {
        let mut prefixes = Vec::new();
        if matches!(self.mode, Mode::Incremental) {
            prefixes.extend(self.instances.iter().map(|i| (&*i.path, i.nets)));
        }
        sim.track_signal_changes(&prefixes)
            .expect("capture shares the runtime topology");
    }
}

// Two bit planes encode 0, 1, X, E as 00, 01, 10, 11. Width is fixed by
// the net. Only low bits underneath the abnormal plane affect issue identity.
#[derive(Clone, Copy, Default)]
struct Word {
    low: u32,
    abnormal: u32,
}

impl Word {
    fn pack(signal: Signal) -> Self {
        let mut word = Self::default();
        for i in 0..signal.width() {
            let bit = signal.bit(i);
            word.low |= u32::from(matches!(bit, Bit::One | Bit::Error)) << i;
            word.abnormal |= u32::from(matches!(bit, Bit::Unknown | Bit::Error)) << i;
        }
        word
    }

    fn unpack(self, width: u8) -> Signal {
        Signal::from_bits(
            (0..width).map(|i| match (self.abnormal >> i & 1, self.low >> i & 1) {
                (0, 0) => Bit::Zero,
                (0, _) => Bit::One,
                (_, 0) => Bit::Unknown,
                _ => Bit::Error,
            }),
        )
    }

    fn names(self, mismatch: bool) -> impl Iterator<Item = &'static str> {
        [
            (mismatch, "width_mismatch"),
            (!mismatch && self.abnormal & self.low != 0, "e"),
            (!mismatch && self.abnormal & !self.low != 0, "x"),
        ]
        .into_iter()
        .filter_map(|(present, name)| present.then_some(name))
    }

    fn same_issues(self, other: Self) -> bool {
        self.abnormal == other.abnormal && (self.low ^ other.low) & self.abnormal == 0
    }
}

#[derive(Clone)]
pub(super) struct Change {
    pub stamp: Stamp,
    instance: usize,
    net: usize,
    component: Id,
    port: usize,
    mismatch: bool,
    width: u8,
    before: Option<Word>,
    after: Word,
}

impl Change {
    pub fn key<'a>(&self, scan: &'a Scan) -> (&'a [Id], Id, Id, usize) {
        let instance = &scan.instances[self.instance];
        (&instance.path, instance.circuit, self.component, self.port)
    }

    pub fn terminal(&self, scan: &Scan) -> Terminal {
        let (path, circuit, component, port) = self.key(scan);
        Terminal {
            path: path.into(),
            circuit,
            component,
            port,
            mismatch: self.mismatch,
        }
    }

    pub fn project(&self, terminal: &Terminal, kind_field: &str) -> Value {
        let mut data = transition(
            terminal,
            self.stamp,
            self.before.map(|v| v.unpack(self.width)),
            self.after.unpack(self.width),
        );
        let before = self.before.unwrap_or_default();
        let kind = if before.abnormal == 0 {
            "entered"
        } else if self.after.abnormal == 0 {
            "cleared"
        } else {
            "changed"
        };
        let previous = || before.names(false);
        let current = || self.after.names(terminal.mismatch);
        data[kind_field] = kind.into();
        data["issue"] = json!(current().chain(previous()).next());
        data["issues_before"] = previous().map(Value::from).collect();
        data["issues_after"] = current().map(Value::from).collect();
        data
    }
}

#[derive(Clone)]
pub(super) struct Log {
    previous: Box<[Word]>,
    pub changes: VecDeque<Change>,
    pub total: usize,
}

impl Log {
    pub fn new(scan: &Scan) -> Self {
        Self {
            previous: vec![Word::default(); scan.nets].into_boxed_slice(),
            changes: VecDeque::new(),
            total: 0,
        }
    }

    pub fn bytes(&self) -> usize {
        size_of_val(&*self.previous) + self.changes.capacity() * size_of::<Change>()
    }

    pub fn dropped(&self) -> usize {
        self.total - self.changes.len()
    }

    pub fn push(&mut self, plan: &Plan, sim: &mut ProjectSimulator, stamp: Stamp, initial: bool) {
        let scan = &plan.scan;
        if scan.nets == 0 {
            return;
        }
        let mut pending = Vec::new();
        let mut observe = |index: usize,
                           net: usize,
                           value: Signal,
                           ports: &[(Id, usize)],
                           mismatch: Option<&slew_sim::Simulator>| {
            let instance = &scan.instances[index];
            let after = Word::pack(value);
            let old = std::mem::replace(&mut self.previous[instance.base + net], after);
            if mismatch.is_none() && old.same_issues(after) {
                return;
            }
            let ports = if net + 1 == instance.nets {
                &ports[..instance.last_ports]
            } else {
                ports
            };
            for &(component, port) in ports {
                let width = mismatch.map_or_else(
                    || value.width(),
                    |view| view.port_value(component, port).unwrap().width(),
                );
                pending.push(Change {
                    stamp,
                    instance: index,
                    net,
                    component,
                    port,
                    width,
                    mismatch: mismatch.is_some(),
                    before: (!initial).then_some(old),
                    after,
                });
            }
        };
        if initial || matches!(scan.mode, Mode::FullScan) {
            for (index, instance) in scan.instances.iter().enumerate() {
                let view = sim.view(&instance.path).unwrap();
                for (net, bus) in view.signal_nets().take(instance.nets).enumerate() {
                    if initial || !bus.width_mismatch {
                        observe(
                            index,
                            net,
                            bus.value,
                            bus.ports,
                            bus.width_mismatch.then_some(view),
                        );
                    }
                }
            }
        } else {
            sim.drain_signal_changes(|index, net, value, ports| {
                observe(index, net, value, ports, None)
            });
            // Match the baseline DFS and preserve terminal order within each net.
            pending.sort_by_key(|change| (change.instance, change.net));
        }
        self.total += pending.len();
        // Retain the newest evidence. As with edges, an oversized boundary
        // keeps its deterministic prefix in scan order.
        pending.truncate(plan.max_changes);
        let excess = (self.changes.len() + pending.len()).saturating_sub(plan.max_changes);
        self.changes.drain(..excess);
        self.changes.extend(pending);
    }
}
