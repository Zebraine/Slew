use super::super::*;
use crate::{tests::support::Temp, tests::support::plugins::fixture};
use slew_sim::ProjectSimulator as Simulator;
use std::fs;
#[test]
fn missing_and_invalid_confirm_keep_static_definitions_and_valid_plugins_running() {
    let temp = Temp::new();
    let (mut project, a) = fixture("test.a", 1);
    let (b, bytes_b) = fixture("test.b", 0);
    let mut second = b.main_circuit().circuit.components[0].clone();
    second.position.x += 100;
    project.main_circuit_mut().circuit.add_component(second);
    project.plugin_sources[0].path = "a.wasm".into();
    project.plugin_sources.extend(b.plugin_sources);
    fs::write(temp.path("a.wasm"), a).unwrap();
    fs::write(temp.path("b.wasm"), &bytes_b).unwrap();
    let path = temp.path("circuit.circ");
    let original = slew_file::serialize(&project).unwrap();
    fs::write(&path, &original).unwrap();
    for replacement in ["", "still-missing.wasm", "a.wasm", "b.wasm"] {
        let mut files = Files::default();
        let mut workspace = Workspace::default();
        let mut sim = Simulator::default();
        // A previously loaded module must not hide a missing dependency in this file.
        files.plugins.load(&bytes_b).unwrap();
        files.load(&path, &mut workspace, &mut sim);
        if !replacement.is_empty() {
            let dialog = files.dialog.take().unwrap();
            files.respond(dialog, Response::Cancel, &mut workspace, &mut sim);
            let active = files.plugins.clone();
            files.request(FileAction::ResolvePlugins, &mut workspace, &mut sim);
            assert!(active.same(&files.plugins));
        }
        let Dialog::Plugins(mut resolution) =
            files.dialog.take().expect("missing dependency dialog")
        else {
            panic!("wrong dialog")
        };
        assert!(resolution.rows[0].loaded.is_some());
        assert!(resolution.rows[1].loaded.is_none());
        let before = workspace.project().clone();
        resolution.rows[1].location = replacement.into();
        files.respond(
            Dialog::Plugins(resolution),
            Response::ConfirmPlugins,
            &mut workspace,
            &mut sim,
        );
        assert!(!files.busy());
        sim.synchronize(workspace.project(), workspace.project().main);
        sim.settle().unwrap();
        let c = &workspace.project().main_circuit().circuit;
        let view = sim.view(&[]).unwrap();
        assert_eq!(
            view.port_value(c.components[0].id, 0).unwrap().number(),
            Some(1)
        );
        if replacement == "b.wasm" {
            assert!(sim.plugin_failures().is_empty());
            assert_eq!(
                view.port_value(c.components[1].id, 0).unwrap().number(),
                Some(0)
            );
            assert!(files.storage.dirty(workspace.project()));
        } else {
            assert_eq!(sim.plugin_failures().len(), 1);
            assert_eq!(view.plugin_graphics(c.components[1].id).unwrap(), &[]);
            assert_eq!(
                view.port_value(c.components[1].id, 0).unwrap().bit(0),
                slew_sim::Bit::Error
            );
            assert_eq!(workspace.project(), &before);
            assert!(!files.storage.dirty(workspace.project()));
            let presented = crate::simulation::present_project(&c.clone(), &sim, &[]);
            assert!(presented.plugin_errors.contains_key(&c.components[1].id));
        }
        assert_eq!(workspace.project().circuits, before.circuits);
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
    }
}
#[test]
fn browse_cancel_keeps_resolution_and_new_clears_old_catalogue() {
    let temp = Temp::new();
    let (project, _) = fixture("test.a", 1);
    let path = temp.path("circuit.circ");
    fs::write(&path, slew_file::serialize(&project).unwrap()).unwrap();
    let mut files = Files::default();
    let mut workspace = Workspace::default();
    let mut sim = Simulator::default();
    files.load(&path, &mut workspace, &mut sim);
    let dialog = files.dialog.take().unwrap();
    files.respond(dialog, Response::BrowsePlugin(0), &mut workspace, &mut sim);
    let dialog = files.dialog.take().unwrap();
    assert!(matches!(dialog, Dialog::PluginPicker { .. }));
    files.respond(dialog, Response::Cancel, &mut workspace, &mut sim);
    let dialog = files.dialog.take().unwrap();
    assert!(matches!(dialog, Dialog::Plugins(_)));
    files.respond(dialog, Response::ConfirmPlugins, &mut workspace, &mut sim);
    assert!(!files.busy());
    files.request(FileAction::New, &mut workspace, &mut sim);
    assert_eq!(workspace.project(), &slew_core::Project::default());
    assert_eq!(files.plugins.manifests().count(), 0);
}

#[test]
fn reopening_a_project_checks_the_module_at_its_recorded_path() {
    let temp = Temp::new();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let project = temp.path("examples/cli/register-file.lrs");
    let source = temp.path("plugins/course/course.wasm");
    fs::create_dir_all(project.parent().unwrap()).unwrap();
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    let original = fs::read(root.join("examples/cli/register-file.lrs")).unwrap();
    fs::write(&project, &original).unwrap();

    let mut h = super::Harness::default();
    h.files = Files::for_desktop(Some(h.config_dir.path("recovery")), &mut h.ws);
    fs::copy(root.join("plugins/course/course.wasm"), &source).unwrap();
    assert!(h.files.load(&project, &mut h.ws, &mut h.sim));
    assert!(!h.files.busy());
    assert_eq!(h.files.plugins.manifests().next().unwrap().abi, 5);
    assert!(!h.files.present(&h.ws).dirty);
    // A cached module must never mask invalid bytes at the same path.
    fs::write(&source, b"invalid").unwrap();
    h.files.load(&project, &mut h.ws, &mut h.sim);
    assert!(matches!(h.files.dialog, Some(Dialog::Plugins(_))));
    assert_eq!(fs::read(&project).unwrap(), original);
}
