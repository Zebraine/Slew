use super::*;
use slew_core::{Component, Id, Kind, Point, Project};
fn fixture() -> (ProjectSimulator, Id) {
    let mut p = Project::default();
    let circuit = &mut p.main_circuit_mut().circuit;
    let mut counter = Component::new(Kind::Counter, Point::new(200, 200));
    counter.bits = 16;
    counter.sequential.counter_max = 65535;
    counter.sequential.counter_old = false;
    for (index, at) in counter.ports().into_iter().enumerate() {
        if counter.drives_port(index) {
            continue;
        }
        let mut source = Component::new(
            if index == 2 {
                Kind::Clock
            } else {
                Kind::Constant
            },
            at,
        );
        source.bits = counter.port_width(index).unwrap();
        source.constant = u32::from(index == 8);
        circuit.add_component(source);
    }
    let id = circuit.add_component(counter);
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, p.main);
    sim.settle().unwrap();
    assert_eq!(sim.pending_count(), 0);
    (sim, id)
}
fn poll(clocks: &mut Clocks, now: Instant, sim: &mut ProjectSimulator) -> Option<Duration> {
    clocks.poll_with_elapsed(now, sim, |sim| sim.step_batch().is_ok(), || Duration::ZERO)
}
#[test]
fn defaults_custom_rates_and_unlimited() {
    let mut c = Clocks::default();
    let mut view = SimulationView::default();
    c.present(&mut view);
    assert_eq!(view.tick_hz.get(), 4);
    assert!(!view.automatic_ticks);
    for hz in [0, 1, 3, 250, 4096, 8192, 16384, 32768] {
        c.action(&SimulationAction::SetTickRate(TickHz::new(hz).unwrap()));
        c.present(&mut view);
        assert_eq!(view.tick_hz.get(), hz);
    }
}
#[test]
fn pacing_pauses_without_backlog_and_waits_for_propagation() {
    let (mut sim, id) = fixture();
    let mut c = Clocks::default();
    let start = Instant::now();
    let period = Duration::from_millis(250);
    assert_eq!(poll(&mut c, start, &mut sim), None);
    c.action(&SimulationAction::ToggleTicks);
    assert_eq!(poll(&mut c, start, &mut sim), Some(period));
    poll(&mut c, start + Duration::from_millis(249), &mut sim);
    assert_eq!(sim.ticks(), 0);
    poll(&mut c, start + period, &mut sim);
    assert_eq!(sim.ticks(), 1);
    assert_eq!(
        sim.view(&[]).unwrap().stored_value(id).unwrap().number(),
        Some(1)
    );
    // Manual stimulus still propagating: do not advance to a second clock edge.
    sim.tick();
    assert!(sim.pending_count() > 0);
    poll(&mut c, start + period * 2, &mut sim);
    assert_eq!(sim.ticks(), 2);
    sim.settle().unwrap();
    poll(&mut c, start + Duration::from_secs(20), &mut sim);
    assert_eq!(sim.ticks(), 3); // one edge, never the stalled window's entire backlog
    sim.set_enabled(false);
    assert_eq!(
        poll(&mut c, start + Duration::from_secs(21), &mut sim),
        None
    );
    sim.set_enabled(true);
    assert_eq!(
        poll(&mut c, start + Duration::from_secs(60), &mut sim),
        Some(period)
    );
    assert_eq!(sim.ticks(), 3);
    c.suspend();
    assert_eq!(
        poll(&mut c, start + Duration::from_secs(100), &mut sim),
        Some(period)
    );
    c.action(&SimulationAction::SetTickRate(TickHz::new(250).unwrap()));
    assert_eq!(
        poll(&mut c, start + Duration::from_secs(101), &mut sim),
        Some(Duration::from_millis(4))
    );
}
#[test]
fn high_frequency_batches_preserve_every_edge_at_worker_poll_cadence() {
    let (mut sim, id) = fixture();
    let mut c = Clocks::default();
    c.action(&SimulationAction::SetTickRate(TickHz::new(32768).unwrap()));
    c.action(&SimulationAction::ToggleTicks);
    let start = Instant::now();
    let period = Duration::from_secs_f64(1.0 / 32768.0);
    poll(&mut c, start, &mut sim);
    for frame in 1..=512 {
        poll(&mut c, start + period * (64 * frame), &mut sim);
        assert_eq!(sim.ticks(), u64::from(64 * frame));
        assert_eq!(sim.pending_count(), 0);
        assert_eq!(
            sim.view(&[]).unwrap().stored_value(id).unwrap().number(),
            Some(32 * frame)
        );
    }
    assert_eq!(sim.ticks(), 32768);
    assert!(!sim.limited());
    assert!(sim.diagnostics(&[]).is_empty());
}
#[test]
fn expensive_work_yields_with_the_edge_pending_and_discards_backlog() {
    let (mut sim, _) = fixture();
    let mut c = Clocks::default();
    c.action(&SimulationAction::SetTickRate(TickHz::new(4096).unwrap()));
    c.action(&SimulationAction::ToggleTicks);
    let start = Instant::now();
    poll(&mut c, start, &mut sim);
    let busy = start + Duration::from_millis(16);
    let delay = c.poll_with_elapsed(
        busy,
        &mut sim,
        |sim| sim.step_batch().is_ok(),
        || Duration::from_millis(5),
    );
    assert_eq!(sim.ticks(), 1);
    assert!(sim.pending_count() > 0);
    assert_eq!(delay, Some(Duration::from_secs_f64(1.0 / 4096.0)));
    sim.settle().unwrap();
    poll(&mut c, busy + Duration::from_millis(5), &mut sim);
    assert_eq!(sim.ticks(), 1);
    poll(&mut c, busy + Duration::from_millis(6), &mut sim);
    assert_eq!(sim.ticks(), 5);
}
#[test]
fn automatic_clocks_use_the_supplied_compiled_scheduler_for_every_edge() {
    let (mut sim, id) = fixture();
    let mut c = Clocks::default();
    c.action(&SimulationAction::SetTickRate(TickHz::new(4096).unwrap()));
    c.action(&SimulationAction::ToggleTicks);
    let start = Instant::now();
    let period = Duration::from_secs_f64(1.0 / 4096.0);
    let mut calls = 0;
    for frame in 0..=8 {
        c.poll_with_elapsed(
            start + period * (64 * frame),
            &mut sim,
            |sim| {
                calls += 1;
                sim.step_batch().unwrap();
                true
            },
            || Duration::ZERO,
        );
        assert_eq!(sim.ticks(), u64::from(64 * frame));
        assert_eq!(sim.pending_count(), 0);
        assert_eq!(
            sim.view(&[]).unwrap().stored_value(id).unwrap().number(),
            Some(32 * frame)
        );
    }
    assert!(calls >= 512);
    assert!(!sim.limited());
}

