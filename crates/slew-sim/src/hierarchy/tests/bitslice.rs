use super::super::*;
use crate::{Bit, combinational::CombinationalModel};
use slew_core::{
    Arithmetic, Component, Extension, Gate, Parity, ParityOutput, PlaInput, Plexer, Point, Pull,
    Shift,
};

fn expose(project: &mut Project, component: Component) {
    let circuit = &mut project.main_circuit_mut().circuit;
    for (i, point) in component.ports().into_iter().enumerate() {
        let mut pin = Component::new(Kind::Pin, point);
        pin.bits = component.port_width(i).unwrap();
        pin.output = component.drives_port(i);
        circuit.add_component(pin);
    }
    circuit.add_component(component);
}

fn compare(project: &Project) {
    let template =
        CompiledTemplate::new(Arc::new(project.clone()), project.main, &Default::default())
            .unwrap();
    let model = CombinationalModel::from_template(&template).unwrap();
    assert!(!model.outputs().is_empty());
    let mut evaluator = model.evaluator();
    let mut sim = ProjectSimulator::from_template(template, Default::default()).unwrap();
    let four = [Bit::Zero, Bit::One, Bit::Unknown, Bit::Error];
    let mut random = 0x8413_aed1u32;
    for count in [64, 7] {
        let columns: Vec<Vec<_>> = model
            .inputs()
            .iter()
            .map(|pin| {
                (0..count)
                    .map(|row| {
                        Value::from_bits((0..pin.bits).map(|_| {
                            random ^= random << 13;
                            random ^= random >> 17;
                            random ^= random << 5;
                            match row {
                                0..=3 => four[row],
                                4..=31 => four[(random & 1) as usize],
                                _ => four[(random & 3) as usize],
                            }
                        }))
                    })
                    .collect()
            })
            .collect();
        let refs: Vec<_> = columns.iter().map(Vec::as_slice).collect();
        for (lane, row) in evaluator.eval_batch(&refs, count).iter().enumerate() {
            for (pin, column) in model.inputs().iter().zip(&columns) {
                sim.states
                    .get_mut(&[][..])
                    .unwrap()
                    .sim
                    .set_input_value(pin.id, column[lane]);
            }
            sim.settle().unwrap();
            assert_eq!(row.len(), model.outputs().len());
            for (pin, v) in model.outputs().iter().zip(row) {
                let scalar = sim.view(&[]).unwrap().port_value(pin.id, 0).unwrap();
                assert_eq!(
                    v.binary(),
                    scalar.binary(),
                    "lane {lane}, pin {}, {:?}",
                    pin.id,
                    project
                        .main_circuit()
                        .circuit
                        .components
                        .last()
                        .unwrap()
                        .kind
                );
            }
        }
    }
}

#[test]
fn mixed_four_state_batches_match_stable_kernels() {
    let component = |kind| {
        let mut c = Component::new(kind, Point::new(400, 400));
        c.bits = 7;
        c
    };
    let check = |c| {
        let mut p = Project::default();
        expose(&mut p, c);
        compare(&p);
    };
    for gate in Gate::ALL {
        for odd in [false, true] {
            let mut c = component(Kind::Gate(gate));
            if !gate.unary() {
                c.gate_options.inputs = 3;
                c.gate_options.negated = 2;
            }
            c.gate_options.xor_odd = odd;
            check(c);
        }
    }
    for parity in [Parity::Even, Parity::Odd] {
        for output in ParityOutput::ALL {
            let mut c = component(Kind::Parity(parity));
            c.parity.output = output;
            c.parity.negated = 1;
            check(c);
        }
    }
    for kind in Arithmetic::ALL {
        let mut c = component(Kind::Arithmetic(kind));
        match kind {
            Arithmetic::Shifter => {
                for shift in Shift::ALL {
                    c.arithmetic.shift = shift;
                    check(c.clone());
                }
            }
            Arithmetic::Comparator => {
                for signed in [true, false] {
                    c.arithmetic.signed = signed;
                    check(c.clone());
                }
            }
            _ => {
                c.bits = 32;
                check(c);
            }
        }
    }
    for kind in Plexer::ALL
        .into_iter()
        .filter(|k| *k != Plexer::DisplayDecoder)
    {
        for enable in [false, true] {
            let mut c = component(Kind::Plexer(kind));
            c.plexing.enable = enable;
            c.plexing.select_bits = 2;
            c.plexing.group_bits = 3;
            c.plexing.disabled_zero = enable;
            c.plexing.three_state = enable;
            c.plexing.no_input_zero = enable;
            check(c);
        }
    }
    for extension in Extension::ALL {
        let mut c = component(Kind::BitExtender);
        c.extension = extension;
        c.input_bits = 3;
        check(c);
    }
    for kind in [
        Kind::Transistor,
        Kind::TransmissionGate,
        Kind::ControlledInverter,
        Kind::ControlledBuffer,
        Kind::Constant,
    ] {
        check(component(kind));
    }
    let mut rom = component(Kind::Rom);
    rom.memory.address_bits = 2;
    rom.memory.contents.set(0, 13);
    check(rom);
    let mut pla = component(Kind::PlaRom);
    pla.bits = 4;
    pla.pla.set_input(0, 1, PlaInput::Direct);
    pla.pla.set_output(0, 2, true);
    check(pla);
}

