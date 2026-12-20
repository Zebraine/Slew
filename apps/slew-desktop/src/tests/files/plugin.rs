use super::*;
use crate::{tests::support::Temp, tests::support::plugins::fixture};

use std::fs;
#[test]
fn project_options_repairs_only_on_confirm_and_records_one_undoable_source_edit() {
    let temp = Temp::new();
    let (project, wasm) = fixture("test.repair", 1);
    let path = temp.path("project.circ");
    let original = slew_file::serialize(&project).unwrap();
    fs::write(&path, &original).unwrap();
    let candidate = temp.path("candidate.wasm");
    fs::write(&candidate, wasm).unwrap();
    let mut h = super::Harness::default();
    assert!(h.files.load(&path, &mut h.ws, &mut h.sim));
    h.click("Cancel");
    let before = h.ws.project().clone();
    let registry = h.files.plugins.clone();
    let repair = |h: &mut super::Harness| {
        h.click("Project");
        h.click("Project Options…");
        h.click("Resolve missing…");
        assert!(matches!(h.dialog(), Some(Dialog::Plugins(_))));
        assert!(!h.visible("Project Options"));
        h.click("Browse…");
        assert!(matches!(h.dialog(), Some(Dialog::PluginPicker { .. })));
        h.click("candidate.wasm");
        h.click("Open");
        h.click("Check");
        assert!(h.visible("Plugin ready"));
    };
    repair(&mut h);
    assert!(registry.same(&h.files.plugins));
    h.click("Cancel");
    assert!(!h.files.busy() && registry.same(&h.files.plugins));
    assert_eq!(h.ws.project(), &before);
    assert!(!h.ws.plugin_dependencies().next().unwrap().1);
    assert!(!h.files.present(&h.ws).dirty);
    assert_eq!(h.sim.plugin_failures().len(), 1);
    assert_eq!(fs::read_to_string(&path).unwrap(), original);

    repair(&mut h);
    h.click("Confirm");
    h.frame();
    assert!(!h.files.busy() && h.files.present(&h.ws).dirty);
    assert_eq!(h.ws.project().circuits, before.circuits);
    let (source, loaded) = h.ws.plugin_dependencies().next().unwrap();
    assert!(loaded);
    assert_eq!(Path::new(&source.path), candidate.canonicalize().unwrap());
    assert_eq!(h.files.plugins.manifests().count(), 1);
    assert!(h.sim.plugin_failures().is_empty());
    let output = before.main_circuit().circuit.components[0].id;
    assert_eq!(
        h.sim
            .view(&[])
            .unwrap()
            .port_value(output, 0)
            .unwrap()
            .number(),
        Some(1)
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), original);

    let active = h.files.plugins.clone();
    h.files
        .request(FileAction::ResolvePlugins, &mut h.ws, &mut h.sim);
    assert!(!h.files.busy() && active.same(&h.files.plugins));
    h.click_at(super::point(super::px(1050.), super::px(730.)));
    h.primary("z");
    assert_eq!(h.ws.project(), &before);
    assert!(!h.files.present(&h.ws).dirty);
}

#[test]
fn reappearing_recorded_module_resolves_without_an_empty_dialog_or_a_document_edit() {
    let temp = Temp::new();
    let (project, wasm) = fixture("test.reappeared", 0);
    let path = temp.path("project.circ");
    fs::write(&path, slew_file::serialize(&project).unwrap()).unwrap();
    let mut h = super::Harness::default();
    assert!(h.files.load(&path, &mut h.ws, &mut h.sim));
    h.click("Cancel");
    let before = h.ws.project().clone();
    fs::write(temp.path("missing.wasm"), wasm).unwrap();
    h.files
        .request(FileAction::ResolvePlugins, &mut h.ws, &mut h.sim);
    assert!(!h.files.busy());
    assert!(h.ws.plugin_dependencies().next().unwrap().1);
    assert_eq!(h.ws.project(), &before);
    assert!(!h.files.present(&h.ws).dirty);
}

#[test]
fn host_directory_loads_without_an_edit_and_only_confirmation_relocates() {
    let temp = Temp::new();
    let (project, wasm) = fixture("test.fallback", 1);
    let original = slew_file::serialize(&project).unwrap();
    let path = temp.path("project.circ");
    fs::write(&path, &original).unwrap();
    let dir = temp.path("modules");
    fs::create_dir(&dir).unwrap();
    let candidate = dir.join("missing.wasm");
    fs::write(&candidate, wasm).unwrap();
    let mut h = super::Harness::default();
    h.ws.host.fallback_directory = Some(dir);
    assert!(h.files.load(&path, &mut h.ws, &mut h.sim));
    assert!(!h.files.busy() && !h.files.present(&h.ws).dirty);
    assert!(h.ws.plugin_dependencies().next().unwrap().1 && h.ws.needs_plugin_resolution());
    let before = h.ws.project().clone();
    let registry = h.files.plugins.clone();
    for button in ["Cancel", "Confirm"] {
        h.click("Project");
        h.click("Project Options…");
        h.click("Resolve missing…");
        h.click("Check");
        assert!(h.visible("Plugin ready"));
        h.click(button);
        if button == "Cancel" {
            assert!(registry.same(&h.files.plugins));
            assert_eq!(h.ws.project(), &before);
            assert!(!h.files.present(&h.ws).dirty);
        }
    }
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    assert!(h.files.present(&h.ws).dirty && !h.ws.needs_plugin_resolution());
    assert_eq!(
        Path::new(&h.ws.project().plugin_sources[0].path),
        candidate.canonicalize().unwrap()
    );
    h.files.request(FileAction::Save, &mut h.ws, &mut h.sim);
    h.ws.host.fallback_directory = None;
    assert!(h.files.load(&path, &mut h.ws, &mut h.sim));
    assert!(!h.files.busy() && h.ws.plugin_dependencies().next().unwrap().1);
}
