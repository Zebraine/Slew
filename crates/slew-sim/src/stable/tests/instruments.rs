use super::support::*;
use crate::{Bit, ProjectSimulator, Simulator, Value, combinational::CombinationalModel};
use slew_core::{BreakpointMode, Circuit, Component, FlipFlop, Kind, Point, Project};

#[test]
fn pulse_expires_on_exact_tick_and_reloads_on_trigger_and_reset() {
    fn run() {
        for high in [true, false] {
            let mut c = Circuit::default();
            let mut pulse = Component::new(Kind::ResetPulse, Point::ZERO);
            pulse.reset_pulse.active_high = high;
            let id = c.add_component(pulse);
            let out = chain(&mut c, id, 2);
            let mut sim = Simulator::default();
            sim.synchronize(&c);
            assert!(sim.has_clocks());
            assert!(!sim.tick());
            assert!(!sim.trigger_reset_pulse(out));
            assert_eq!(sim.reset_pulse_remaining(out), None);
            let check = |sim: &mut Simulator, remaining| {
                sim.settle().unwrap();
                assert_eq!(sim.reset_pulse_remaining(id), Some(remaining));
                assert_eq!(
                    sim.port_value(out, 0),
                    Some(Value::known(1, u32::from((remaining != 0) == high)))
                );
                assert!(sim.diagnostics().is_empty());
            };
            check(&mut sim, 2);
            for remaining in [1, 0, 0] {
                assert!(sim.tick());
                if sim.pending_count() > 0 {
                    assert!(!sim.tick());
                }
                check(&mut sim, remaining);
            }
            assert!(sim.trigger_reset_pulse(id));
            check(&mut sim, 2);
            assert!(sim.tick());
            check(&mut sim, 1);
            assert!(sim.trigger_reset_pulse(id));
            check(&mut sim, 2);
            assert!(sim.tick());
            check(&mut sim, 1);
            sim.reset();
            check(&mut sim, 2);
            let p = Project::single("pulse", c);
            assert!(CombinationalModel::compile(&p, p.main).is_err());
        }
    }
    run();
    crate::budget::without_acceleration(run);
}

#[test]
fn trigger_records_edges_without_pausing_or_changing_the_drive() {
    for high in [true, false] {
        let mut c = Circuit::default();
        let mut bp = Component::new(Kind::Breakpoint, Point::ZERO);
        bp.breakpoint.active_high = high;
        bp.label = "watch".into();
        bp.breakpoint.message = "sample".into();
        bp.id = c.add_component(bp.clone());
        let input = driven(&mut c, (bp.id, 0));
        let output = chain(&mut c, input, 1);
        add(&mut c, Kind::Clock, 1);
        let mut sim = Simulator::default();
        sim.synchronize(&c);
        let level = u32::from(high);
        sim.set_input(input, level);
        sim.settle().unwrap();
        assert!(sim.is_breakpoint_active(bp.id));
        let hits = sim.take_breakpoint_hits();
        assert_eq!(hits.len(), 1);
        let hit = &hits[0];
        assert_eq!(hit.component, bp.id);
        assert_eq!(hit.label, "watch");
        assert_eq!(hit.message, "sample");
        assert_eq!(hit.mode, BreakpointMode::Trigger);
        assert_eq!(hit.actual, Value::known(1, level));
        assert_eq!(hit.hit_count, 1);
        assert!(hit.instance_path.is_empty());
        for _ in 0..3 {
            assert!(sim.tick());
            sim.settle().unwrap();
            assert!(sim.breakpoint_hits().is_empty());
            assert!(sim.enabled() && sim.is_breakpoint_active(bp.id));
            assert_eq!(sim.port_value(output, 0), Some(Value::known(1, level)));
            assert_eq!(sim.drive_value(bp.id, 0), None);
            assert!(sim.diagnostics().is_empty());
        }
        sim.set_input(input, level ^ 1);
        sim.settle().unwrap();
        assert!(!sim.is_breakpoint_active(bp.id));
        sim.set_input(input, level);
        sim.settle().unwrap();
        assert_eq!(sim.take_breakpoint_hits()[0].hit_count, 2);
        for enabled in [false, true] {
            bp.breakpoint.enabled = enabled;
            c.replace_component(bp.clone());
            sim.synchronize(&c);
            sim.settle().unwrap();
            assert_eq!(sim.is_breakpoint_active(bp.id), enabled);
            assert_eq!(sim.take_breakpoint_hits().len(), usize::from(enabled));
        }
        sim.reset();
        sim.set_input(input, level);
        sim.settle().unwrap();
        assert_eq!(sim.take_breakpoint_hits()[0].hit_count, 1);
    }
}

