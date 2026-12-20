use super::*;
use slew_core::{Component, Kind, Point, Project};

#[test]
fn project_options_navigates_and_records_main_against_the_file_baseline() {
    let mut h = super::Harness::default();
    let temp = crate::tests::support::Temp::new();
    let path = temp.path("overview.circ");
    let mut project = Project::default();
    let child = project.add("second".into()).unwrap();
    let original = project.main;
    let pin = project
        .main_circuit_mut()
        .circuit
        .add_component(Component::new(Kind::Pin, Point::ZERO));
    h.files.storage.open_legacy_fixture(&project, &path);
    h.ws.replace_project(project);
    let document = h.files.present(&h.ws);
    assert_eq!(document.path.as_deref(), Some(path.as_path()));
    assert!(!document.dirty);

    let open_overview = |h: &mut super::Harness| {
        h.click("Project");
        h.click("Project Options…");
        assert!(h.visible("Project Options"));
    };
    open_overview(&mut h);
    h.click("open-1");
    assert!(!h.visible("Project Options"));
    assert_eq!(h.ws.active_circuit(), child);
    assert_eq!(h.ws.project().main, original);
    assert!(!h.files.present(&h.ws).dirty);
    open_overview(&mut h);
    // The first row is already main; its disabled action has no effect.
    h.click("main-0");
    assert!(!h.files.present(&h.ws).dirty);
    // Open the original again, then promote the other row without navigating to it.
    h.click("open-0");
    h.frame();
    slew_app::test_support::apply_project(
        &mut h.sim,
        &[],
        slew_editor::SimulationAction::SetInput { id: pin, value: 1 },
    );
    open_overview(&mut h);
    h.click("main-1");
    assert_eq!(h.ws.active_circuit(), original);
    assert_eq!(h.ws.project().main, child);
    assert!(h.files.present(&h.ws).dirty);
    assert!(h.visible("Unsaved changes"));
    assert_eq!(h.sim.input(pin).unwrap().number(), Some(1));
    h.click("Close");
    h.click_at(super::point(super::px(1050.), super::px(730.)));
    for (key, main, dirty) in [("z", original, false), ("shift-z", child, true)] {
        h.primary(key);
        assert_eq!(h.ws.project().main, main);
        assert_eq!(h.ws.active_circuit(), original);
        assert_eq!(h.files.present(&h.ws).dirty, dirty);
        h.frame();
        assert_eq!(h.sim.input(pin).unwrap().number(), Some(1));
    }
    open_overview(&mut h);
    h.click("Load Plugin…");
    assert!(matches!(h.dialog(), Some(Dialog::Picker(ref picker)) if picker.mode == Mode::Plugin));
    assert!(!h.visible("Project Options"));
}

#[test]
fn label_bearing_placements_reopen_with_serif_and_joystick_keeps_its_native_font() {
    let dir = crate::tests::support::Temp::new();
    for (name, kind) in [
        ("Joystick", Kind::Joystick),
        ("PLA ROM", Kind::PlaRom),
        ("Pin", Kind::Pin),
    ] {
        let path = dir.path(&format!("{name}.circ"));
        let mut h = super::Harness::default();
        h.ws.apply_settings(slew_editor::Settings {
            default_font_family: slew_editor::FontPreset::Serif,
            default_font_bold: true,
            default_font_italic: true,
            default_font_size: Some(24),
            ..h.ws.preferences()
        });
        h.click("Components");
        h.click("Search");
        h.text(&name[..name.len() - 1]);
        h.click(name);
        h.click_at(super::point(super::px(650.), super::px(300.)));
        let placed = &h.ws.circuit().components;
        assert_eq!(placed.len(), 1, "{name}");
        assert_eq!(placed[0].kind, kind);
        let font = &placed[0].font;
        if kind.has_label() {
            assert_eq!(
                (font.family.as_str(), font.size, font.bold, font.italic),
                ("Serif", 24, true, true)
            );
        } else {
            assert_eq!(font.size, 12);
        }
        h.files.storage.open_legacy_fixture(h.ws.project(), &path);
        let saved = std::fs::read_to_string(&path).unwrap();
        if !kind.has_label() {
            assert!(!saved.contains("name=\"labelfont\"") && !saved.contains("name=\"font\""));
        }
        let (loaded, warnings) = Storage::new().load(&path).unwrap();
        assert!(warnings.is_empty());
        assert_eq!(&loaded.main_circuit().circuit.components, placed);
    }
}

