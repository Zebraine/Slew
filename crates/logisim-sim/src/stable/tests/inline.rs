use super::support::*;
use crate::{Bit, Problem, ProjectSimulator, Value};
use logisim_core::{Circuit, Component, Id, Kind, Point, Project, Pull};

fn output(c: &mut Circuit, source: (Id, usize)) -> Id {
    let mut pin = Component::new(Kind::Pin, Point::new(5000, 2000));
    pin.bits = c.component(source.0).unwrap().port_width(source.1).unwrap();
    pin.output = true;
    let id = c.add_component(pin);
    link(c, source, (id, 0));
    id
}

fn compare(a: &ProjectSimulator, b: &ProjectSimulator, paths: &[&[Id]]) {
    for &path in paths {
        let x = a.view(path).unwrap();
        let y = b.view(path).unwrap();
        for &(id, port) in x.network.ports.keys() {
            assert_eq!(
                x.port_value(id, port),
                y.port_value(id, port),
                "{path:?} {id}/{port}"
            );
            assert_eq!(x.drive_value(id, port), y.drive_value(id, port));
        }
        for (&id, &value) in &x.inputs {
            assert_eq!(Some(value), y.input(id));
        }
        let issues = |s: &ProjectSimulator| {
            s.diagnostics(path)
                .into_iter()
                .map(|d| (d.problem, d.components, d.wires))
                .collect::<Vec<_>>()
        };
        assert_eq!(issues(a), issues(b));
    }
}

#[test]
fn nested_rom_splitter_and_hidden_conflicts_match_bridges_and_events() {
    let mut p = Project::default();
    let root = p.main;
    let leaf = p.add("lookup".into()).unwrap();
    let c = &mut p.circuit_mut(leaf).unwrap().circuit;
    let mut split = Component::new(Kind::Splitter, Point::new(100, 100));
    split.splitter.fanout = 2;
    split.bits = 4;
    split.splitter.distribute(4, false);
    let mut pull = Component::new(Kind::PullResistor, split.ports()[1]);
    pull.bus.pull = Pull::One;
    c.add_component(pull);
    c.add_component(Component::new(Kind::Probe, split.ports()[2]));
    let split = c.add_component(split);
    let address = driven(c, (split, 0));
    let low = add(c, Kind::Ground, 2);
    link(c, (low, 0), (split, 2));
    let mut rom = Component::new(Kind::Rom, Point::new(1800, 300));
    rom.memory.address_bits = 2;
    for i in 0..4 {
        rom.memory.contents.set(i, 0xa0 + i);
    }
    let rom = c.add_component(rom);
    link(c, (split, 1), (rom, 1));
    let data = output(c, (rom, 0));
    let middle = p.add("wrapper".into()).unwrap();
    let (inner, pins) = instance(&mut p, leaf, middle, Point::new(100, 100));
    let port = |pin| (inner, pins.iter().find(|p| p.0 == pin).unwrap().1);
    let c = &mut p.circuit_mut(middle).unwrap().circuit;
    let input = driven(c, port(address));
    output(c, port(data));
    let (outer, pins) = instance(&mut p, middle, root, Point::new(100, 100));
    let c = &mut p.main_circuit_mut().circuit;
    let pin = driven(c, (outer, pins.iter().find(|p| p.0 == input).unwrap().1));
    let other = driven(c, (pin, 0));
    for c in &mut c.components {
        if c.kind == Kind::Pin {
            c.pin.three_state = true;
        }
    }
    // An isolated button forces the same electrical logic onto real bridges.
    let mut control = p.clone();
    add(
        &mut control.circuit_mut(leaf).unwrap().circuit,
        Kind::Button,
        1,
    );
    let mut fast = ProjectSimulator::default();
    let mut bridged = ProjectSimulator::default();
    let mut event = ProjectSimulator::default();
    fast.synchronize(&p, root);
    bridged.synchronize(&control, root);
    event.synchronize(&p, root);
    let leaf_path = [outer, inner];
    let paths: &[&[Id]] = &[&[], &[outer], &leaf_path];
    for (a, b, expected) in [
        (None, None, Some(0xa3)),
        (Some(0), None, Some(0xa0)),
        (Some(1), Some(1), Some(0xa1)),
        (Some(1), Some(0), None),
        (Some(6), None, Some(0xa2)),
    ] {
        for sim in [&mut fast, &mut bridged, &mut event] {
            for (id, value) in [(pin, a), (other, b)] {
                if let Some(value) = value {
                    sim.set_input(id, value);
                } else {
                    sim.set_input_unknown_at(&[], id);
                }
            }
        }
        let report = fast.settle_compiled().unwrap();
        assert_eq!(
            (report.inlined_instances, report.combinational_passes),
            (2, 1)
        );
        let reference = bridged.settle_compiled().unwrap();
        assert_eq!(
            (reference.inlined_instances, reference.combinational_passes),
            (0, 1)
        );
        event.advance(128);
        assert!(event.is_settled());
        let actual = fast.view(&leaf_path).unwrap().port_value(data, 0).unwrap();
        assert_eq!(actual.number(), expected);
        compare(&fast, &bridged, paths);
        compare(&fast, &event, paths);
    }
    // The high branch has a conflict that never reaches the ROM output.
    assert!(fast.view(&[]).unwrap().diagnostics().is_empty());
    assert!(
        fast.diagnostics(&[])
            .iter()
            .any(|d| d.problem == Problem::ErrorSignal && d.components == [outer])
    );
    let saved = fast.checkpoint().unwrap();
    let fork = ProjectSimulator::from_checkpoint(&saved, Default::default()).unwrap();
    compare(&fork, &event, paths);
    fast.set_input(pin, 0);
    fast.advance(128);
    assert_eq!(
        fast.view(&leaf_path).unwrap().port_value(data, 0),
        Some(Value::known(8, 0xa0))
    );
    fast.restore(&saved).unwrap();
    compare(&fast, &event, paths);
    let c = &mut p.circuit_mut(leaf).unwrap().circuit;
    c.components
        .iter_mut()
        .find(|c| c.id == rom)
        .unwrap()
        .memory
        .contents
        .set(2, 0x55);
    assert!(fast.synchronize(&p, root));
    fast.settle_compiled().unwrap();
    assert_eq!(
        fast.view(&leaf_path).unwrap().port_value(data, 0),
        Some(Value::known(8, 0x55))
    );
    fast.reset();
    fast.settle_compiled().unwrap();
    assert_eq!(
        fast.view(&leaf_path).unwrap().input(address),
        Some(Value::filled(4, Bit::Unknown))
    );
}

