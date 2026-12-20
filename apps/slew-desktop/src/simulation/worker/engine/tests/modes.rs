use crate::simulation::worker::engine::*;
use slew_core::{Component, Kind, Point};

use super::support::*;

#[test]
fn automatic_and_resumed_runs_sample_after_combinational_convergence() {
    let (mut engine, data, clock, ff) = compiled_engine();
    finish(&mut engine);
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
            engine.advance();
            assert_eq!(engine.sim.steps(), before);
            assert!(engine.sim.pending_count() > 0);
            engine.command(Command::Action(1, SimulationAction::ToggleEnabled));
        }
        finish(&mut engine);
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
fn level_triggered_register_file_stays_compiled_across_edits() {
    let (mut engine, _, _, _) = compiled_engine();
    finish(&mut engine);
    let mut context = engine.context.clone().unwrap();
    context.language = Language::SimplifiedChinese;
    engine.command(Command::Configure(context.clone()));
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
    let plugin = Arc::make_mut(&mut context.project)
        .main_circuit_mut()
        .circuit
        .add_component(Component::from_plugin(definition, Point::new(2000, 500)));
    engine.command(Command::Configure(context.clone()));
    finish(&mut engine);
    assert!(engine.snapshot().unwrap().view.plugin_errors.is_empty());
    Arc::make_mut(&mut context.project)
        .main_circuit_mut()
        .circuit
        .components
        .retain(|c| c.id != plugin);
    engine.command(Command::Configure(context));
    finish(&mut engine);
    engine.command(Command::NewDocument);
    assert!(engine.snapshot().is_none());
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
        finish(&mut engine);
        engine.command(Command::Action(
            revision,
            SimulationAction::SetInput { id: data, value: 1 },
        ));
        engine.command(Command::Action(
            revision,
            SimulationAction::PokeClock { id: clock },
        ));
        finish(&mut engine);
        // The data path is longer than the clock path.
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
fn pause_mid_closure_preserves_pending_work_until_resumed() {
    let (mut engine, data, _, ff) = compiled_engine();
    finish(&mut engine);
    engine.command(Command::Action(
        1,
        SimulationAction::SetInput { id: data, value: 1 },
    ));
    finish(&mut engine);
    engine.command(Command::Action(1, SimulationAction::Tick));
    engine.sim.step_batch().unwrap();
    assert!(engine.sim.pending_count() > 0);
    engine.command(Command::Action(1, SimulationAction::ToggleEnabled));
    let before = (engine.sim.steps(), engine.sim.ticks(), engine.total_ticks);
    let mut context = engine.context.clone().unwrap();
    context.revision = 2;
    context.language = Language::SimplifiedChinese;
    engine.command(Command::Configure(context));
    assert!(!engine.sim.enabled());
    assert_eq!(
        before,
        (engine.sim.steps(), engine.sim.ticks(), engine.total_ticks)
    );
    engine.advance();
    assert_eq!(engine.sim.steps(), before.0);
    assert!(engine.sim.pending_count() > 0);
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
