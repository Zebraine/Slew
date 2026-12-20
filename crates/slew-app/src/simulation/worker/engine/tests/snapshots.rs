use crate::simulation::worker::engine::*;
use slew_core::{Component, Kind, Point};

use super::support::*;

#[test]
fn instance_commands_root_cache_and_tick_telemetry_stay_separate() {
    let mut project = Project::default();
    let root = project.main;
    let child = project.add("child".into()).unwrap();
    let circuit = &mut project.circuit_mut(child).unwrap().circuit;
    let ram = circuit.add_component(Component::new(Kind::Ram, Point::new(300, 100)));
    circuit.add_component(Component::new(Kind::Clock, Point::new(100, 100)));
    let a = project.instance(child, Point::new(100, 100)).unwrap();
    let b = project.instance(child, Point::new(300, 100)).unwrap();
    let a = project.main_circuit_mut().circuit.add_component(a);
    let b = project.main_circuit_mut().circuit.add_component(b);
    let project = Arc::new(project);
    let configure = |revision, root, circuit, path| {
        Command::Configure(Context {
            revision,
            project: Arc::clone(&project),
            root,
            circuit,
            path,
            language: Language::English,
            plugins: Registry::default(),
        })
    };
    let mut engine = Engine::default();
    engine.command(configure(1, root, child, vec![a]));
    engine.sim.settle().unwrap();
    engine.command(Command::Action(
        1,
        SimulationAction::FillMemory {
            id: ram,
            start: 0,
            end: 1,
            value: 0x42,
        },
    ));
    assert!(engine.sim.pending_count() > 0);
    engine.command(Command::Action(1, SimulationAction::Tick));
    assert_eq!(engine.total_ticks, 0);
    finish(&mut engine);
    engine.command(Command::Action(1, SimulationAction::Tick));
    finish(&mut engine);
    assert_eq!(engine.total_ticks, 1);
    engine.command(configure(2, root, child, vec![b]));
    engine.command(Command::Action(
        1,
        SimulationAction::FillMemory {
            id: ram,
            start: 0,
            end: 1,
            value: 0xff,
        },
    ));
    let b_view = engine.snapshot().unwrap().view;
    assert_eq!(b_view.memories[&ram].get(0), 0);
    assert_eq!(b_view.ticks, 1);
    engine.command(configure(3, child, child, vec![]));
    engine.sim.settle().unwrap();
    assert_eq!(engine.snapshot().unwrap().view.ticks, 0);
    assert_eq!(engine.total_ticks, 1);
    engine.command(configure(4, root, child, vec![a]));
    let a_view = engine.snapshot().unwrap().view;
    assert_eq!(a_view.memories[&ram].get(0), 0x42);
    assert_eq!(a_view.ticks, 1);
    assert_eq!(engine.total_ticks, 1);
    engine.command(Command::Action(4, SimulationAction::Reset));
    assert_eq!(engine.total_ticks, 1);
    assert_eq!(engine.snapshot().unwrap().view.memories[&ram].get(0), 0);
}

#[test]
fn snapshot_diagnostics_use_context_language_on_the_worker() {
    let mut project = Project::default();
    let mut a = Component::new(Kind::Constant, Point::new(100, 100));
    a.constant = 0;
    let mut b = a.clone();
    b.constant = 1;
    project.main_circuit_mut().circuit.add_component(a);
    project.main_circuit_mut().circuit.add_component(b);
    let mut engine = Engine::default();
    engine.command(Command::Configure(Context {
        revision: 1,
        root: project.main,
        circuit: project.main,
        project: Arc::new(project),
        path: vec![],
        language: Language::SimplifiedChinese,
        plugins: Registry::default(),
    }));
    engine.sim.settle().unwrap();
    let view = engine.snapshot().unwrap().view;
    assert!(!view.issues.is_empty());
    assert!(view.issues[0].message.contains("错误"), "{:?}", view.issues);
}

