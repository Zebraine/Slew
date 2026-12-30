use super::support::Temp;
use crate::plugins::{PluginLoader, Resolution};
use slew_core::{Component, Kind, Point, Project, plugin::PluginSource};
use slew_editor::libraries::{LibraryStatus, preview_library_update};
use slew_file::{
    bundle::{
        BundleDependencyMode, BundledWasm, ExportBundleOptions, ImportBundleOptions, export_bundle,
        import_bundle, inspect_bundle,
    },
    libraries::{
        LibrarySearchPaths, LibraryTier, inspect_circuit_library, resolve_circuit_library, sha256,
    },
    native::IdentityAssignments,
    parse_native, serialize_native,
};
use slew_plugin::{
    Plugin,
    store::{resolve_bundled_wasm, validate_bundled_wasm},
};
use slew_plugin_api::interaction::{InputEvent, Key};
use slew_plugin_fixtures::keyboard as keyboard_module;
use slew_sim::ProjectSimulator;
use std::fs;

fn validate(project: &Project, m: &BundledWasm) -> Result<(), String> {
    validate_bundled_wasm(m.tools(project), &m.plugin, &m.version, &m.bytes)
}

fn upstream(dir: &Temp) -> Project {
    fs::write(dir.path("input.wasm"), keyboard_module()).unwrap();
    let tool = Plugin::load(keyboard_module())
        .unwrap()
        .manifest()
        .components()
        .remove(0);
    let mut p = Project::default();
    p.plugin_sources.push(PluginSource {
        plugin: tool.plugin.clone(),
        version: tool.version.clone(),
        path: "input.wasm".into(),
        fallback: String::new(),
    });
    let circuit = &mut p.main_circuit_mut().circuit;
    circuit.add_component(Component::from_plugin(tool, Point::new(100, 100)));
    let mut pin = Component::new(Kind::Pin, Point::new(300, 100));
    pin.output = true;
    pin.bits = 8;
    circuit.add_component(pin);
    p.refresh_interfaces(false);
    IdentityAssignments::default().complete(&mut p).unwrap();
    p
}

fn options() -> ExportBundleOptions {
    ExportBundleOptions {
        project_name: "Board.lrs".into(),
        include_library_sources: true,
    }
}