#[test]
fn presentation_yields_only_at_a_settled_edge_and_keeps_remaining_ticks() {
    let (mut sim, _) = fixture();
    let mut c = Clocks::default();
    c.action(&SimulationAction::SetTickRate(TickHz::new(1000).unwrap()));
    c.action(&SimulationAction::ToggleTicks);
    let start = Instant::now();
    poll(&mut c, start, &mut sim);
    let now = start + Duration::from_millis(8);
    let delay = c.poll_slice(
        now,
        &mut sim,
        |sim| sim.step_batch().is_ok(),
        || Duration::ZERO,
        Some(now),
        |_| false,
    );
    assert_eq!(
        (sim.ticks(), sim.pending_count(), delay),
        (1, 0, Some(Duration::ZERO))
    );
    poll(&mut c, now, &mut sim);
    assert_eq!((sim.ticks(), sim.pending_count()), (8, 0));
}

fn unlimited() -> Clocks {
    let mut clocks = Clocks::default();
    clocks.action(&SimulationAction::SetTickRate(TickHz::UNLIMITED));
    clocks.action(&SimulationAction::ToggleTicks);
    clocks
}

#[test]
fn sleeping_on_a_paced_edge_discards_the_entire_backlog() {
    let (mut sim, _) = fixture();
    let mut clocks = Clocks::default();
    clocks.action(&SimulationAction::SetTickRate(TickHz::new(1000).unwrap()));
    clocks.action(&SimulationAction::ToggleTicks);
    let start = Instant::now();
    let step = |sim: &mut ProjectSimulator| sim.step_batch().is_ok();
    clocks.poll(start, &mut sim, None, step);
    let delay = clocks.poll_slice(
        start + Duration::from_millis(40),
        &mut sim,
        step,
        || Duration::ZERO,
        None,
        |sim| {
            assert_eq!(sim.pending_count(), 0);
            sim.ticks() == 3
        },
    );
    assert_eq!((delay, sim.ticks(), clocks.deadline), (None, 3, None));
    let resumed = start + Duration::from_secs(30);
    assert_eq!(
        poll(&mut clocks, resumed, &mut sim),
        Some(Duration::from_millis(1))
    );
    assert_eq!(sim.ticks(), 3);
    poll(&mut clocks, resumed + Duration::from_millis(1), &mut sim);
    assert_eq!(sim.ticks(), 4);
}

