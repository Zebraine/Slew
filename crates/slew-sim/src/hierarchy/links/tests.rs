use super::*;
use crate::{Bit, budget::without_acceleration};
use slew_core::{Component, Facing, PinPull, Point};

fn compare(a: &ProjectSimulator, b: &ProjectSimulator) {
    assert_eq!(a.steps(), b.steps());
    assert_eq!(a.pending_count(), b.pending_count());
    for (path, instance) in &a.states {
        let x = &instance.sim;
        let y = b.view(path).unwrap();
        assert_eq!(x.values, y.values);
        assert_eq!(x.inputs, y.inputs);
        assert_eq!(x.steps(), y.steps());
        let mut pending = x.pending.clone();
        if let Some(dense) = &x.dense {
            pending.extend(dense.pending().map(|(i, v)| (x.network.drivers[i], v)));
        }
        assert_eq!(pending, y.pending);
        for &(id, port) in &x.network.drivers {
            assert_eq!(x.drive_value(id, port), y.drive_value(id, port));
        }
    }
}

#[test]
fn consecutive_inputs_share_only_their_own_target_across_pull_edits() {
    let mut project = Project::default();
    let child = project.add("pair".into()).unwrap();
    let circuit = &mut project.circuit_mut(child).unwrap().circuit;
    for y in [100, 200] {
        let mut pin = Component::new(Kind::Pin, Point::new(100, y));
        pin.pin.three_state = true;
        pin.pin.pull = PinPull::Up;
        circuit.add_component(pin);
    }
    let mut sources = vec![];
    for y in [100, 300] {
        let part = project.instance(child, Point::new(300, y)).unwrap();
        let root = &mut project.main_circuit_mut().circuit;
        for port in part.ports() {
            let mut pin = Component::new(Kind::Pin, port);
            pin.pin.three_state = true;
            sources.push(root.add_component(pin));
        }
        root.add_component(part);
    }
    let local = project
        .main_circuit_mut()
        .circuit
        .add_component(Component::new(Kind::Pin, Point::ZERO));
    let mut fast = ProjectSimulator::default();
    let mut slow = ProjectSimulator::default();
    for pull in [PinPull::Up, PinPull::Down] {
        project.circuit_mut(child).unwrap().circuit.components[0]
            .pin
            .pull = pull;
        for sim in [&mut fast, &mut slow] {
            sim.synchronize(&project, project.main);
            sim.reset();
        }
        for pattern in [None, Some(0b1001), Some(0b0110), None] {
            for sim in [&mut fast, &mut slow] {
                sim.toggle_input(local, 0);
                for (i, &source) in sources.iter().enumerate().rev() {
                    if let Some(bits) = pattern {
                        sim.set_input(source, (bits >> i) & 1);
                    } else {
                        sim.set_input_unknown_at(&[], source);
                    }
                }
            }
            assert_eq!(fast.settle(), without_acceleration(|| slow.settle()));
            compare(&fast, &slow);
            let Cache::Bound(links) = &fast.links else {
                panic!("expected bound hierarchy")
            };
            assert_eq!(links.last.len(), 4);
            assert!(links.topology.heads.contains(&usize::MAX));
        }
    }
}

#[test]
fn dirty_fanout_and_initial_x_match_unindexed_batches_across_root_changes() {
    let mut project = Project::default();
    let child = project.add("pulled".into()).unwrap();
    let circuit = &mut project.circuit_mut(child).unwrap().circuit;
    let mut pin = Component::new(Kind::Pin, Point::new(100, 100));
    pin.pin.three_state = true;
    pin.pin.pull = PinPull::Up;
    let input = circuit.add_component(pin);
    let mut output = Component::new(Kind::Pin, Point::new(200, 100));
    output.output = true;
    output.facing = Facing::West;
    circuit.add_component(output);
    circuit.add_wire(Point::new(100, 100), Point::new(200, 100));
    let mut root_pin = Component::new(Kind::Pin, Point::new(200, 100));
    root_pin.pin.three_state = true;
    let data = project.main_circuit_mut().circuit.add_component(root_pin);
    let mut children = vec![];
    for y in [100, 200] {
        let part = project.instance(child, Point::new(300, y)).unwrap();
        let c = &mut project.main_circuit_mut().circuit;
        children.push(c.add_component(part));
        c.add_wire(Point::new(200, y), Point::new(270, y));
    }
    project
        .main_circuit_mut()
        .circuit
        .add_wire(Point::new(200, 100), Point::new(200, 200));
    let mut fast = ProjectSimulator::default();
    let mut slow = ProjectSimulator::default();
    for sim in [&mut fast, &mut slow] {
        sim.synchronize(&project, project.main);
    }
    for (step, expected) in [
        Bit::Unknown,
        Bit::Zero,
        Bit::One,
        Bit::Zero,
        Bit::One,
        Bit::Unknown,
    ]
    .into_iter()
    .enumerate()
    {
        for sim in [&mut fast, &mut slow] {
            match step {
                1 | 3 => sim.set_input(data, 0),
                2 | 4 => sim.set_input_unknown_at(&[], data),
                5 => sim.reset(),
                _ => {}
            }
            sim.set_input_at(&[children[0]], input, 1);
        }
        for i in 0..10 {
            assert_eq!(
                fast.step_batch(),
                without_acceleration(|| slow.step_batch())
            );
            compare(&fast, &slow);
            assert!(matches!(slow.links, Cache::Scan));
            let Cache::Bound(links) = &fast.links else {
                panic!("expected bound hierarchy")
            };
            if i == 0 && step == 1 {
                // Both directions now propagate within one pass.
                assert_eq!(links.last, vec![Some(Value::known(1, 0)); 4]);
                assert_eq!(fast.pending_count(), 0);
            }
            if step == 3 && i == 0 {
                fast.set_input_unknown_at(&[], data);
                slow.set_input_unknown_at(&[], data);
                assert_eq!(
                    fast.step_batch(),
                    without_acceleration(|| slow.step_batch())
                );
                compare(&fast, &slow);
                fast.set_input(data, 0);
                slow.set_input(data, 0);
            }
            if fast.pending_count() == 0 {
                break;
            }
        }
        assert_eq!(fast.pending_count(), 0);
        for &id in &children {
            assert_eq!(
                fast.view(&[id]).unwrap().input(input),
                Some(Value::filled(1, expected))
            );
        }
        assert_eq!(fast.settle(), without_acceleration(|| slow.settle()));
        let Cache::Bound(links) = &fast.links else {
            panic!("expected bound hierarchy")
        };
        assert!(links.deltas.is_empty());
        if step == 2 {
            for root in [child, project.main] {
                for sim in [&mut fast, &mut slow] {
                    sim.synchronize(&project, root);
                }
                assert_eq!(fast.settle(), without_acceleration(|| slow.settle()));
                compare(&fast, &slow);
            }
        }
    }
}
