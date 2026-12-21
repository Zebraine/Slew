use crate::stable::*;
use slew_core::{Circuit, Component, FlipFlop, Gate, Point};

use super::support::*;

#[test]
fn compiled_boundary_drives_follow_topology_edits_and_reset() {
    let mut circuit = Circuit::default();
    let spare = add(&mut circuit, Kind::Pin, 8);
    let pin = add(&mut circuit, Kind::Pin, 1);
    let bus = add(&mut circuit, Kind::Pin, 4);
    let single_output = chain(&mut circuit, pin, 1);
    let bus_output = chain(&mut circuit, bus, 1);
    let mixed = Value::from_bits([Bit::One, Bit::Unknown, Bit::Error, Bit::Zero].into_iter());
    let mut stable = Simulator::default();
    let mut sparse = Simulator::default();

    for reindexed in [false, true] {
        if reindexed {
            circuit.remove(&[spare].into());
            circuit.components.reverse();
        }
        for sim in [&mut stable, &mut sparse] {
            assert!(sim.synchronize(&circuit));
        }
        for (one, four) in [(1, mixed), (0, Value::known(4, 10))] {
            for sim in [&mut stable, &mut sparse] {
                sim.set_input(pin, one);
                sim.set_input_value(bus, four);
            }
            stable.settle().unwrap();
            crate::budget::without_acceleration(|| sparse.settle()).unwrap();
            assert_eq!(stable.values, sparse.values);
            assert_eq!(
                stable.port_value(single_output, 0),
                Some(Value::known(1, one))
            );
            assert_eq!(stable.port_value(bus_output, 0), Some(four));
        }
        stable.reset();
        sparse.reset();
        stable.settle().unwrap();
        crate::budget::without_acceleration(|| sparse.settle()).unwrap();
        assert_eq!(stable.values, sparse.values);
        assert_eq!(stable.port_value(bus_output, 0), Some(Value::known(4, 0)));
    }
}

#[test]
fn gate_family_edits_invalidate_compiled_behavior_and_geometry_separately() {
    use slew_core::{GateSize, Parity, ParityOutput};
    for (kind, before, after) in [
        (Kind::Gate(Gate::Xor), Bit::Zero, Bit::One),
        (Kind::Parity(Parity::Odd), Bit::One, Bit::Unknown),
        (Kind::ControlledInverter, Bit::Zero, Bit::Unknown),
    ] {
        let mut c = Circuit::default();
        let mut gate = Component::new(kind, Point::new(300, 300));
        gate.bits = 4;
        gate.gate_options.inputs = 3;
        gate.parity.inputs = 3;
        for (index, at) in gate.ports().into_iter().enumerate().skip(1) {
            let mut source = Component::new(Kind::Constant, at);
            source.bits = gate.port_width(index).unwrap();
            source.constant = (1 << source.bits) - 1;
            c.add_component(source);
        }
        let id = c.add_component(gate);
        let mut sparse = Simulator::default();
        let mut compiled = Simulator::default();
        for sim in [&mut sparse, &mut compiled] {
            sim.synchronize(&c);
        }
        crate::budget::without_acceleration(|| sparse.settle()).unwrap();
        compiled.settle().unwrap();
        assert_eq!(compiled.port_value(id, 0), Some(Value::filled(4, before)));

        let mut edited = c.component(id).unwrap().clone();
        edited.label = "visual edit".into();
        edited.font.size = 24;
        match kind {
            Kind::Gate(_) => edited.parity.inputs = 32,
            _ => edited.gate_options.inputs = 8,
        }
        c.replace_component(edited.clone());
        assert!(!sparse.synchronize(&c));
        assert!(!compiled.synchronize(&c));
        assert_eq!(compiled.settle().unwrap().evaluated_instructions, 0);

        match kind {
            Kind::Gate(_) => edited.gate_options.xor_odd = true,
            Kind::Parity(_) => edited.parity.output = ParityOutput::ZeroFloating,
            _ => edited.bus.negate_control = true,
        }
        c.replace_component(edited.clone());
        assert!(sparse.synchronize(&c));
        assert!(compiled.synchronize(&c));
        crate::budget::without_acceleration(|| sparse.settle()).unwrap();
        compiled.settle().unwrap();
        assert_eq!(sparse.port_value(id, 0), Some(Value::filled(4, after)));
        assert_eq!(compiled.port_value(id, 0), sparse.port_value(id, 0));

        let logic = (
            edited.gate_logic(),
            edited.parity_logic(),
            edited.controlled_logic(),
        );
        let ports = edited.ports();
        match kind {
            Kind::Gate(_) => edited.gate_options.size = GateSize::Wide,
            Kind::Parity(_) => edited.parity.size = GateSize::Wide,
            _ => edited.bus.size = GateSize::Wide,
        }
        assert_eq!(
            logic,
            (
                edited.gate_logic(),
                edited.parity_logic(),
                edited.controlled_logic()
            )
        );
        assert_ne!(ports, edited.ports());
        c.replace_component(edited);
        // Unchanged logic still needs a new topology when terminals move.
        assert!(sparse.synchronize(&c));
        assert!(compiled.synchronize(&c));
        crate::budget::without_acceleration(|| sparse.settle()).unwrap();
        compiled.settle().unwrap();
        assert_eq!(compiled.port_value(id, 0), sparse.port_value(id, 0));
    }
}

