use crate::simulation::worker::engine::*;
use slew_core::{Component, Kind, Point};

use super::support::*;

#[test]
fn automatic_propagation_uses_compiled_sampling_and_manual_steps_remain_events() {
    let (mut engine, data, clock, ff) = compiled_engine();
    finish(&mut engine);
    assert_eq!(engine.propagation, Propagation::Compiled);
    for paused in [false, true] {
        engine.command(Command::Action(1, SimulationAction::Reset));
        finish(&mut engine);
        if paused {
            engine.command(Command::Action(1, SimulationAction::ToggleEnabled));
        }
        engine.command(Command::Action(
            1,
            SimulationAction::SetInput { id: data, value: 1 },
        ));
        engine.command(Command::Action(
            1,
            SimulationAction::PokeClock { id: clock },
        ));
        if paused {
            let before = engine.sim.steps();
            engine.command(Command::Action(1, SimulationAction::Step));
            assert_eq!(engine.sim.steps(), before + 1);
            for _ in 0..32 {
                engine.command(Command::Action(1, SimulationAction::Step));
            }
        } else {
            finish(&mut engine);
        }
        assert_eq!(
            engine
                .sim
                .view(&[])
                .unwrap()
                .stored_value(ff)
                .unwrap()
                .number(),
            Some(u32::from(!paused))
        );
    }
}

#[test]
fn unsupported_fallback_is_reselected_after_edits_but_not_view_changes() {
    let (mut engine, _, _, _) = compiled_engine();
    finish(&mut engine);
    let mut context = engine.context.clone().unwrap();
    context.language = Language::SimplifiedChinese;
    engine.command(Command::Configure(context.clone()));
    assert_eq!(engine.propagation, Propagation::Compiled);
    // ABI 4 RegisterFile opts out of Stable for a level trigger.
    let module = slew_plugin::Plugin::load(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../plugins/course/course.wasm"
    )))
    .unwrap();
    let mut definition = module
        .manifest()
        .components()
        .into_iter()
        .find(|c| c.tool.id == "register-file")
        .unwrap();
    definition
        .properties
        .insert("trigger".into(), "high".into());
    context.plugins.insert(module).unwrap();
    assert!(
        context
            .plugins
            .stable_binding(&definition)
            .unwrap()
            .is_none()
    );
    let plugin = Arc::make_mut(&mut context.project)
        .main_circuit_mut()
        .circuit
        .add_component(Component::from_plugin(definition, Point::new(2000, 500)));
    engine.command(Command::Configure(context.clone()));
    assert_eq!(engine.propagation, Propagation::Unselected);
    finish(&mut engine);
    assert_eq!(engine.propagation, Propagation::Event);
    Arc::make_mut(&mut context.project)
        .main_circuit_mut()
        .circuit
        .components
        .retain(|c| c.id != plugin);
    engine.command(Command::Configure(context));
    finish(&mut engine);
    assert_eq!(engine.propagation, Propagation::Compiled);
    engine.command(Command::NewDocument);
    assert_eq!(engine.propagation, Propagation::Unselected);
}