#[test]
fn running_snapshots_wait_for_settling_but_show_continuous_slow_propagation() {
    let mut engine = pending_engine();
    let now = Instant::now();
    assert!(!engine.snapshot_ready(now));
    assert!(!engine.snapshot_ready(now + Duration::from_millis(99)));
    assert!(engine.snapshot_ready(now + Duration::from_millis(100)));
    let snapshot = engine.snapshot().unwrap();
    assert!(snapshot.view.pending > 0); // Progress is real, never relabeled "settled".
    engine.sim.settle().unwrap();
    assert!(engine.snapshot_ready(now + Duration::from_millis(101)));
    assert_eq!(engine.snapshot().unwrap().view.pending, 0);
    // A new edge after a long idle gets its own settling interval.
    engine.command(Command::Action(1, SimulationAction::Tick));
    assert!(engine.sim.pending_count() > 0);
    assert!(!engine.snapshot_ready(now + Duration::from_secs(10)));
    engine.sim.settle().unwrap();
    assert!(engine.snapshot_ready(now + Duration::from_secs(10)));
    let snapshot = engine.snapshot().unwrap();
    assert_eq!(snapshot.view.pending, 0);
    assert_eq!(snapshot.view.ticks, 1);
    assert_eq!(snapshot.total_ticks, 1);
}

#[test]
fn pause_and_suspension_do_not_wait_for_settling() {
    let mut engine = pending_engine();
    let now = Instant::now();
    assert!(!engine.snapshot_ready(now));
    engine.command(Command::Action(1, SimulationAction::ToggleEnabled));
    assert!(engine.snapshot_ready(now));
    let before = engine.snapshot().unwrap().view;
    assert!(!before.enabled);
    assert!(before.pending > 0);
    engine.advance();
    assert!(engine.snapshot_ready(now));
    assert_eq!(engine.snapshot().unwrap().view.steps, before.steps);
    engine.command(Command::Action(1, SimulationAction::Reset));
    assert!(engine.snapshot_ready(now));
    engine.command(Command::Action(1, SimulationAction::ToggleEnabled));
    assert!(!engine.snapshot_ready(now));
    engine.command(Command::Suspend(true));
    assert!(engine.snapshot_ready(now));
    engine.command(Command::Suspend(false));
    assert!(!engine.snapshot_ready(now));
}

#[test]
fn propagation_limit_bypasses_transient_snapshot_filter() {
    let mut engine = pending_engine();
    let mut project = Project::default();
    let circuit = &mut project.main_circuit_mut().circuit;
    let gate = Component::new(Kind::Gate(slew_core::Gate::Nor), Point::new(200, 100));
    let ports = gate.ports();
    circuit.add_component(gate);
    circuit.add_route(ports[0], ports[1], false);
    let input = circuit.add_component(Component::new(Kind::Pin, ports[2]));
    engine.command(Command::Configure(Context {
        revision: 2,
        root: project.main,
        circuit: project.main,
        project: Arc::new(project),
        path: vec![],
        language: Language::English,
        plugins: Registry::default(),
    }));
    engine.sim.set_input(input, 1);
    engine.sim.settle().unwrap();
    assert_eq!(engine.sim.pending_count(), 0);
    engine.sim.set_input(input, 0);
    let now = Instant::now();
    assert!(!engine.snapshot_ready(now));
    assert_eq!(
        engine.sim.settle().unwrap_err().reason,
        slew_sim::stable::Failure::PropagationLimit
    );
    assert!(engine.sim.limited());
    assert!(engine.snapshot_ready(now)); // No wall time needs to pass for a fault.
    let view = engine.snapshot().unwrap().view;
    assert!(view.limited);
    assert!(!view.enabled);
    assert!(!view.issues.is_empty());
}

