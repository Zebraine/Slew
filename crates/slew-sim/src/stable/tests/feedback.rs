use super::support::*;
use crate::{
    Bit, PROPAGATION_LIMIT, Problem, ProjectSimulator, Simulator, Value,
    budget::without_acceleration, combinational::BoundaryReason, stable::Failure,
};
use slew_core::{Circuit, Gate, Kind, Point, Project};

#[test]
fn switches_bridge_compiled_logic_and_respond_to_both_kinds_of_input() {
    fn run(dense: bool) {
        let mut c = Circuit::default();
        let input = add(&mut c, Kind::Pin, 4);
        let before = chain(&mut c, input, 3);
        let first = add(&mut c, Kind::Switch, 4);
        link(&mut c, (before, 0), (first, 1));
        let second = add(&mut c, Kind::Switch, 4);
        link(&mut c, (first, 0), (second, 1));
        let output = chain(&mut c, second, 2);
        let mut sim = Simulator::default();
        sim.synchronize(&c);
        sim.settle_compiled().unwrap();
        assert_eq!(sim.dense.is_some(), dense);
        assert!(
            sim.compile_stable()
                .unwrap()
                .dependencies
                .contains(&((before, 0), (first, 0)))
        );
        let open = Value::filled(4, Bit::Unknown);
        assert_eq!(sim.port_value(output, 0), Some(open));
        sim.set_input(first, 1);
        sim.toggle_input(second, 0);
        for value in [6, 9, 0] {
            sim.set_input(input, value);
            sim.settle_compiled().unwrap();
            assert_eq!(sim.port_value(output, 0), Some(Value::known(4, value)));
            assert_eq!(sim.pending_count(), 0);
        }
        sim.toggle_input(first, 0);
        sim.settle_compiled().unwrap();
        assert_eq!(sim.port_value(output, 0), Some(open));
        sim.reset();
        sim.settle_compiled().unwrap();
        assert_eq!(sim.input(second), Some(Value::known(1, 0)));
        assert_eq!(sim.port_value(output, 0), Some(open));
    }
    run(true);
    without_acceleration(|| run(false));
}

#[test]
fn width_mismatch_is_local_and_dirty_logic_still_runs_on_both_paths() {
    fn run() {
        let mut c = Circuit::default();
        let input = add(&mut c, Kind::Pin, 1);
        let healthy = chain(&mut c, input, 3);
        let gate = add(&mut c, Kind::Gate(Gate::And), 1);
        link(&mut c, (healthy, 0), (gate, 1));
        let wrong = add(&mut c, Kind::Constant, 4);
        link(&mut c, (wrong, 0), (gate, 2));
        let output = chain(&mut c, gate, 2);
        let mut sim = Simulator::default();
        sim.synchronize(&c);
        assert!(
            sim.combinational_analysis()
                .boundaries
                .iter()
                .any(|b| b.component == gate && b.reason == BoundaryReason::WidthMismatch)
        );
        for (v, expected) in [(0, Bit::Zero), (1, Bit::Error), (0, Bit::Zero)] {
            sim.set_input(input, v);
            sim.settle_compiled().unwrap();
            assert!(
                sim.diagnostics()
                    .iter()
                    .any(|d| d.problem == Problem::WidthMismatch)
            );
            assert_eq!(
                sim.port_value(gate, 2),
                Some(Value::filled(1, Bit::Unknown))
            );
            assert_eq!(
                sim.port_value(wrong, 0),
                Some(Value::filled(4, Bit::Unknown))
            );
            assert_eq!(sim.port_value(healthy, 0), Some(Value::known(1, v)));
            assert_eq!(sim.port_value(output, 0), Some(Value::filled(1, expected)));
        }
    }
    run();
    without_acceleration(run);
}

#[test]
fn malformed_child_and_mismatched_interface_keep_declared_widths() {
    let mut p = Project::default();
    let root = p.main;
    let (child, input, output) = buffered_child(&mut p, 1);
    let c = &mut p.circuit_mut(child).unwrap().circuit;
    let bad = add(c, Kind::Power, 4);
    link(c, (bad, 0), (output, 0));
    let (id, ports) = instance(&mut p, child, root, Point::new(300, 1000));
    let index = |pin| ports.iter().find(|p| p.0 == pin).unwrap().1;
    let c = &mut p.main_circuit_mut().circuit;
    let wide = add(c, Kind::Constant, 8);
    link(c, (wide, 0), (id, index(input)));
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, root);
    assert_eq!(sim.settle_compiled().unwrap().inlined_instances, 0);
    let unknown = Some(Value::filled(1, Bit::Unknown));
    assert_eq!(sim.view(&[id]).unwrap().input(input), unknown);
    assert_eq!(
        sim.view(&[]).unwrap().drive_value(id, index(output)),
        unknown
    );
    assert!(
        sim.diagnostics(&[])
            .iter()
            .any(|d| d.problem == Problem::WidthMismatch)
    );
}

