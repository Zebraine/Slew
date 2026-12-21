use super::super::*;
use super::support::{FOUR, component, fixture, link};
use slew_core::{Component, Gate, Kind, Point, Pull};

fn pull(c: &mut Circuit, point: Point, value: Pull) {
    let mut r = Component::new(Kind::PullResistor, point);
    r.bus.pull = value;
    c.add_component(r);
}

fn compare(sparse: &Simulator, stable: &mut Simulator, evaluator: &mut Evaluator) {
    assert_eq!(sparse.pending_count(), 0);
    evaluator
        .evaluate_cached(|(id, port)| sparse.drive_value(id, port))
        .unwrap();
    for ((id, port), value) in evaluator.values() {
        assert_eq!(Some(value), sparse.drive_value(id, port));
    }
    let incremental: Vec<_> = evaluator.values().collect();
    evaluator
        .evaluate(|(id, port)| sparse.drive_value(id, port))
        .unwrap();
    assert_eq!(incremental, evaluator.values().collect::<Vec<_>>());
    stable.settle().unwrap();
    for &(id, port) in &sparse.network.drivers {
        assert_eq!(sparse.drive_value(id, port), stable.drive_value(id, port));
    }
    assert_eq!(sparse.values, stable.values);
    let diagnostics = |sim: &Simulator| {
        sim.diagnostics()
            .into_iter()
            .map(|d| (d.problem, d.components, d.wires))
            .collect::<Vec<_>>()
    };
    assert_eq!(diagnostics(sparse), diagnostics(stable));
    assert_eq!(stable.pending_count(), 0);
}

#[test]
fn shared_drivers_and_conflicting_pulls_match_four_state_resolution() {
    for width in [1, 4, 32] {
        for pulls in [
            vec![],
            vec![Pull::Zero],
            vec![Pull::One],
            vec![Pull::Error],
            vec![Pull::Zero, Pull::One],
            vec![Pull::Zero, Pull::Error],
        ] {
            let (mut c, gate, first) = fixture(component(Kind::Gate(Gate::Buffer), width));
            let position = c.component(first[0].0).unwrap().position;
            let mut pin = Component::new(Kind::Pin, position);
            pin.bits = width;
            let second = c.add_component(pin);
            for value in pulls {
                pull(&mut c, position, value);
            }
            let plan = CompiledCircuit::new(&c);
            assert_eq!(plan.stats().nodes, 1);
            let mut evaluator = plan.evaluator();
            let mut sparse = Simulator::default();
            let mut stable = Simulator::default();
            sparse.synchronize(&c);
            stable.synchronize(&c);
            for a in 0..4 {
                for b in 0..4 {
                    let left = Value::from_bits((0..width).map(|i| FOUR[(a + usize::from(i)) % 4]));
                    let right =
                        Value::from_bits((0..width).map(|i| FOUR[(b + usize::from(i)) % 4]));
                    for sim in [&mut sparse, &mut stable] {
                        sim.external_input(first[0].0, left);
                        sim.external_input(second, right);
                    }
                    crate::budget::without_acceleration(|| sparse.settle()).unwrap();
                    compare(&sparse, &mut stable, &mut evaluator);
                    assert_eq!(stable.port_value(gate, 0), sparse.port_value(gate, 1));
                }
            }
        }
    }
}