#[test]
fn placing_and_reopening_unary_gates_preserves_their_sizes() {
    use slew_core::{Gate, GateSize};
    let dir = crate::tests::support::Temp::new();
    let path = dir.path("unary.circ");
    let mut h = super::Harness::default();
    h.click("Components");
    h.click("Gates");
    for (gate, default, x) in [
        (Gate::Not, GateSize::Medium, 650.0),
        (Gate::Buffer, GateSize::Wide, 750.0),
        (Gate::Not, GateSize::Wide, 850.0),
    ] {
        h.ws.apply_settings(slew_editor::Settings {
            default_gate_size: default,
            ..h.ws.preferences()
        });
        h.click(gate.name());
        h.click_at(super::point(super::px(x), super::px(300.)));
    }
    let components = &h.ws.circuit().components;
    let expected = [
        (Kind::Gate(Gate::Not), GateSize::Narrow),
        (Kind::Gate(Gate::Buffer), GateSize::Narrow),
        (Kind::Gate(Gate::Not), GateSize::Wide),
    ];
    assert!(
        components
            .iter()
            .map(|c| (c.kind, c.gate_options.size))
            .eq(expected)
    );
    h.files.storage.open_legacy_fixture(h.ws.project(), &path);
    let (loaded, warnings) = Storage::new().load(&path).unwrap();
    assert!(warnings.is_empty());
    assert_eq!(&loaded.main_circuit().circuit.components, components);
}

#[test]
fn dark_artwork_preference_preserves_saved_project_bytes_on_reopen() {
    use slew_core::{Geometry, Paint};
    let temp = crate::tests::support::Temp::new();
    let (mut project, wasm) = crate::tests::support::plugins::fixture("test.contrast", 1);
    let module = temp.path("ink.wasm");
    std::fs::write(&module, wasm).unwrap();
    let module = module.canonicalize().unwrap().to_str().unwrap().to_owned();
    project.plugin_sources[0].path = module.clone();
    project.plugin_sources[0].fallback = module;
    let child = project.add("Artwork".into()).unwrap();
    let def = project.circuit_mut(child).unwrap();
    let mut artwork = def.editable_appearance();
    artwork
        .add(
            Geometry::Poly {
                points: vec![Point::ZERO, Point::new(10, 30)],
                closed: false,
            },
            Paint::default(),
        )
        .unwrap();
    def.circuit.appearance = Some(artwork);
    let instance = project.instance(child, Point::new(220, 160)).unwrap();
    project.main_circuit_mut().circuit.add_component(instance);

    let path = temp.path("artwork.circ");
    let mut h = super::Harness::default();
    h.files
        .storage
        .save(
            &project,
            &path,
            SaveMode::Selected(ProjectFormat::Circ, None),
            false,
        )
        .unwrap();
    let original = std::fs::read(&path).unwrap();
    assert!(h.files.load(&path, &mut h.ws, &mut h.sim));
    let loaded = h.ws.project().clone();
    for enabled in [false, true] {
        h.ws.apply_settings(slew_editor::Settings {
            theme: slew_editor::ThemeMode::Dark,
            dark_artwork_contrast: enabled,
            ..h.ws.preferences()
        });
        h.frame();
        assert!(!h.files.present(&h.ws).dirty);
        h.files.request(FileAction::Save, &mut h.ws, &mut h.sim);
        assert!(!h.files.busy());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert!(h.files.load(&path, &mut h.ws, &mut h.sim));
        assert_eq!(h.ws.project(), &loaded);
    }
}