#[test]
fn electrical_edits_invalidate_plans_while_visual_edits_preserve_state() {
    let mut c = Circuit::default();
    let input = add(&mut c, Kind::Pin, 4);
    let gate = chain(&mut c, input, 2);
    let mut sim = Simulator::default();
    sim.synchronize(&c);
    sim.set_input(input, 5);
    sim.settle().unwrap();
    assert_eq!(sim.port_value(gate, 0), Some(Value::known(4, 5)));
    let mut edited = c.component(gate).unwrap().clone();
    edited.kind = Kind::Gate(Gate::Not);
    c.replace_component(edited);
    sim.synchronize(&c);
    sim.settle().unwrap();
    assert_eq!(sim.port_value(gate, 0), Some(Value::known(4, 10)));
    // A new text item changes component indexing without invalidating electricity.
    let text = Component::new(Kind::Text, Point::new(700, 800));
    let text = c.add_component(text);
    c.components.rotate_right(1);
    assert_eq!(c.components[0].id, text);
    assert!(!sim.synchronize(&c));
    sim.settle().unwrap();
    assert_eq!(sim.port_value(gate, 0), Some(Value::known(4, 10)));
    let mut c = Circuit::default();
    let rom = add(&mut c, Kind::Rom, 4);
    for p in [1, 2] {
        driven(&mut c, (rom, p));
    }
    for number in [3, 12] {
        let mut edited = c.component(rom).unwrap().clone();
        edited.memory.contents.set(0, number);
        c.replace_component(edited);
        sim.synchronize(&c);
        sim.settle().unwrap();
        assert_eq!(sim.port_value(rom, 0), Some(Value::known(4, number)));
    }
}

#[test]
fn cached_outputs_are_rematerialized_after_input_changes_and_reset() {
    let mut c = Circuit::default();
    let input = add(&mut c, Kind::Pin, 1);
    let first = chain(&mut c, input, 1);
    let last = chain(&mut c, first, 4);
    let mut sim = Simulator::default();
    sim.synchronize(&c);
    sim.settle().unwrap();
    sim.set_input(input, 1);
    sim.settle().unwrap();
    sim.set_input(input, 0);
    assert_eq!(sim.port_value(first, 0), Some(Value::known(1, 1)));
    sim.settle().unwrap();
    for id in [first, last] {
        assert_eq!(sim.port_value(id, 0), Some(Value::known(1, 0)));
    }
    assert_eq!(sim.pending_count(), 0);
    sim.reset();
    sim.settle().unwrap();
    assert_eq!(sim.port_value(last, 0), Some(Value::known(1, 0)));
}

#[test]
fn stable_sampling_skips_idle_state_and_recovers_after_edges_reset_and_reindexing() {
    let mut c = Circuit::default();
    let mut ffs = vec![];
    for _ in 0..64 {
        ffs.push(add(&mut c, Kind::FlipFlop(FlipFlop::D), 1));
    }
    let active = ffs[31];
    let data = driven(&mut c, (active, 3));
    let clock = driven(&mut c, (active, 2));
    let unrelated = add(&mut c, Kind::Pin, 1);
    chain(&mut c, unrelated, 8);
    let mut sim = Simulator::default();
    sim.synchronize(&c);
    assert!(sim.settle().unwrap().sampled_components >= 64);
    let report = sim.settle().unwrap();
    assert_eq!(
        (report.evaluated_instructions, report.sampled_components),
        (0, 0)
    );
    sim.set_input(unrelated, 1);
    let report = sim.settle().unwrap();
    assert_eq!(
        (report.evaluated_instructions, report.sampled_components),
        (8, 0)
    );
    sim.set_input(data, 1);
    assert_eq!(sim.settle().unwrap().sampled_components, 1);
    // Reindexing state entries must not invalidate topology-based dirty membership.
    add(&mut c, Kind::Text, 1);
    c.components.rotate_right(1);
    assert!(!sim.synchronize(&c));
    sim.set_input(clock, 1);
    assert_eq!(sim.settle().unwrap().sampled_components, 2);
    for id in ffs {
        assert_eq!(stored(&sim, id), u32::from(id == active));
    }
    sim.set_input(clock, 0);
    assert_eq!(sim.settle().unwrap().sampled_components, 1);
    sim.reset();
    assert!(sim.settle().unwrap().sampled_components >= 64);
    assert_eq!(stored(&sim, active), 0);
}