#[test]
fn feedback_waits_without_retries_and_repairs_only_resume_automatic_propagation() {
    for manual in [false, true] {
        let mut engine = pending_engine();
        let mut context = engine.context.clone().unwrap();
        let c = &mut Arc::make_mut(&mut context.project)
            .main_circuit_mut()
            .circuit;
        let gate = Component::new(Kind::Gate(slew_core::Gate::Nor), Point::new(300, 100));
        let ports = gate.ports();
        c.add_component(gate);
        let input = c.add_component(Component::new(Kind::Pin, ports[2]));
        let repaired = context.clone();
        Arc::make_mut(&mut context.project)
            .main_circuit_mut()
            .circuit
            .add_route(ports[0], ports[1], false);
        engine.command(Command::Configure(context.clone()));
        engine.command(Command::Action(
            1,
            SimulationAction::SetInput {
                id: input,
                value: 1,
            },
        ));
        finish(&mut engine);
        if manual {
            engine.command(Command::Action(1, SimulationAction::ToggleEnabled));
        }
        engine.command(Command::Action(
            1,
            SimulationAction::SetInput {
                id: input,
                value: 0,
            },
        ));
        for _ in 0..4096 {
            if engine.sim.limited() {
                break;
            }
            engine.advance();
            if manual {
                break;
            }
        }
        let terminal = engine.snapshot().unwrap();
        assert_eq!(terminal.view.limited, !manual);
        if manual {
            assert!(terminal.view.pending > 0);
        } else {
            assert!(!terminal.view.issues.is_empty());
        }
        assert!(!terminal.view.enabled);
        for _ in 0..128 {
            assert_eq!(engine.advance(), None);
            assert!(!engine.dirty);
            assert_eq!(
                (engine.sim.steps(), engine.total_ticks),
                (terminal.view.steps, terminal.total_ticks)
            );
        }
        context.language = Language::SimplifiedChinese;
        engine.command(Command::Configure(context));
        assert_eq!(engine.sim.limited(), !manual);
        engine.command(Command::Configure(repaired));
        assert!(!engine.sim.limited());
        assert_eq!(engine.sim.enabled(), !manual);
        if !manual {
            finish(&mut engine);
            engine.command(Command::Action(1, SimulationAction::Tick));
            finish(&mut engine);
            assert_eq!(engine.total_ticks, terminal.total_ticks + 1);
        }
    }
}

#[test]
fn opening_and_reset_hide_only_automatic_setup_batches() {
    for with_latch in [false, true] {
        let (mut engine, _, _, _) = compiled_engine();
        let mut context = engine.context.clone().unwrap();
        if with_latch {
            Arc::make_mut(&mut context.project)
                .main_circuit_mut()
                .circuit
                .add_component(Component::new(
                    Kind::Latch(slew_core::Latch::D),
                    Point::new(2000, 500),
                ));
        }
        engine.command(Command::Configure(context.clone()));
        finish(&mut engine);
        let initial = engine.snapshot().unwrap().view;
        assert!(initial.steps > 0);
        assert_eq!(initial.steps, initial.initial_steps);
        assert_eq!(initial.ticks, 0);
        engine.command(Command::Action(1, SimulationAction::Tick));
        finish(&mut engine);
        let ticked = engine.snapshot().unwrap().view;
        assert_eq!(ticked.ticks, 1);
        assert_eq!(ticked.steps, engine.sim.steps());
        assert!(ticked.steps > ticked.initial_steps);
        assert_eq!(ticked.initial_steps, initial.steps);
        engine.command(Command::Action(1, SimulationAction::Reset));
        engine.command(Command::Action(1, SimulationAction::ToggleEnabled));
        engine.advance();
        let manual = engine.snapshot().unwrap().view;
        assert_eq!(manual.steps, manual.initial_steps);
        assert!(!manual.enabled && manual.pending > 0);
        assert_eq!(manual.ticks, 0);
        engine.command(Command::NewDocument);
        engine.command(Command::Configure(context));
        finish(&mut engine);
        let new = engine.snapshot().unwrap();
        assert_eq!(new.view.initial_steps, new.view.steps);
        assert_eq!((new.view.ticks, new.total_ticks), (0, 1));
    }
}

