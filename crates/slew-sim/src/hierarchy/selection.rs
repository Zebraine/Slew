//! Read an ordered selection of committed ports without resolving component
//! IDs or populating lazy child views on each sample.
use super::*;

pub struct SignalSelection {
    template: CompiledTemplate,
    ports: Box<[Port]>,
}

struct Port {
    output: usize,
    instance: usize,
    owner: usize,
    net: usize,
    mismatch_width: Option<u8>,
    inlined: Option<(Arc<crate::Network>, usize)>,
}

impl ProjectSimulator {
    /// Bind after preparation. The result is reusable across restores and
    /// independent runtimes that share this immutable compilation.
    pub fn select_signals<'a>(
        &self,
        signals: impl IntoIterator<Item = (&'a [Id], Id, usize)>,
    ) -> Option<SignalSelection> {
        let template = self.template.as_ref()?;
        let schedule = template.schedule().ok();
        let indices: BTreeMap<_, _> = self
            .states
            .keys()
            .enumerate()
            .map(|(i, path)| (path.as_slice(), i))
            .collect();
        let mut ports = Vec::new();
        for (path, component, port) in signals {
            let instance = *indices.get(path)?;
            let sim = &self.states[path].sim;
            let net = *sim.network.ports.get(&(component, port))?;
            let mismatch_width = if sim.network.nets[net].mismatch {
                Some(sim.port_value(component, port)?.width())
            } else {
                None
            };
            let projection = schedule.and_then(|s| s.inlined.get(path));
            ports.push(Port {
                output: ports.len(),
                instance,
                owner: projection.map_or(instance, |entry| indices[&path[..entry.owner_depth]]),
                net,
                mismatch_width,
                inlined: projection.map(|entry| (sim.network.clone(), entry.offset)),
            });
        }
        ports.sort_unstable_by_key(|port| port.owner);
        Some(SignalSelection {
            template: template.clone(),
            ports: ports.into(),
        })
    }
}

impl SignalSelection {
    pub fn estimated_bytes(&self) -> usize {
        size_of_val(&*self.ports)
    }

    /// Returns None when the project topology has been replaced.
    pub fn read(&self, sim: &ProjectSimulator) -> Option<Box<[Value]>> {
        if !self.template.shares_compilation(sim.template.as_ref()?) {
            return None;
        }
        let mut result = vec![Value::filled(0, crate::Bit::Unknown); self.ports.len()];
        let mut states = sim.states.values().enumerate().peekable();
        for port in &self.ports {
            while states.peek()?.0 < port.owner {
                states.next();
            }
            let owner = &states.peek()?.1.sim;
            result[port.output] = if let Some(width) = port.mismatch_width {
                Value::filled(width, crate::Bit::Unknown)
            } else if let Some((network, offset)) = &port.inlined {
                if sim.views.active
                    && let Some(values) = owner.stable_values()
                {
                    network.projected_value(port.net, |driver, bit| {
                        values.hidden_bit(offset + driver, bit)
                    })
                } else {
                    // Before the first pass after restore, the snapshot's
                    // canonical child buses are authoritative.
                    sim.states.values().nth(port.instance)?.sim.values[port.net]
                }
            } else {
                owner.values[port.net]
            };
        }
        Some(result.into_boxed_slice())
    }
}