#[test]
fn folded_bus_values_and_output_pulls_do_not_become_component_drives() {
    let (mut c, controlled, inputs) = fixture(component(Kind::ControlledBuffer, 4));
    let position = c_position(&c, controlled, 0);
    pull(&mut c, position, Pull::One);
    let mut buffer = component(Kind::Gate(Gate::Buffer), 4);
    buffer.position.x += 400;
    let buffer = c.add_component(buffer);
    link(&mut c, (controlled, 0), (buffer, 1), "resolved-output");
    let plan = CompiledCircuit::new(&c);
    let mut evaluator = plan.evaluator();
    let mut sparse = Simulator::default();
    let mut stable = Simulator::default();
    sparse.synchronize(&c);
    stable.synchronize(&c);
    for enable in [0, 1, 0, 1] {
        for sim in [&mut sparse, &mut stable] {
            sim.set_input(inputs[0].0, 5);
            sim.set_input(inputs[1].0, enable);
        }
        crate::budget::without_acceleration(|| sparse.settle()).unwrap();
        compare(&sparse, &mut stable, &mut evaluator);
        assert_eq!(
            stable.drive_value(controlled, 0),
            Some(if enable == 0 {
                Value::filled(4, Bit::Unknown)
            } else {
                Value::known(4, 5)
            })
        );
        assert_eq!(
            stable.port_value(controlled, 0),
            Some(Value::known(4, if enable == 0 { 15 } else { 5 }))
        );
        assert_eq!(
            stable.drive_value(buffer, 0),
            stable.port_value(controlled, 0)
        );
    }
    // Replace boundaries with constants, then change the pull: folding and edit
    // invalidation must keep a released raw drive separate from its resolved bus.
    for &(id, _) in &inputs {
        let mut constant = c.component(id).unwrap().clone();
        constant.kind = Kind::Constant;
        constant.constant = 0;
        c.replace_component(constant);
    }
    for value in [Pull::One, Pull::Zero, Pull::Error] {
        let id = c
            .components
            .iter()
            .find(|c| c.kind == Kind::PullResistor)
            .unwrap()
            .id;
        let mut changed = c.component(id).unwrap().clone();
        changed.bus.pull = value;
        c.replace_component(changed);
        let plan = CompiledCircuit::new(&c);
        assert_eq!(plan.stats().instructions, 0);
        let mut evaluator = plan.evaluator();
        sparse.synchronize(&c);
        stable.synchronize(&c);
        crate::budget::without_acceleration(|| sparse.settle()).unwrap();
        compare(&sparse, &mut stable, &mut evaluator);
        assert_eq!(
            evaluator.value((controlled, 0)),
            Some(Value::filled(4, Bit::Unknown))
        );
        assert_eq!(
            evaluator.value((buffer, 0)),
            Some(Value::filled(4, crate::bus::pull_bit(value)))
        );
    }
}

fn c_position(c: &Circuit, id: slew_core::Id, port: usize) -> Point {
    c.component(id).unwrap().ports()[port]
}

#[test]
fn shorted_source_bits_and_splitter_pulls_keep_distinct_dependencies() {
    let mut c = Circuit::default();
    let mut pin = Component::new(Kind::Pin, Point::ZERO);
    pin.bits = 32;
    let pin = c.add_component(pin);
    let mut split = Component::new(Kind::Splitter, Point::new(600, 500));
    split.bits = 32;
    split.splitter.fanout = 2;
    split.splitter.mapping = [None; 32];
    split.splitter.mapping[0] = Some(0);
    split.splitter.mapping[31] = Some(1);
    let split = c.add_component(split);
    link(&mut c, (pin, 0), (split, 0), "bus");
    link(&mut c, (split, 1), (split, 2), "short");
    let position = c_position(&c, split, 1);
    pull(&mut c, position, Pull::One);
    let buffer = c.add_component(component(Kind::Gate(Gate::Buffer), 1));
    link(&mut c, (split, 1), (buffer, 1), "short");
    let mut evaluator = CompiledCircuit::new(&c).evaluator();
    let mut sparse = Simulator::default();
    let mut stable = Simulator::default();
    sparse.synchronize(&c);
    stable.synchronize(&c);
    for lo in FOUR {
        for hi in FOUR {
            let value = Value::from_bits((0..32).map(|i| {
                if i == 0 {
                    lo
                } else if i == 31 {
                    hi
                } else {
                    Bit::Zero
                }
            }));
            for sim in [&mut sparse, &mut stable] {
                sim.external_input(pin, value);
            }
            crate::budget::without_acceleration(|| sparse.settle()).unwrap();
            compare(&sparse, &mut stable, &mut evaluator);
            if lo == Bit::Zero && hi == Bit::One {
                assert_ne!(sparse.drive_value(pin, 0), sparse.port_value(pin, 0));
            }
            assert_eq!(
                evaluator.value((buffer, 0)).unwrap().bit(0),
                sparse.port_value(split, 0).unwrap().bit(31)
            );
        }
    }
}

