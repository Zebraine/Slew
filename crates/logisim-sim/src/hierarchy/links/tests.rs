use super::*;
use crate::{Bit, budget::without_acceleration};
use logisim_core::{Component, Facing, PinPull, Point};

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
fn dirty_fanout_and_initial_x_match_unindexed_batches_across_handoffs() {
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
                fast.step_compiled(),
                without_acceleration(|| slow.step_compiled())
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
                assert!(fast.step());
                assert!(slow.step());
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
        assert_eq!(
            fast.settle_compiled(),
            without_acceleration(|| slow.settle_compiled())
        );
        let Cache::Bound(links) = &fast.links else {
            panic!("expected bound hierarchy")
        };
        assert!(links.deltas.is_empty());
        if step == 2 {
            for root in [child, project.main] {
                for sim in [&mut fast, &mut slow] {
                    sim.synchronize(&project, root);
                }
                assert_eq!(
                    fast.settle_compiled(),
                    without_acceleration(|| slow.settle_compiled())
                );
                compare(&fast, &slow);
            }
        }
    }
}