#[test]
fn v17_event_preference_still_uses_compiled_sampling_on_open_and_reset() {
    use crate::{preferences::Preferences, tests::support::Temp};
    let temp = Temp::new();
    let path = temp.path("preferences.json");
    std::fs::write(&path, br#"{"version":17,"simulation":{"mode":"event"}}"#).unwrap();
    let mut workspace = Workspace::default();
    let _preferences = Preferences::at(Some(path), &mut workspace);
    assert!(workspace.host.config_error.is_none());
    let (project, data, clock, ff) = sampling_project();
    workspace.replace_project(project);
    let mut worker = Worker::new(|| {});
    worker.synchronize(&mut workspace, true);
    // Drive the synchronized context synchronously to put both inputs in one batch.
    let mut engine = Engine::default();
    let revision = worker.revision;
    engine.command(Command::Configure(worker.context.clone().unwrap()));
    for reset in [false, true] {
        if reset {
            engine.command(Command::Action(revision, SimulationAction::Reset));
        }
        assert_eq!(engine.propagation, Propagation::Unselected);
        finish(&mut engine);
        assert_eq!(engine.propagation, Propagation::Compiled);
        engine.command(Command::Action(
            revision,
            SimulationAction::SetInput { id: data, value: 1 },
        ));
        engine.command(Command::Action(
            revision,
            SimulationAction::PokeClock { id: clock },
        ));
        finish(&mut engine);
        // The data path is longer than the clock path. Event sampling would store 0.
        assert_eq!(
            engine
                .sim
                .view(&[])
                .unwrap()
                .stored_value(ff)
                .unwrap()
                .number(),
            Some(1)
        );
    }
}

#[test]
fn language_changes_preserve_compiled_plan_paused_state_ram_and_tick_accounting() {
    let (mut engine, data, _, ff) = compiled_engine();
    let mut context = engine.context.clone().unwrap();
    let mut memory = Component::new(Kind::Ram, Point::new(4000, 1000));
    memory.memory.interface = slew_core::MemoryInterface::Separate;
    let ram = Arc::make_mut(&mut context.project)
        .main_circuit_mut()
        .circuit
        .add_component(memory);
    engine.command(Command::Configure(context));
    finish(&mut engine);
    engine.command(Command::Action(
        1,
        SimulationAction::SetInput { id: data, value: 1 },
    ));
    finish(&mut engine);
    engine.command(Command::Action(
        1,
        SimulationAction::FillMemory {
            id: ram,
            start: 0,
            end: 1,
            value: 0x42,
        },
    ));
    finish(&mut engine);
    engine.command(Command::Action(1, SimulationAction::Tick));
    finish(&mut engine);
    engine.command(Command::Action(1, SimulationAction::ToggleEnabled));
    let before = (engine.sim.ticks(), engine.sim.steps(), engine.total_ticks);
    assert_eq!(
        engine
            .sim
            .view(&[])
            .unwrap()
            .stored_value(ff)
            .unwrap()
            .number(),
        Some(1)
    );
    for language in [Language::SimplifiedChinese, Language::English] {
        let mut context = engine.context.clone().unwrap();
        context.language = language;
        context.revision += 1;
        engine.command(Command::Configure(context));
        engine.advance();
        assert_eq!(engine.propagation, Propagation::Compiled);
        assert!(!engine.sim.enabled());
        assert_eq!(
            before,
            (engine.sim.ticks(), engine.sim.steps(), engine.total_ticks)
        );
        assert_eq!(
            engine
                .sim
                .view(&[])
                .unwrap()
                .stored_value(ff)
                .unwrap()
                .number(),
            Some(1)
        );
        assert_eq!(
            engine
                .sim
                .view(&[])
                .unwrap()
                .memory_contents(ram)
                .unwrap()
                .get(0),
            0x42
        );
    }
}

#[test]
fn paused_step_mid_closure_processes_one_event_batch_then_resumes_compiled() {
    let (mut engine, data, _, ff) = compiled_engine();
    finish(&mut engine);
    engine.command(Command::Action(
        1,
        SimulationAction::SetInput { id: data, value: 1 },
    ));
    finish(&mut engine);
    engine.command(Command::Action(1, SimulationAction::Tick));
    assert!(engine.propagation.step(&mut engine.sim));
    assert!(engine.sim.pending_count() > 0);
    engine.command(Command::Action(1, SimulationAction::ToggleEnabled));
    let before = (engine.sim.steps(), engine.sim.ticks(), engine.total_ticks);
    let mut context = engine.context.clone().unwrap();
    context.revision = 2;
    context.language = Language::SimplifiedChinese;
    engine.command(Command::Configure(context));
    assert_eq!(engine.propagation, Propagation::Compiled);
    assert!(!engine.sim.enabled());
    assert_eq!(
        before,
        (engine.sim.steps(), engine.sim.ticks(), engine.total_ticks)
    );
    engine.command(Command::Action(2, SimulationAction::Step));
    assert_eq!(engine.sim.steps(), before.0 + 1);
    assert_eq!(
        engine
            .sim
            .view(&[])
            .unwrap()
            .stored_value(ff)
            .unwrap()
            .number(),
        Some(1)
    );
    engine.command(Command::Action(2, SimulationAction::ToggleEnabled));
    finish(&mut engine);
    assert_eq!(engine.sim.ticks(), before.1);
    assert_eq!(engine.total_ticks, before.2);
    engine.command(Command::Action(2, SimulationAction::Tick));
    finish(&mut engine);
    assert_eq!(engine.propagation, Propagation::Compiled);
    assert_eq!(
        engine
            .sim
            .view(&[])
            .unwrap()
            .stored_value(ff)
            .unwrap()
            .number(),
        Some(1)
    );
}