#[test]
fn cross_coupled_gates_set_reset_and_retain_their_fixed_point() {
    for kind in [Gate::Nor, Gate::Nand] {
        let mut c = Circuit::default();
        let a = add(&mut c, Kind::Gate(kind), 1);
        let b = add(&mut c, Kind::Gate(kind), 1);
        link(&mut c, (a, 0), (b, 1));
        link(&mut c, (b, 0), (a, 1));
        let x = driven(&mut c, (a, 2));
        let y = driven(&mut c, (b, 2));
        let out = chain(&mut c, a, 3);
        let mut sim = Simulator::default();
        sim.synchronize(&c);
        let hold = u32::from(kind == Gate::Nand);
        for (left, right, q) in [(1, 0, 0), (0, 0, 0), (0, 1, 1), (0, 0, 1)] {
            sim.set_input(x, left ^ hold);
            sim.set_input(y, right ^ hold);
            sim.settle_compiled().unwrap();
            assert_eq!(sim.port_value(out, 0), Some(Value::known(1, q ^ hold)));
            assert_eq!(sim.port_value(b, 0), Some(Value::known(1, 1 ^ q ^ hold)));
            assert_eq!(sim.pending_count(), 0);
        }
    }
}

#[test]
fn cold_inverter_ring_exhausts_the_cooperative_budget_and_pauses() {
    let mut p = Project::default();
    let c = &mut p.main_circuit_mut().circuit;
    let gates: Vec<_> = (0..3).map(|_| add(c, Kind::Gate(Gate::Not), 1)).collect();
    for i in 0..3 {
        link(c, (gates[i], 0), (gates[(i + 1) % 3], 1));
    }
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, p.main);
    for _ in 1..PROPAGATION_LIMIT {
        assert_eq!(sim.step_compiled().unwrap().state_samples, 0);
        assert!(!sim.is_settled());
    }
    assert_eq!(
        sim.step_compiled().unwrap_err().reason,
        Failure::PropagationLimit
    );
    assert!(sim.limited() && !sim.enabled());
    assert!(sim.view(&[]).unwrap().limited());
    assert_eq!(sim.steps(), PROPAGATION_LIMIT as u64);
}

#[test]
fn feedback_via_switch_or_child_reconverges_or_stops_before_state_sampling() {
    for nested in [false, true] {
        let mut p = Project::default();
        let root = p.main;
        let (id, ip, op) = if nested {
            let (child, input, output) = buffered_child(&mut p, 3);
            let (id, ports) = instance(&mut p, child, root, Point::new(300, 1000));
            let index = |pin| ports.iter().find(|p| p.0 == pin).unwrap().1;
            (id, index(input), index(output))
        } else {
            (
                add(&mut p.main_circuit_mut().circuit, Kind::Switch, 1),
                1,
                0,
            )
        };
        let c = &mut p.main_circuit_mut().circuit;
        let gate = add(c, Kind::Gate(Gate::Nor), 1);
        let inhibit = driven(c, (gate, 2));
        link(c, (gate, 0), (id, ip));
        link(c, (id, op), (gate, 1));
        let mut sim = ProjectSimulator::default();
        sim.synchronize(&p, root);
        if !nested {
            sim.set_input(id, 1);
        }
        sim.set_input(inhibit, 1);
        assert_eq!(sim.settle_compiled().unwrap().inlined_instances, 0);
        assert_eq!(
            sim.view(&[]).unwrap().port_value(id, op),
            Some(Value::known(1, 0))
        );
        sim.set_input(inhibit, 0);
        assert_eq!(
            sim.settle_compiled().unwrap_err().reason,
            Failure::PropagationLimit
        );
        assert!(sim.limited());
        // A parent edit repairs the whole design, including unchanged children
        // that were paused by the shared propagation budget.
        p.main_circuit_mut()
            .circuit
            .components
            .retain(|c| c.kind != Kind::Tunnel);
        sim.synchronize(&p, root);
        sim.settle_compiled().unwrap();
        assert!(sim.is_settled() && !sim.limited());
        if nested {
            assert!(!sim.view(&[id]).unwrap().limited());
        }
    }
}

#[test]
fn an_unforced_inverting_loop_across_bridges_does_not_freeze_at_error() {
    let mut p = Project::default();
    let root = p.main;
    let (child, input, output) = buffered_child(&mut p, 2);
    let (id, ports) = instance(&mut p, child, root, Point::new(300, 1000));
    let index = |pin| ports.iter().find(|p| p.0 == pin).unwrap().1;
    let c = &mut p.main_circuit_mut().circuit;
    let inv = add(c, Kind::Gate(Gate::Not), 1);
    link(c, (id, index(output)), (inv, 1));
    link(c, (inv, 0), (id, index(input)));
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, root);
    for _ in 0..2 {
        assert_eq!(
            sim.settle_compiled().unwrap_err().reason,
            Failure::PropagationLimit
        );
        assert!(sim.limited());
        sim.reset();
    }
}

#[test]
fn closing_a_switch_starts_an_unforced_inverting_loop() {
    fn run() {
        let mut c = Circuit::default();
        let switch = add(&mut c, Kind::Switch, 1);
        let inv = add(&mut c, Kind::Gate(Gate::Not), 1);
        link(&mut c, (switch, 0), (inv, 1));
        link(&mut c, (inv, 0), (switch, 1));
        let mut sim = Simulator::default();
        sim.synchronize(&c);
        sim.settle_compiled().unwrap();
        assert_eq!(
            sim.drive_value(switch, 0),
            Some(Value::filled(1, Bit::Unknown))
        );
        sim.toggle_input(switch, 0);
        assert_eq!(
            sim.settle_compiled().unwrap_err().reason,
            Failure::PropagationLimit
        );
        assert!(sim.limited());
    }
    run();
    without_acceleration(run);
}