#[test]
fn uniform_slices_match_per_bit_resolution_and_reject_irregular_runs() {
    use crate::combinational::{InputBit, Source};

    let slots = BTreeMap::from([((1, 0), 0), ((2, 0), 1)]);
    let compile =
        |input: &Input| Read::compile(input, &slots, &[false; 2], &[Packed::known(32, 0); 2]);
    let run = |start: u8, width: u8, pull| Input {
        port: (3, 1),
        connected: true,
        bits: (start..start + width)
            .map(|bit| InputBit {
                sources: vec![Source { port: (1, 0), bit }],
                pull,
            })
            .collect(),
    };
    for (start, width) in [(31, 1), (3, 8), (16, 16), (0, 32)] {
        for pull in FOUR {
            let read = compile(&run(start, width, pull));
            if pull != Bit::Unknown {
                assert!(matches!(read, Read::ResolvedSlice(0, s, w, p)
                    if (s, w, p) == (start, width, pull)));
            }
            for phase in 0..4 {
                let drive = Packed::gather((0..32).map(|i| FOUR[(i + phase) % 4]));
                let expected = Packed::gather((start..start + width).map(|bit| {
                    BitRead::Resolved(Box::new([BitRead::Slot(0, bit)]), pull).get(&[drive])
                }));
                assert_eq!(read.get(&[drive]), expected);
            }
        }
    }

    let regular = run(0, 8, Bit::One);
    let mut mixed = regular.clone();
    mixed.bits[4].pull = Bit::Zero;
    let mut sparse = regular.clone();
    sparse.bits[4].sources[0].bit = 17;
    let mut switched = regular.clone();
    switched.bits[4].sources[0].port = (2, 0);
    let mut shared = regular;
    shared.bits[4].sources.push(Source {
        port: (2, 0),
        bit: 4,
    });
    for input in [mixed, sparse, switched, shared, run(25, 8, Bit::One)] {
        assert!(matches!(compile(&input), Read::Gather(_)));
    }
}

#[test]
fn pulled_high_byte_ignores_unrelated_changes_but_tracks_unknown_and_error() {
    let mut c = Circuit::default();
    let mut splitter = Component::new(Kind::Splitter, Point::new(600, 500));
    splitter.bits = 32;
    splitter.splitter.fanout = 2;
    splitter.splitter.mapping = [Some(0); 32];
    splitter.splitter.mapping[24..].fill(Some(1));
    let mut pin = Component::new(Kind::Pin, splitter.ports()[0]);
    pin.bits = 32;
    c.add_component(pin);
    pull(&mut c, splitter.ports()[2], Pull::One);
    let split = c.add_component(splitter);
    let gate = c.add_component(component(Kind::Gate(Gate::Buffer), 8));
    link(&mut c, (split, 2), (gate, 1), "upper");
    let plan = CompiledCircuit::new(&c);
    assert!(matches!(
        plan.0.instructions[0].inputs[0].1,
        Read::ResolvedSlice(_, 24, 8, Bit::One)
    ));
    let mut eval = plan.evaluator();
    for (drive, expected, count) in [
        (Value::known(32, 0), Value::known(8, 0), 1),
        (Value::known(32, 0x00ff_ffff), Value::known(8, 0), 0),
        (Value::known(32, 0x81ff_ffff), Value::known(8, 0x81), 1),
        (Value::filled(32, Bit::Unknown), Value::known(8, 255), 1),
        (
            Value::filled(32, Bit::Error),
            Value::filled(8, Bit::Error),
            1,
        ),
    ] {
        eval.evaluate_cached(|_| Some(drive)).unwrap();
        assert_eq!(eval.stats().unwrap().instructions, count);
        assert_eq!(eval.value((gate, 0)), Some(expected));
    }
}