#[test]
fn assert_equal_compares_exact_planes_and_honors_optional_enable() {
    let mut c = Circuit::default();
    let mut bp = Component::new(Kind::Breakpoint, Point::ZERO);
    bp.breakpoint.mode = BreakpointMode::AssertEqual;
    bp.bits = 4;
    let id = c.add_component(bp);
    let a = driven(&mut c, (id, 0));
    let b = driven(&mut c, (id, 1));
    let mut sim = Simulator::default();
    sim.synchronize(&c);
    sim.settle().unwrap();
    assert!(sim.breakpoint_hits().is_empty());
    sim.set_input(a, 7);
    sim.settle().unwrap();
    assert!(sim.diagnostics().is_empty());
    let hit = sim.take_breakpoint_hits().pop().unwrap();
    assert_eq!(hit.actual, Value::known(4, 7));
    assert_eq!(hit.expected, Value::known(4, 0));
    assert_eq!(hit.mode, BreakpointMode::AssertEqual);
    let en = driven(&mut c, (id, 2));
    sim.synchronize(&c);
    sim.settle().unwrap();
    assert!(!sim.is_breakpoint_active(id));
    sim.set_input(en, 1);
    sim.settle().unwrap();
    assert_eq!(sim.take_breakpoint_hits()[0].hit_count, 2);
    for bit in [Bit::Unknown, Bit::Error] {
        let value = Value::from_bits([Bit::One, bit, Bit::Zero, Bit::Zero].into_iter());
        sim.set_input_value(a, value);
        sim.set_input_value(b, value);
        sim.settle().unwrap();
        assert!(!sim.is_breakpoint_active(id));
        sim.set_input(b, 1);
        sim.settle().unwrap();
        assert_eq!(sim.take_breakpoint_hits()[0].actual, value);
        sim.set_input(b, 2);
        sim.settle().unwrap();
        assert!(sim.breakpoint_hits().is_empty());
    }
}

#[test]
fn observer_never_fires_for_an_intermediate_state_sample() {
    let mut p = Project::default();
    let c = &mut p.main_circuit_mut().circuit;
    let ff = add(c, Kind::FlipFlop(FlipFlop::D), 1);
    let clock = driven(c, (ff, 2));
    let data = driven(c, (ff, 3));
    let mut bp = Component::new(Kind::Breakpoint, Point::ZERO);
    bp.breakpoint.mode = BreakpointMode::AssertEqual;
    let id = c.add_component(bp);
    link(c, (ff, 0), (id, 0));
    link(c, (data, 0), (id, 1));
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, p.main);
    sim.settle().unwrap();
    sim.set_input(data, 1);
    sim.set_input(clock, 1);
    sim.step_batch().unwrap();
    assert!(sim.pending_count() > 0);
    assert!(sim.take_breakpoint_hits().is_empty());
    sim.settle().unwrap();
    assert!(sim.take_breakpoint_hits().is_empty());
    assert_eq!(
        sim.view(&[]).unwrap().port_value(ff, 0),
        Some(Value::known(1, 1))
    );
    sim.set_input(data, 0);
    sim.step_batch().unwrap();
    assert!(sim.is_settled());
    assert_eq!(sim.take_breakpoint_hits()[0].component, id);
}

#[test]
fn child_pulses_and_breakpoints_are_instance_local_and_checkpointed() {
    let mut p = Project::default();
    let root = p.main;
    let sub = p.add("child".into()).unwrap();
    let c = &mut p.circuit_mut(sub).unwrap().circuit;
    let pulse = add(c, Kind::ResetPulse, 1);
    let bp = add(c, Kind::Breakpoint, 1);
    link(c, (pulse, 0), (bp, 0));
    let out = output_pin(c);
    link(c, (pulse, 0), (out, 0));
    let (a, _) = instance(&mut p, sub, root, Point::new(100, 100));
    let (b, _) = instance(&mut p, sub, root, Point::new(400, 100));
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, root);
    sim.settle().unwrap();
    assert!(sim.has_clock_source());
    assert_eq!(
        sim.breakpoint_hits()
            .map(|h| h.instance_path.clone())
            .collect::<Vec<_>>(),
        [vec![a], vec![b]]
    );
    assert_eq!(sim.take_breakpoint_hits().len(), 2);
    assert!(sim.tick());
    sim.settle().unwrap();
    let checkpoint = sim.checkpoint().unwrap();
    assert!(sim.tick());
    sim.settle().unwrap();
    assert!(sim.take_breakpoint_hits().is_empty());
    assert!(sim.trigger_reset_pulse(&[a], pulse));
    assert!(!sim.trigger_reset_pulse(&[], pulse));
    sim.settle().unwrap();
    for id in [a, b] {
        let child = sim.view(&[id]).unwrap();
        assert_eq!(child.is_breakpoint_active(bp), id == a);
        assert_eq!(
            child.reset_pulse_remaining(pulse),
            Some(if id == a { 2 } else { 0 })
        );
        assert_eq!(
            sim.view(&[]).unwrap().port_value(id, 0),
            Some(Value::known(1, u32::from(id == a)))
        );
    }
    let hits = sim.take_breakpoint_hits();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].instance_path, [a]);
    assert_eq!(hits[0].hit_count, 2);
    sim.restore(&checkpoint).unwrap();
    sim.settle().unwrap();
    assert!(sim.take_breakpoint_hits().is_empty());
    for id in [a, b] {
        assert_eq!(
            sim.view(&[id]).unwrap().reset_pulse_remaining(pulse),
            Some(1)
        );
    }
    sim.reset();
    sim.settle().unwrap();
    assert_eq!(sim.take_breakpoint_hits().len(), 2);
    assert!(sim.diagnostics(&[]).is_empty());
}