#[test]
fn vendored_wasm_reopens_and_drives_the_parent_in_both_bundle_modes() {
    let dir = Temp::new();
    let path = dir.path("Controller.lrs");
    fs::write(&path, serialize_native(&upstream(&dir)).unwrap()).unwrap();
    let library = inspect_circuit_library(&path).unwrap();
    let mut editor = slew_editor::Editor::<()>::default();
    let child = editor
        .import_circuit_library(library.source, &library.project, &[])
        .unwrap()[0];
    let mut project = editor.session.project;
    let at = Point::new(300, 200);
    let instance = project.instance(child, at).unwrap();
    let circuit = &mut project.main_circuit_mut().circuit;
    circuit.add_component(instance);
    let mut pin = Component::new(Kind::Pin, at);
    pin.output = true;
    pin.bits = 8;
    circuit.add_component(pin);
    project.refresh_interfaces(false);
    IdentityAssignments::default()
        .complete(&mut project)
        .unwrap();
    let original = serialize_native(&project).unwrap();
    let export = || {
        export_bundle(
            &project,
            options(),
            &Default::default(),
            resolve_bundled_wasm,
        )
        .unwrap()
    };
    let (bytes, summary) = export();
    assert_eq!(export().0, bytes);
    assert_eq!(serialize_native(&project).unwrap(), original);
    assert_eq!(summary.project_version, 2);
    assert_eq!(summary.circuits.count, 2);
    assert_eq!(summary.wasm_modules[0].sha256, sha256(keyboard_module()));
    assert_eq!(
        summary.circuit_libraries[0].sha256,
        project.circuit_libraries[0].content_sha256
    );
    assert!(
        !bytes
            .windows(dir.0.as_os_str().len())
            .any(|b| b == dir.0.as_os_str().as_encoded_bytes())
    );
    fs::remove_file(path).unwrap();
    fs::remove_file(dir.path("input.wasm")).unwrap();
    assert_eq!(inspect_bundle(&bytes, validate).unwrap(), summary);

    for global in [false, true] {
        let destination = dir.path(if global { "global" } else { "local" });
        let store = dir.path("store");
        let mode = if global {
            BundleDependencyMode::Global {
                user_library_dir: store.clone(),
            }
        } else {
            BundleDependencyMode::Local
        };
        let imported = import_bundle(
            &bytes,
            ImportBundleOptions {
                destination_dir: destination.clone(),
                mode,
                ..Default::default()
            },
            validate,
        )
        .unwrap();
        let paths = LibrarySearchPaths {
            project_dir: Some(destination.clone()),
            user_dir: global.then_some(store),
            ..Default::default()
        };
        let disk = fs::read(&imported.project_path).unwrap();
        assert_eq!(sha256(&disk), imported.project_sha256);
        let p = parse_native(&disk).unwrap();
        assert_eq!(serialize_native(&p).unwrap(), disk);
        let source = &p.circuit_libraries[0];
        let hit = resolve_circuit_library(source, &paths).unwrap();
        assert_eq!(
            hit.tier,
            if global {
                LibraryTier::Global
            } else {
                LibraryTier::Project
            }
        );
        assert_eq!(hit.sha256, source.content_sha256);
        let preview = preview_library_update(&p, &source.id, &hit.project, &hit.sha256).unwrap();
        assert_eq!(preview.status, LibraryStatus::Synced);
        assert_eq!(hit.path, imported.circuit_libraries[0].path);
        let resolved = Resolution::prepare(
            PluginLoader::default(),
            &p,
            destination,
            paths,
            vec![],
            &Default::default(),
        );
        assert!(!resolved.missing());
        assert_eq!(
            resolved.rows[0].found.as_ref().unwrap(),
            &imported.wasm_modules[0].path
        );

        let main = &p.main_circuit().circuit;
        let instance = main
            .components
            .iter()
            .find(|c| matches!(c.kind, Kind::Subcircuit(_)))
            .unwrap()
            .id;
        let output = main
            .components
            .iter()
            .find(|c| c.kind == Kind::Pin)
            .unwrap()
            .id;
        let keyboard = p
            .circuits
            .iter()
            .find(|d| d.is_read_only())
            .unwrap()
            .circuit
            .components
            .iter()
            .find(|c| c.kind == Kind::Plugin)
            .unwrap()
            .id;
        let mut sim = ProjectSimulator::default();
        sim.set_plugins(resolved.registry());
        sim.synchronize(&p, p.main);
        sim.settle().unwrap();
        let value =
            |s: &ProjectSimulator| s.view(&[]).unwrap().port_value(output, 0).unwrap().number();
        assert_eq!(value(&sim), Some(0));
        for (key, pressed, expected) in [
            (Key::ArrowLeft, true, 4),
            (Key::ArrowUp, true, 5),
            (Key::ArrowLeft, false, 1),
        ] {
            let event = InputEvent::Key { key, pressed };
            assert!(sim.plugin_action(&[instance], keyboard, "key".into(), event.argument()));
            sim.settle().unwrap();
            assert_eq!(value(&sim), Some(expected));
            assert_eq!(sim.pending_count(), 0);
        }
    }
}

#[test]
fn missing_mismatched_or_invalid_wasm_cannot_be_transferred() {
    let dir = Temp::new();
    let mut project = upstream(&dir);
    let paths = LibrarySearchPaths {
        project_dir: Some(dir.0.clone()),
        ..Default::default()
    };
    let export = |p| export_bundle(p, options(), &paths, resolve_bundled_wasm);
    fn tool(p: &mut Project) -> &mut Component {
        &mut p.main_circuit_mut().circuit.components[0]
    }
    let mut wrong = project.clone();
    wrong.plugin_sources[0].version = "2".into();
    tool(&mut wrong).plugin.as_mut().unwrap().version = "2".into();
    assert!(export(&wrong).unwrap_err().0.contains("version"));
    tool(&mut project)
        .plugin
        .as_mut()
        .unwrap()
        .tool
        .name
        .push('!');
    assert!(export(&project).unwrap_err().0.contains("definition"));
    fs::remove_file(dir.path("input.wasm")).unwrap();
    assert!(export(&project).unwrap_err().0.contains("Cannot bundle"));
    let destination = dir.path("untouched");
    for wasm in [keyboard_module(), b"\0asm\x01\0\0\0"] {
        // Emulate an untrusted producer with a correct digest but the wrong
        // saved definition or no ABI entry point.
        let (bad, _) = export_bundle(&project, options(), &paths, |_, _, _| {
            Ok(("input.wasm".into(), wasm.to_vec()))
        })
        .unwrap();
        assert!(inspect_bundle(&bad, validate).is_err());
        let opts = ImportBundleOptions {
            destination_dir: destination.clone(),
            ..Default::default()
        };
        assert!(import_bundle(&bad, opts, validate).is_err());
        assert!(!destination.exists());
    }
}
