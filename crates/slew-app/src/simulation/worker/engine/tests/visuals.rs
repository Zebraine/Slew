//! Compare the published view and every instance's raw four-state nets with
//! an eager simulator using the same modules, stimuli and wall-clock sample.
use super::super::*;
use slew_core::Kind;
use std::{fs, path::Path};

fn compare_instance(
    project: &Project,
    circuit: Id,
    path: &mut Vec<Id>,
    eager: &ProjectSimulator,
    deferred: &mut ProjectSimulator,
) {
    deferred.sync_visuals(path).unwrap();
    let expected = eager.view(path).unwrap();
    let actual = deferred.view(path).unwrap();
    assert!(
        actual
            .signal_nets()
            .map(|n| (n.value, n.width_mismatch))
            .eq(expected.signal_nets().map(|n| (n.value, n.width_mismatch))),
        "net mismatch at {path:?}"
    );
    let diagnostic = |d: slew_sim::Diagnostic| (d.problem, d.components, d.wires);
    assert_eq!(
        actual
            .diagnostics()
            .into_iter()
            .map(diagnostic)
            .collect::<Vec<_>>(),
        expected
            .diagnostics()
            .into_iter()
            .map(diagnostic)
            .collect::<Vec<_>>()
    );
    for c in &project.circuit(circuit).unwrap().circuit.components {
        if c.kind == Kind::Plugin {
            assert_eq!(actual.plugin_graphics(c.id), expected.plugin_graphics(c.id));
            assert!(
                actual.plugin_raster(c.id) == expected.plugin_raster(c.id),
                "raster mismatch for {}",
                c.id
            );
        }
    }
    for c in &project.circuit(circuit).unwrap().circuit.components {
        if let Kind::Subcircuit(child) = c.kind {
            path.push(c.id);
            compare_instance(project, child, path, eager, deferred);
            path.pop();
        }
    }
}

fn compare(file: &str, ticks: usize, stride: usize, audio_count: usize, rasters: usize) {
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(file);
    let project = Arc::new(slew_file::parse_native(&fs::read(&file).unwrap()).unwrap());
    let mut plugins = Registry::default();
    for source in &project.plugin_sources {
        plugins
            .load(&fs::read(file.parent().unwrap().join(&source.path)).unwrap())
            .unwrap();
    }
    let mut engine = Engine::default();
    engine.command(Command::Configure(Context {
        revision: 1,
        root: project.main,
        circuit: project.main,
        project: project.clone(),
        path: vec![],
        language: Language::English,
        plugins: plugins.clone(),
    }));
    let mut eager = ProjectSimulator::default();
    eager.set_plugins(plugins);
    eager.synchronize(&project, project.main);
    if let Some(seconds) = engine.last_wall_clock {
        eager.sync_wall_clock(seconds);
    }
    let mut audio = 0;
    let mut graphics = false;
    for tick in 0..=ticks {
        for sim in [&mut eager, &mut engine.sim] {
            if tick > 0 {
                assert!(sim.tick());
            }
            sim.settle().unwrap();
        }
        let batch = eager.drain_audio();
        assert_eq!(engine.sim.drain_audio(), batch, "tick {tick}");
        audio += batch.len();
        if tick % stride == 0 || tick == ticks {
            let view = engine.snapshot().unwrap().view;
            let reference = crate::simulation::view::present_project(
                &project.main_circuit().circuit,
                &eager,
                &[],
            );
            assert!(view.enabled && view.plugin_error_count == 0);
            assert_eq!(view.plugin_graphics, reference.plugin_graphics);
            assert!(view.plugin_rasters == reference.plugin_rasters);
            assert_eq!(view.plugin_rasters.len(), rasters);
            graphics |= view.plugin_graphics.values().any(|g| !g.is_empty());
            compare_instance(&project, project.main, &mut vec![], &eager, &mut engine.sim);
            assert!(engine.sim.drain_audio().is_empty());
        }
    }
    assert!(graphics);
    assert_eq!(audio, audio_count);
}

#[test]
fn course_pipeline_matches_eager_across_snapshots() {
    compare("course/pipeline-interrupt.lrs", 256, 17, 0, 0);
}

#[test]
fn lumenos_greeter_matches_eager_including_boot_audio_and_both_rasters() {
    compare("cli/lumenOS/lumen_soc.lrs", 12_000, 251, 3, 2);
}