#[test]
fn direct_floating_contention_pulls_and_splitter_match_stable() {
    let mut p = Project::default();
    let c = &mut p.main_circuit_mut().circuit;
    let mut splitter = Component::new(Kind::Splitter, Point::new(300, 300));
    splitter.bits = 4;
    splitter.splitter.fanout = 2;
    splitter.splitter.mapping = [None; 32];
    splitter.splitter.mapping[..4].copy_from_slice(&[Some(0), Some(0), Some(1), Some(1)]);
    let ports = splitter.ports();
    c.add_component(splitter);
    for (point, bits, output) in [
        (ports[0], 4, false),
        (ports[1], 2, false),
        (ports[1], 2, true),
        (ports[1], 2, true),
        (ports[2], 2, true),
        (Point::ZERO, 1, true),
    ] {
        let mut pin = Component::new(Kind::Pin, point);
        pin.bits = bits;
        pin.output = output;
        c.add_component(pin);
    }
    let mut pull = Component::new(Kind::PullResistor, ports[1]);
    pull.bus.pull = Pull::One;
    c.add_component(pull);
    compare(&p);
}

#[test]
fn nested_inlined_and_floating_bridge_outputs_match_stable() {
    let mut p = Project::default();
    let (inv, _, _) = super::inverter(&mut p, "inv", 4);
    let wrapper = p.add("wrapper".into()).unwrap();
    let root = p.main;
    p.main = wrapper;
    let child = p.instance(inv, Point::new(200, 200)).unwrap();
    expose(&mut p, child);
    p.main = root;
    let child = p.instance(wrapper, Point::new(400, 400)).unwrap();
    expose(&mut p, child);
    compare(&p);
    p.circuit_mut(inv).unwrap().circuit.wires.clear();
    compare(&p);
}

#[test]
fn feedback_and_width_mismatches_cannot_enter_the_batch_program() {
    for (feedback, reason) in [(true, "Feedback"), (false, "WidthMismatch")] {
        let mut project = Project::default();
        let c = &mut project.main_circuit_mut().circuit;
        let gate = Component::new(Kind::Gate(Gate::Not), Point::new(100, 100));
        let ports = gate.ports();
        c.add_component(gate);
        if feedback {
            c.add_wire(ports[0], ports[1]);
        } else {
            let mut pin = Component::new(Kind::Pin, ports[0]);
            pin.bits = 2;
            c.add_component(pin);
        }
        let failure = CombinationalModel::compile(&project, project.main)
            .err()
            .unwrap();
        assert!(failure.to_string().contains(reason), "{failure}");
        let mut sim = ProjectSimulator::default();
        sim.synchronize(&project, project.main);
        sim.prepare().unwrap();
        let error = schedule::Schedule::flatten(&sim).err().unwrap();
        assert!(error.to_string().contains(reason), "{error}");
    }
}

#[test]
fn pulled_splitter_slices_match_stable_in_all_lanes() {
    for width in [1, 8, 16, 32] {
        for pull in [Pull::Zero, Pull::One, Pull::Error] {
            let mut project = Project::default();
            let c = &mut project.main_circuit_mut().circuit;
            let mut splitter = Component::new(Kind::Splitter, Point::new(300, 300));
            splitter.bits = 32;
            splitter.splitter.fanout = 2;
            splitter.splitter.mapping = [None; 32];
            splitter.splitter.mapping[32 - width..].fill(Some(0));
            let mut input = Component::new(Kind::Pin, splitter.ports()[0]);
            input.bits = 32;
            let mut output = Component::new(Kind::Pin, splitter.ports()[1]);
            output.bits = width as u8;
            output.output = true;
            let mut resistor = Component::new(Kind::PullResistor, output.position);
            resistor.bus.pull = pull;
            for component in [splitter, input, output, resistor] {
                c.add_component(component);
            }
            compare(&project);
        }
    }
}
