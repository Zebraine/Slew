//! Lower a preflighted tree into one program. Hidden drive mappings follow
//! Network::drivers, so views can resolve internal nets without reevaluation.
use super::*;
use crate::{combinational::Node, network::Network};
use logisim_core::{Component, PinPull};

pub(crate) struct InlineFrame<'a> {
    pub circuit: &'a Circuit,
    pub network: &'a Network,
    pub analysis: &'a Analysis,
    pub parent: Option<(usize, &'a Component)>,
    /// Global topological rank of each driver, including interface edges.
    pub ranks: &'a [usize],
}

enum Step<'a> {
    Node(&'a Component, &'a Node),
    Interface(Input, PinPull, usize, Port),
}

impl CompiledCircuit {
    pub(crate) fn inline(frames: &[InlineFrame<'_>]) -> Self {
        let mut initial = Vec::new();
        let mut slots: Vec<BTreeMap<_, _>> = frames
            .iter()
            .map(|f| {
                f.network
                    .drivers
                    .iter()
                    .map(|&port| {
                        let slot = initial.len();
                        let width = f.network.nets[f.network.ports[&port]].width;
                        initial.push(Packed::filled(width, Bit::Unknown));
                        (port, slot)
                    })
                    .collect()
            })
            .collect();
        let mut steps = Vec::new();
        let mut outputs = BTreeMap::new();
        let mut inputs = BTreeMap::new();
        for (i, f) in frames.iter().enumerate() {
            let components: BTreeMap<_, _> =
                f.circuit.components.iter().map(|c| (c.id, c)).collect();
            let rank = |port: Port| f.ranks[f.network.driver_indices[&port]];
            for node in f.analysis.regions.iter().flat_map(|r| &r.nodes) {
                // All outputs of a pure node have the same predecessors.
                if i == 0 {
                    outputs.extend(node.outputs.iter().map(|&p| (p, slots[0][&p])));
                }
                steps.push((
                    node.outputs.iter().copied().map(rank).min().unwrap(),
                    i,
                    Step::Node(components[&node.component], node),
                ));
            }
            if let Some((parent, instance)) = f.parent {
                for (index, port) in instance.interface.ports.iter().enumerate() {
                    let external = (instance.id, index);
                    let internal = (port.pin, 0);
                    let (src, from, dst, to, pull) = if port.output {
                        (i, internal, parent, external, PinPull::None)
                    } else {
                        (
                            parent,
                            external,
                            i,
                            internal,
                            components[&port.pin].pin.pull,
                        )
                    };
                    let input = Input::resolved(frames[src].network, from);
                    let output = slots[dst][&to];
                    if dst == 0 {
                        outputs.insert(to, output);
                    }
                    let order = frames[dst].ranks[frames[dst].network.driver_indices[&to]];
                    steps.push((order, src, Step::Interface(input, pull, dst, to)));
                }
            }
        }
        // Order individual pins, never entire instances. Two independent paths
        // through one child can be separated by arbitrary parent logic.
        steps.sort_unstable_by_key(|s| s.0);
        // Each published parent drive must have its own change notification.
        // Reserve the parent's slots, including raw boundary inputs.
        let mut published = vec![false; initial.len()];
        published[..slots[0].len()].fill(true);
        let mut compiler = Compiler::new(initial);
        for (_, frame, step) in steps {
            let local = &slots[frame];
            if frame == 0 {
                let reads = match &step {
                    Step::Node(_, node) => node.inputs.as_slice(),
                    Step::Interface(input, ..) => std::slice::from_ref(input),
                };
                for source in reads.iter().flat_map(|v| &v.bits).flat_map(|b| &b.sources) {
                    if !outputs.contains_key(&source.port) {
                        inputs.insert(source.port, local[&source.port]);
                    }
                }
            }
            match step {
                Step::Node(component, node) => compiler.node(component, node, local),
                Step::Interface(input, pull, dst, to) => {
                    let read = Read::compile(&input, local, &compiler.known, &compiler.initial);
                    // Direct reads alias their source after resolution. A second
                    // parent output sharing that source gets its own instruction.
                    if pull == PinPull::None
                        && let Read::Direct(slot) = read
                        && (dst != 0 || !published[slot])
                    {
                        slots[dst].insert(to, slot);
                        if dst == 0 {
                            published[slot] = true;
                            outputs.insert(to, slot);
                        }
                        continue;
                    }
                    let output = slots[dst][&to];
                    compiler.emit(Instruction {
                        operation: Operation::Interface(pull),
                        widths: Box::new([compiler.initial[output].width]),
                        inputs: vec![(0, read)],
                        outputs: Box::new([Some(output)]),
                    });
                }
            }
        }
        // Structural analysis remains definition-local on the source templates.
        let hidden = frames
            .iter()
            .zip(&slots)
            .skip(1)
            .flat_map(|(f, slots)| f.network.drivers.iter().map(|p| slots[p]))
            .collect();
        compiler.finish(Analysis::default(), inputs, outputs, hidden)
    }
}