#[test]
fn independent_port_paths_allow_parent_logic_between_child_outputs() {
    let mut p = Project::default();
    let root = p.main;
    let child = p.add("independent".into()).unwrap();
    let c = &mut p.circuit_mut(child).unwrap().circuit;
    let a = add(c, Kind::Pin, 1);
    let b = add(c, Kind::Pin, 1);
    let x = output_pin(c);
    let mut y = Component::new(Kind::Pin, Point::new(5000, 2100));
    y.output = true;
    let y = c.add_component(y);
    link(c, (a, 0), (x, 0));
    link(c, (b, 0), (y, 0));
    let (id, pins) = instance(&mut p, child, root, Point::new(100, 100));
    let port = |pin| (id, pins.iter().find(|p| p.0 == pin).unwrap().1);
    let c = &mut p.main_circuit_mut().circuit;
    let input = driven(c, port(a));
    let inv = add(c, Kind::Gate(logisim_core::Gate::Not), 1);
    link(c, port(x), (inv, 1));
    link(c, (inv, 0), port(b));
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, root);
    for bit in [0, 1, 0] {
        sim.set_input(input, bit);
        assert_eq!(sim.settle_compiled().unwrap().inlined_instances, 1);
        assert_eq!(
            sim.view(&[id]).unwrap().port_value(y, 0),
            Some(Value::known(1, 1 - bit))
        );
    }
}

#[test]
fn deep_expansion_stops_at_the_budget_and_retains_all_paths() {
    let mut p = Project::default();
    let mut parent = p.main;
    let mut path = vec![];
    for depth in 0..18 {
        let next = p.add(format!("level{depth}")).unwrap();
        path.push(instance(&mut p, next, parent, Point::ZERO).0);
        parent = next;
    }
    let leaf = &mut p.circuit_mut(parent).unwrap().circuit;
    let power = add(leaf, Kind::Power, 1);
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, p.main);
    let report = sim.settle_compiled().unwrap();
    assert_eq!(report.instances, 19);
    assert_eq!(report.inlined_instances, 16);
    assert_eq!(
        sim.view(&path).unwrap().port_value(power, 0),
        Some(Value::known(1, 1))
    );
}

#[test]
fn ram_read_reaches_the_parent_before_the_same_pass_sample() {
    let mut p = Project::default();
    let root = p.main;
    let child = p.add("memory".into()).unwrap();
    let c = &mut p.circuit_mut(child).unwrap().circuit;
    let ram = add(c, Kind::Ram, 8);
    let address = driven(c, (ram, 1));
    let data = output(c, (ram, 0));
    let (id, pins) = instance(&mut p, child, root, Point::new(100, 100));
    let port = |pin| (id, pins.iter().find(|p| p.0 == pin).unwrap().1);
    let c = &mut p.main_circuit_mut().circuit;
    let pin = driven(c, port(address));
    let observed = output(c, port(data));
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, root);
    sim.set_memory_word(&[id], ram, 1, 0xa5);
    sim.settle_compiled().unwrap();
    sim.set_input(pin, 1);
    let report = sim.step_compiled().unwrap();
    assert_eq!((report.inlined_instances, report.state_samples), (0, 1));
    assert!(sim.is_settled());
    assert_eq!(
        sim.view(&[]).unwrap().port_value(observed, 0),
        Some(Value::known(8, 0xa5))
    );
}

#[test]
fn shared_hidden_source_publishes_each_parent_driver_on_incremental_updates() {
    let mut p = Project::default();
    let root = p.main;
    let (child, input, output) = buffered_child(&mut p, 1);
    let c = &mut p.circuit_mut(child).unwrap().circuit;
    let mut duplicate = Component::new(Kind::Pin, Point::new(5000, 2100));
    duplicate.output = true;
    let duplicate = c.add_component(duplicate);
    link(c, (output, 0), (duplicate, 0));
    let (id, pins) = instance(&mut p, child, root, Point::new(100, 100));
    let port = |pin| pins.iter().find(|p| p.0 == pin).unwrap().1;
    let data = driven(&mut p.main_circuit_mut().circuit, (id, port(input)));
    let mut sim = ProjectSimulator::default();
    let mut sparse = ProjectSimulator::default();
    sim.synchronize(&p, root);
    sparse.synchronize(&p, root);
    for bit in [0, 1, 0] {
        sim.set_input(data, bit);
        sparse.set_input(data, bit);
        let report = sim.settle_compiled().unwrap();
        let scanned = crate::budget::without_acceleration(|| sparse.settle_compiled().unwrap());
        assert_eq!(report, scanned);
        compare(&sim, &sparse, &[&[], &[id]]);
        assert_eq!(report.inlined_instances, 1);
        for pin in [output, duplicate] {
            assert_eq!(
                sim.view(&[]).unwrap().drive_value(id, port(pin)),
                Some(Value::known(1, bit))
            );
        }
    }
}