#[test]
fn unlimited_settles_every_edge_and_yields_to_commands_and_display() {
    let (mut sim, counter) = fixture();
    let mut clocks = unlimited();
    let now = Instant::now();
    let mut steps = 0;
    let delay = clocks.poll_with_elapsed(
        now,
        &mut sim,
        |sim| {
            steps += 1;
            sim.step_batch().unwrap();
            true
        },
        || Duration::ZERO,
    );
    assert_eq!(delay, Some(Duration::ZERO));
    assert_eq!(clocks.deadline, None);
    assert_eq!(steps, 4096);
    assert!(sim.ticks() > 256);
    sim.settle().unwrap();
    let before = sim.ticks();
    let delay = clocks.poll_slice(
        now,
        &mut sim,
        |sim| sim.step_batch().is_ok(),
        || Duration::from_millis(1),
        Some(now + Duration::from_millis(1)),
        |_| false,
    );
    assert_eq!(delay, Some(Duration::ZERO));
    assert_eq!((sim.ticks(), sim.pending_count()), (before + 1, 0));
    assert_eq!(
        sim.view(&[])
            .unwrap()
            .stored_value(counter)
            .unwrap()
            .number(),
        Some(sim.ticks().div_ceil(2) as u32)
    );
    clocks.action(&SimulationAction::SetTickRate(TickHz::default()));
    assert_eq!(
        poll(&mut clocks, now, &mut sim),
        Some(Duration::from_millis(250))
    );
    assert_eq!(sim.ticks(), before + 1);
}

#[test]
fn unlimited_resumes_an_expensive_edge_before_advancing() {
    let (mut sim, counter) = fixture();
    let mut clocks = unlimited();
    let now = Instant::now();
    let delay = clocks.poll_with_elapsed(
        now,
        &mut sim,
        |sim| sim.step_batch().is_ok(),
        || Duration::from_millis(4),
    );
    assert_eq!(delay, Some(Duration::ZERO));
    assert_eq!(sim.ticks(), 1);
    assert!(sim.pending_count() > 0);
    sim.set_enabled(false);
    assert_eq!(poll(&mut clocks, now, &mut sim), None);
    sim.set_enabled(true);
    assert_eq!(poll(&mut clocks, now, &mut sim), Some(Duration::ZERO));
    assert_eq!((sim.ticks(), sim.pending_count()), (1, 0));
    assert_eq!(
        sim.view(&[])
            .unwrap()
            .stored_value(counter)
            .unwrap()
            .number(),
        Some(1)
    );
    clocks.action(&SimulationAction::ToggleTicks);
    assert_eq!(poll(&mut clocks, now, &mut sim), None);
}

#[test]
fn unlimited_bounds_ticks_and_samples_time_in_batches_during_long_phases() {
    let mut p = Project::default();
    let mut clock = Component::new(Kind::Clock, Point::ZERO);
    clock.sequential.low_ticks = 10_000;
    p.main_circuit_mut().circuit.add_component(clock);
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, p.main);
    sim.settle().unwrap();
    let mut clocks = unlimited();
    let now = Instant::now();
    let mut samples = 0;
    let delay = clocks.poll_with_elapsed(
        now,
        &mut sim,
        |sim| sim.step_batch().is_ok(),
        || {
            samples += 1;
            Duration::ZERO
        },
    );
    assert_eq!(delay, Some(Duration::ZERO));
    assert_eq!((sim.ticks(), samples), (4096, 256));
}

#[test]
fn unlimited_stops_on_feedback_errors_and_clockless_circuits() {
    let mut p = Project::default();
    let mut sim = ProjectSimulator::default();
    let mut clocks = unlimited();
    let now = Instant::now();
    sim.synchronize(&p, p.main);
    assert_eq!(poll(&mut clocks, now, &mut sim), None);
    sim.synchronize(&p, p.main + 1);
    assert!(sim.error().is_some());
    assert_eq!(poll(&mut clocks, now, &mut sim), None);

    let c = &mut p.main_circuit_mut().circuit;
    let gate = Component::new(Kind::Gate(slew_core::Gate::Nor), Point::new(200, 100));
    let ports = gate.ports();
    c.add_component(gate);
    c.add_route(ports[0], ports[1], false);
    c.add_component(Component::new(Kind::Clock, ports[2]));
    sim.synchronize(&p, p.main);
    sim.settle().unwrap();
    assert_eq!(poll(&mut clocks, now, &mut sim), None);
    assert!(sim.limited());
    assert_eq!(sim.ticks(), 2);
    assert_eq!(poll(&mut clocks, now, &mut sim), None);
    assert_eq!(clocks.deadline, None);
}