#[test]
fn reset_without_context_spends_no_display_budget() {
    let mut engine = pending_engine();
    let now = Instant::now();
    let mut next = now;
    engine.command(Command::NewDocument);
    engine.publish_if_due(&Shared::default(), &mut next, now, || panic!("empty wake"));
    assert_eq!(next, now);
}

#[test]
fn first_settled_view_after_reopen_publishes_immediately() {
    let mut engine = pending_engine();
    let context = engine.context.clone().unwrap();
    let shared = Shared::default();
    let now = Instant::now();
    let mut next = now;
    engine.command(Command::NewDocument);
    engine.publish_if_due(&shared, &mut next, now, || panic!());
    engine.command(Command::Configure(context));
    finish(&mut engine);
    engine.publish_if_due(&shared, &mut next, now, || {});
    assert_eq!(
        shared.latest.lock().unwrap().take().unwrap().view.pending,
        0
    );
    assert!(next >= now + engine.policy.cadence.period());
}

#[test]
fn edits_and_reopens_share_the_previous_publication_deadline() {
    let mut engine = pending_engine();
    finish(&mut engine);
    let mut context = engine.context.clone().unwrap();
    let shared = Shared::default();
    let now = Instant::now();
    let mut next = now;
    engine.publish_if_due(&shared, &mut next, now, || {});
    let deadline = next;
    for revision in 2..=4 {
        if revision == 3 {
            engine.command(Command::NewDocument);
        }
        context.revision = revision;
        engine.command(Command::Configure(context.clone()));
        finish(&mut engine);
        engine.publish_if_due(
            &shared,
            &mut next,
            deadline - Duration::from_nanos(1),
            || panic!(),
        );
        assert_eq!(next, deadline);
    }
    assert_eq!(shared.latest.lock().unwrap().take().unwrap().revision, 1);
    engine.publish_if_due(&shared, &mut next, deadline, || {});
    assert_eq!(shared.latest.lock().unwrap().take().unwrap().revision, 4);
}

#[test]
fn missed_display_slots_preserve_phase_and_backpressure_only_periodic_work() {
    let mut engine = pending_engine();
    finish(&mut engine);
    let shared = Shared::default();
    let now = Instant::now();
    let mut next = now;
    engine.policy.cadence = Cadence::default();
    engine.publish_if_due(&shared, &mut next, now, || {});
    assert_eq!(next - now, Duration::from_nanos(8_333_334));
    engine.dirty = true;
    engine.blocked = true;
    engine.publish_if_due(&shared, &mut next, now + Duration::from_millis(29), || {
        panic!("duplicate demand")
    });
    engine.blocked = false;
    engine.policy.visible = false;
    engine.publish_if_due(&shared, &mut next, now + Duration::from_millis(29), || {
        panic!("hidden")
    });
    engine.policy.visible = true;
    engine.publish_if_due(&shared, &mut next, now + Duration::from_millis(29), || {});
    assert_eq!(next - now, Duration::from_nanos(33_333_334));
}

#[test]
fn missing_stable_contract_pauses_with_a_plugin_diagnostic() {
    let (project, wasm) = crate::tests::support::plugins::fixture_with_contract(
        "test.no-contract",
        1,
        slew_core::plugin::api::Response::Error("missing contract".into()),
    );
    let id = project.main_circuit().circuit.components[0].id;
    let mut plugins = Registry::default();
    plugins.load(&wasm).unwrap();
    let mut engine = Engine::default();
    engine.command(Command::Configure(Context {
        revision: 1,
        root: project.main,
        circuit: project.main,
        project: Arc::new(project),
        path: vec![],
        language: Language::English,
        plugins,
    }));
    engine.advance();
    let view = engine.snapshot().unwrap().view;
    assert!(!view.enabled);
    assert_eq!(view.steps, 0);
    assert!(view.plugin_errors[&id].contains("missing contract"));
    assert_eq!(view.ports[&(id, 0)].binary, "E");
}