#[test]
fn selective_state_sampling_matches_full_sampling_over_sparse_four_state_stimuli() {
    let mut c = Circuit::default();
    let mut ids = vec![];
    let mut pins = vec![];
    for kind in [
        Kind::FlipFlop(FlipFlop::D),
        Kind::Register,
        Kind::Counter,
        Kind::ShiftRegister,
        Kind::Random,
    ] {
        let id = add(
            &mut c,
            kind,
            if matches!(kind, Kind::FlipFlop(_)) {
                1
            } else {
                4
            },
        );
        let mut comp = c.component(id).unwrap().clone();
        comp.sequential.random_seed = 17;
        c.replace_component(comp.clone());
        for port in 0..comp.ports().len() {
            if !comp.drives_port(port) {
                let pin = driven(&mut c, (id, port));
                pins.push((pin, comp.port_width(port).unwrap()));
            }
        }
        ids.push(id);
    }
    let mut fast = Simulator::default();
    let mut full = Simulator::default();
    fast.synchronize(&c);
    full.synchronize(&c);
    full.prepare_stable().unwrap();
    let mut seed = 0x8912_3456u32;
    for i in 0..512 {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let (pin, width) = pins[seed as usize % pins.len()];
        let bit = [Bit::Zero, Bit::One, Bit::Unknown, Bit::Error][i % 4];
        for sim in [&mut fast, &mut full] {
            sim.external_input(pin, Value::filled(width, bit));
        }
        fast.settle().unwrap();
        for round in 0..PROPAGATION_LIMIT {
            full.stable_combinational_pass();
            full.schedule_storage(None);
            if full.pending_count() == 0 {
                break;
            }
            assert!(round + 1 < PROPAGATION_LIMIT);
        }
        for &(id, port) in &fast.network.drivers {
            assert_eq!(fast.drive_value(id, port), full.drive_value(id, port));
        }
        assert_eq!(fast.values, full.values);
        for &id in &ids {
            assert_eq!(fast.stored_value(id), full.stored_value(id));
        }
    }
}

#[test]
fn cancelled_and_replaced_dense_writes_match_compact_materialization() {
    let mut c = Circuit::default();
    let input = add(&mut c, Kind::Pin, 32);
    let output = chain(&mut c, input, 6);
    let mut fast = Simulator::default();
    let mut compact = Simulator::default();
    for sim in [&mut fast, &mut compact] {
        sim.synchronize(&c);
    }
    let compare = |a: &mut Simulator, b: &mut Simulator| {
        assert_eq!(
            a.settle(),
            crate::budget::without_acceleration(|| b.settle())
        );
        assert!(a.dense.is_some());
        assert!(b.dense.is_none());
        assert_eq!(a.steps(), b.steps());
        assert_eq!(a.values, b.values);
        for &(id, index) in &a.network.drivers {
            assert_eq!(a.drive_value(id, index), b.drive_value(id, index));
        }
    };
    compare(&mut fast, &mut compact);
    for sim in [&mut fast, &mut compact] {
        sim.set_input(input, 1);
        sim.set_input(input, 0);
        assert_eq!(sim.pending_count(), 0);
    }
    compare(&mut fast, &mut compact);
    for sim in [&mut fast, &mut compact] {
        sim.set_input(input, 1);
        sim.set_input(input, 0);
        sim.set_input(input, 1 << 31);
        assert_eq!(sim.pending_count(), 1);
        assert_eq!(sim.drive_value(input, 0), Some(Value::known(32, 0)));
    }
    compare(&mut fast, &mut compact);
    for sim in [&mut fast, &mut compact] {
        assert_eq!(sim.drive_value(output, 0), Some(Value::known(32, 1 << 31)));
        sim.set_input(input, 3);
        assert_eq!(sim.pending_count(), 1);
        assert_eq!(sim.drive_value(output, 0), Some(Value::known(32, 1 << 31)));
    }
    compare(&mut fast, &mut compact);
    assert_eq!(fast.drive_value(output, 0), Some(Value::known(32, 3)));

    // Releasing the layout must preserve both the committed evaluator
    // output and the final pending drive after cancellation and replacement.
    for sim in [&mut fast, &mut compact] {
        sim.set_input(input, 0);
        sim.set_input(input, 3);
        sim.set_input(input, u32::MAX);
    }
    fast.release_dense();
    assert_eq!(fast.drives, compact.drives);
    assert_eq!(fast.pending, compact.pending);
    assert_eq!(fast.settle(), compact.settle());
    assert_eq!(fast.values, compact.values);
    assert_eq!(
        fast.drive_value(output, 0),
        Some(Value::known(32, u32::MAX))
    );
}
