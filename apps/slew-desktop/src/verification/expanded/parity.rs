#![forbid(unsafe_code)]
use super::*;
use slew_app::{
    dialogs::{Event, picker::Op},
    test_support::Temp,
};
pub(super) const PRIMARY: Mods = Mods {
    cmd: true,
    ctrl: true,
    ..Mods::NONE
};

#[test]
fn loading_banner_cancels_only_the_pending_open() {
    let mut w = TestWindow::new(0);
    let original = w.rt.state.doc.path.clone();
    for escape in [false, true] {
        let (started, running) = std::sync::mpsc::channel();
        let (finished, joined) = std::sync::mpsc::channel();
        let s = &mut w.rt.state;
        s.session.block_preparation(&mut s.m, started, finished);
        running.recv_timeout(Duration::from_secs(5)).unwrap();
        w.rt.invalidate();
        w.frame(None);
        w.dialog_shell(&[]);
        assert!(w.rt.presented("dismiss").is_some());
        assert!(w.rt.elements().iter().any(|n| {
            n.key.as_deref() == Some("dismiss")
                && n.help
                    .as_deref()
                    .is_some_and(|h| h.contains("cancellation"))
        }));
        if escape {
            w.key(Key::Escape, Mods::NONE)
        } else {
            w.click("dismiss")
        }
        joined.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(!w.rt.state.session.loading());
        assert_eq!(w.rt.state.doc.path, original);
        assert!(!w.rt.state.doc.dirty);
        assert!(w.rt.presented("dismiss").is_none());
    }
    w.close();
}

#[test]
fn picker_double_click_history_raw_guard_and_save_filter() {
    let files = Temp::new();
    let root = files.0.canonicalize().unwrap();
    let child = root.join("folder");
    fs::create_dir(&child).unwrap();
    fs::write(root.join("native.lrs"), "").unwrap();
    fs::write(root.join("legacy.circ"), "").unwrap();
    let mut w = TestWindow::new(0);
    w.act(A::File(F::SaveAs));
    w.picker_ready();
    w.act(A::Panel(Event::Picker(Op::Visit(root.clone()))));
    w.picker_ready();
    let directory = |w: &TestWindow| w.rt.state.panels.picker().unwrap().directory.clone();
    assert_eq!(
        w.rt.state.panels.picker().unwrap().entries()[1].0,
        root.join("native.lrs")
    );
    w.click("entry0");
    assert_eq!(directory(&w), root);
    w.click("entry0");
    w.picker_ready();
    assert_eq!(directory(&w), child);
    w.click("back");
    w.picker_ready();
    assert_eq!(directory(&w), root);
    w.click("forward");
    w.picker_ready();
    assert_eq!(directory(&w), child);
    w.key(Key::Command('l'), PRIMARY);
    w.replace("rawPath", root.to_str().unwrap());
    w.click("submit");
    assert_eq!(directory(&w), child);
    assert!(w.rt.state.panels.picker().unwrap().raw);
    w.key(Key::Escape, Mods::NONE);
    assert_eq!(directory(&w), child);
    w.key(Key::Command('l'), PRIMARY);
    w.replace("rawPath", root.to_str().unwrap());
    w.key(Key::Enter, Mods::NONE);
    w.picker_ready();
    assert_eq!(directory(&w), root);
    w.click("circ");
    w.picker_ready();
    let p = w.rt.state.panels.picker().unwrap();
    assert_eq!(p.entries().len(), 2);
    assert_eq!(p.entries()[1].0, root.join("legacy.circ"));
    w.submit_path(&root.join("bad.lrs"));
    assert!(w.rt.state.panels.picker().unwrap().error.is_some());
    assert!(!root.join("bad.lrs").exists());
    w.click("cancel");
    for accept in [false, true] {
        w.act(A::File(F::ChoosePluginFallback));
        w.picker_ready();
        w.act(A::Panel(Event::Picker(Op::Visit(root.clone()))));
        w.picker_ready();
        assert_eq!(
            w.rt.state.panels.picker().unwrap().entries(),
            &[(child.clone(), true)]
        );
        w.click("entry0");
        w.click(if accept { "submit" } else { "cancel" });
        w.until(|s| s.panels.host.is_none());
        assert_eq!(
            w.rt.state.m.host.fallback_directory.as_ref(),
            accept.then_some(&child)
        );
    }
    w.close()
}

#[test]
fn catalogue_rename_and_safe_remove_preserve_the_parent_view() {
    let mut c = slew_core::Circuit::default();
    c.add_component(Component::new(Kind::Pin, Point::new(100, 100)));
    let mut project = Project::single("Parent", c);
    let id = project.add("Child".into()).unwrap();
    project.circuit_mut(id).unwrap().circuit.agent_ids.circuit = Some(3);
    let mut w = fixture("catalogue-child", &project);
    let component = w.rt.state.m.editor.session.circuit.components[0].id;
    w.act(A::Issue([component].into()));
    let view = |w: &TestWindow| {
        let s = &w.rt.state;
        (
            s.m.active_circuit(),
            s.m.editor.tool,
            s.m.editor.session.selection.clone(),
            s.view.camera.offset,
            s.view.camera.zoom,
        )
    };
    let before = view(&w);
    let key = format!("circuit{id}");
    w.reveal_and_click(&key);
    w.key(Key::Function(2), Mods::NONE);
    w.replace("name", "Other");
    w.key(Key::Escape, Mods::NONE);
    assert!(!w.rt.state.blocked());
    assert_eq!(view(&w), before);
    w.click(&key);
    w.key(Key::Delete, Mods::NONE);
    assert!(matches!(w.rt.state.shell.modal, Some(Modal::Remove(_))));
    w.key(Key::Enter, Mods::NONE);
    assert_eq!(view(&w), before);
    assert!(w.rt.state.m.project().named("Child").is_some());
    w.click(&key);
    w.key(Key::Function(2), Mods::NONE);
    w.replace("name", "Renamed");
    w.key(Key::Enter, Mods::NONE);
    assert_eq!(w.rt.state.m.project().named("Renamed").unwrap().id, id);
    assert_eq!(view(&w), before);
    w.close();
}

#[test]
fn appearance_export_uses_an_independent_camera_and_matches_the_artwork() {
    use slew_editor::{Camera, Vec2F, geometry::ZoomEvent};
    let mut w = TestWindow::new(0);
    w.reveal_and_click("appearance");
    assert!(w.rt.state.art());
    let initial = Camera {
        zoom: 1.5,
        offset: Vec2F::new(120., 110.),
    };
    w.rt.state.view.camera = initial;
    let settings = &mut w.rt.state.m.settings;
    settings.invert_wheel_zoom = true;
    settings.show_grid = false;
    settings.show_origin_marker = false;
    w.act(A::File(F::ExportImage));
    let camera = |w: &TestWindow| {
        assert_eq!(w.rt.state.view.camera.offset, initial.offset);
        assert_eq!(w.rt.state.view.camera.zoom, initial.zoom);
        let Some(H::ExportPreview(p)) = &w.rt.state.panels.host else {
            panic!("missing preview")
        };
        p.camera
    };
    let ([left, top, _, _], _) = w.rt.presented("preview").unwrap();
    let anchor = Vec2F::new(85., 75.);
    let (x, y) = (left + anchor.x, top + anchor.y);
    let mut expected = initial;
    for b in [PointerButton::Middle, PointerButton::Primary] {
        w.rt.button_down(x, y, b);
        w.rt.pointer_move(x + 23., y - 12.);
        w.rt.button_up(x + 23., y - 12., b);
        w.frame(None);
        expected.pan(Vec2F::new(23., -12.));
        assert_eq!(camera(&w).offset, expected.offset);
    }
    w.rt.wheel_event(rune::WheelEvent::new(0., 40.).at(x, y));
    expected.scroll(ZoomEvent::Points(40.), anchor, true);
    w.frame(None);
    assert_eq!(camera(&w).zoom, expected.zoom);
    w.rt.magnify_event(rune::MagnifyEvent::new(0.5).at(x, y));
    expected.scroll(ZoomEvent::Pinch(1.5), anchor, true);
    w.frame(None);
    assert!(
        (camera(&w).offset - expected.offset).length() < 0.01,
        "{:?} vs {expected:?}",
        camera(&w)
    );
    w.click("actual");
    assert_eq!(camera(&w).zoom, 1.);
    w.click("fit");
    w.click("match");
    assert_eq!(camera(&w).offset, initial.offset);
    assert_eq!(camera(&w).zoom, initial.zoom);
    let files = Temp::new();
    let path = files.path("appearance.png");
    let state = &w.rt.state;
    let Some(H::ExportPreview(p)) = &state.panels.host else {
        unreachable!()
    };
    let scene = slew_render::SceneSink::with_fonts(1., state.fonts.clone());
    scene.appearance(
        &state.m.editor,
        &state.m.appearance,
        &state.m.display_settings(),
        &slew_editor::input::CanvasInput {
            camera: initial,
            rect: p.rect.get(),
            blocked: true,
            ..Default::default()
        },
    );
    let png = slew_render::cpu::png(&scene, p.rect.get(), &scene.take()).unwrap();
    w.click("capture");
    w.picker_ready();
    w.submit_path(&path);
    assert_eq!(fs::read(&path).unwrap(), png);
    let image = image::open(path).unwrap().into_rgba8();
    assert!(image.pixels().any(|p| p != image.get_pixel(0, 0)));
    w.click("dismiss");
    w.close();
}

#[test]
fn export_size_guards_and_localized_compact_picker() {
    let mut w = TestWindow::new(0);
    w.rt.state.m.settings.ui_scale = slew_editor::UiScale::P150;
    w.rt.set_viewport((1440., 900.), 1.);
    w.act(A::File(F::ExportImage));
    for (key, value) in [("scale", "8"), ("scale", "NaN"), ("previewZoom", "0")] {
        if key == "previewZoom" {
            w.click("exportScale1");
            assert!(w.rt.presented("previewError").is_none());
        }
        w.replace(key, value);
        assert!(w.rt.presented("previewError").is_some(), "{value}");
        w.click("capture");
        assert!(matches!(w.rt.state.panels.host, Some(H::ExportPreview(_))));
    }
    w.click("dismiss");
    assert!(!w.rt.state.blocked(), "invalid export cancellation");
    let files = Temp::new();
    fs::write(files.path("visible.PNG"), []).unwrap();
    fs::write(files.path("hidden.circ"), []).unwrap();
    w.rt.set_viewport((720., 480.), 1.);
    for (language, theme) in Language::ALL
        .into_iter()
        .zip([ThemeMode::Light, ThemeMode::Dark])
    {
        let m = &mut w.rt.state.m;
        let settings = slew_editor::Settings {
            language,
            theme,
            ..Default::default()
        };
        m.apply_settings(settings);
        w.act(A::File(F::ExportImage));
        for key in ["preview", "scale", "grid", "capture"] {
            w.visible_in("dialog", key);
        }
        assert!(w.rt.presented("previewError").is_none());
        w.click("capture");
        assert!(
            w.rt.state.panels.picker().is_some(),
            "capture with {language:?}"
        );
        w.picker_ready();
        w.act(A::Panel(Event::Picker(Op::Visit(files.0.clone()))));
        w.picker_ready();
        for key in ["entry0", "filename", "submit", "cancel"] {
            w.visible_in("dialog", key);
        }
        assert_eq!(w.rt.state.panels.picker().unwrap().entries().len(), 1);
        assert!(w.rt.a11y_json().contains("visible.PNG"));
        w.submit_path(&files.path("wrong.jpg"));
        assert!(
            w.rt.a11y_json()
                .contains(language.translate("Choose a .png image file."))
        );
        w.click("cancel");
        assert!(matches!(w.rt.state.panels.host, Some(H::ExportPreview(_))));
        w.key(Key::Escape, Mods::NONE);
        assert!(!w.rt.state.blocked());
    }
    w.close();
}

#[test]
fn catalogue_defaults_survive_legacy_reopen() {
    use slew_core::{Gate, GateSize};
    use slew_editor::FontPreset;
    let files = Temp::new();
    let mut w = TestWindow::with_state(State::new(None, None));
    w.until(|s| !s.session.loading() && !s.m.editor.simulation.view.awaiting_snapshot);
    w.click("components");
    w.replace("catalogueSearch", "odd parity");
    w.key(Key::Down, Mods::NONE);
    w.key(Key::Enter, Mods::NONE);
    assert!(matches!(
        w.rt.state.m.editor.tool,
        Tool::Place(Kind::Parity(_))
    ));
    w.key(Key::Escape, Mods::NONE);
    for (i, (kind, default)) in [
        (Kind::Joystick, GateSize::Medium),
        (Kind::PlaRom, GateSize::Medium),
        (Kind::Pin, GateSize::Medium),
        (Kind::Gate(Gate::Not), GateSize::Medium),
        (Kind::Gate(Gate::Buffer), GateSize::Wide),
        (Kind::Gate(Gate::Not), GateSize::Wide),
    ]
    .into_iter()
    .enumerate()
    {
        let m = &mut w.rt.state.m;
        let settings = slew_editor::Settings {
            default_font_family: FontPreset::Serif,
            default_font_bold: true,
            default_font_italic: true,
            default_font_size: Some(24),
            default_gate_size: default,
            ..m.settings
        };
        m.apply_settings(settings);
        w.replace("catalogueSearch", kind.name());
        w.reveal_and_click(&format!("kind{}", kind.name()));
        let (x, y) = (490. + i as f32 * 155., 320.);
        w.rt.pointer_move(x, y);
        w.rt.pointer_down(x, y);
        w.rt.pointer_up(x, y);
        w.frame(None);
        let part = &w.rt.state.m.editor.session.circuit.components[i];
        assert_eq!(part.kind, kind);
        if i < 3 {
            let font = &part.font;
            if kind.has_label() {
                assert_eq!(
                    (font.family.as_str(), font.size, font.bold, font.italic),
                    ("Serif", 24, true, true)
                );
            } else {
                assert_eq!(font.size, 12);
            }
        } else {
            assert_eq!(
                part.gate_options.size,
                if i == 5 {
                    GateSize::Wide
                } else {
                    GateSize::Narrow
                }
            );
        }
    }
    let path = files.path("placements.circ");
    let project = w.rt.state.m.project();
    let mut storage = slew_app::test_support::Storage::new();
    storage.open_legacy_fixture(project, &path);
    let (loaded, warnings) = storage.load(&path).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(
        loaded.main_circuit().circuit.components,
        project.main_circuit().circuit.components
    );
    w.close();
}

#[test]
fn framed_png_freezes_grid_camera_scale_and_palette_before_path_selection() {
    use slew_editor::{Settings, theme::ColorSlot};
    let files = Temp::new();
    let mut c = slew_core::Circuit::default();
    c.add_wire(Point::new(200, 100), Point::new(350, 100))
        .unwrap();
    let mut w = fixture("framed", &Project::single("Framed", c));
    let mut settings = Settings {
        show_grid: true,
        show_origin_marker: false,
        show_connection_markers: false,
        ..Default::default()
    };
    settings
        .colors_mut()
        .set(ColorSlot::Canvas, Some([12, 34, 56]));
    w.rt.state.m.apply_settings(settings.clone());
    w.rt.state.view.camera = Default::default();
    w.act(A::File(F::ExportImage));
    w.click("grid");
    w.replace("previewZoom", "125");
    w.key(Key::Enter, Mods::NONE);
    let (x, y) = w.rt.find("preview").unwrap();
    w.rt.pointer_down(x, y);
    w.rt.pointer_move(x + 35., y + 66.);
    w.rt.pointer_up(x + 35., y + 66.);
    w.frame(None);
    w.click("exportScale2");
    let Some(H::ExportPreview(v)) = &w.rt.state.panels.host else {
        unreachable!()
    };
    let rect = v.rect.get();
    let (width, height) = slew_render::cpu::dimensions(rect, 2.);
    assert!(w.rt.a11y_json().contains(&format!("{width} × {height} px")));
    w.replace("scale", "1.5");
    w.key(Key::Enter, Mods::NONE);
    let Some(H::ExportPreview(v)) = &w.rt.state.panels.host else {
        unreachable!()
    };
    let view = v.viewport();
    assert_eq!(view.camera.zoom, 1.25);
    assert!(!v.grid);
    let wire = (view.screen(Point::new(270, 100)) - rect.min) * 1.5;
    let scene = slew_render::SceneSink::with_fonts(1.5, w.rt.state.fonts.clone());
    crate::canvas::record_preview(&scene, &w.rt.state.m, v);
    let png = slew_render::cpu::png(&scene, rect, &scene.take()).unwrap();
    w.click("capture");
    w.picker_ready();
    w.key(Key::Escape, Mods::NONE);
    w.click("capture");
    w.picker_ready();
    assert_eq!(w.rt.state.m.settings, settings);
    w.rt.state.m.apply_settings(Settings::default());
    w.submit_path(&files.path("framed"));
    let bytes = fs::read(files.path("framed.png")).unwrap();
    assert!(bytes == png);
    let image = image::load_from_memory(&bytes).unwrap().into_rgba8();
    assert_eq!(image.dimensions(), slew_render::cpu::dimensions(rect, 1.5));
    assert_ne!(image[(wire.x as u32, wire.y as u32)].0, [12, 34, 56, 255]);
    if let Some((x, y, pixel)) = image
        .enumerate_pixels()
        .find(|(_, y, p)| (*y as f32 - wire.y).abs() >= 5. && p.0 != [12, 34, 56, 255])
    {
        panic!("unexpected pixel at ({x}, {y}) {pixel:?} for {rect:?}, wire {wire:?}");
    }
    w.click("dismiss");
    w.close();
}

#[test]
fn picker_modes_keep_navigation_listing_and_footer_visible_at_maximum_scale() {
    use slew_app::dialogs::{Format, Mode, Picker};
    use slew_editor::{SettingsFileAction, UiScale};
    let files = Temp::new();
    fs::create_dir(files.path("folder")).unwrap();
    let mut w = TestWindow::new(0);
    w.rt.state.m.settings.ui_scale = UiScale::P150;
    w.rt.set_viewport((720., 480.), 1.);
    for mode in [
        Mode::Open,
        Mode::Save(Format::Lrs),
        Mode::Save(Format::Circ),
        Mode::Memory,
        Mode::ExportMemory,
        Mode::NativeLibrary,
        Mode::InstallLibrary,
        Mode::Library,
        Mode::Plugin,
        Mode::ExportImage,
        Mode::ExportBundle,
        Mode::ImportBundle,
        Mode::BundleDirectory,
        Mode::Directory,
        Mode::LibraryDirectory,
        Mode::Settings(SettingsFileAction::Import),
        Mode::Settings(SettingsFileAction::Export),
    ] {
        let mut picker = Picker::new(mode, files.0.clone(), "");
        picker.install(
            files.0.clone(),
            Picker::scan(mode, &files.0).unwrap(),
            &Op::Refresh,
        );
        w.rt.update(|s, _| s.present_host(H::Picker(picker)));
        w.frame(None);
        w.dialog_shell(&["cancel", "submit"]);
        let nodes = w.rt.elements();
        let node = |key: &str| {
            nodes
                .iter()
                .find(|n| n.path.contains("/overlay/dialog/") && n.key.as_deref() == Some(key))
                .unwrap()
        };
        let name = if mode.extension().is_none() {
            "Use this folder"
        } else if mode.saving() {
            "Save"
        } else {
            "Open"
        };
        assert_eq!(node("submit").label.as_deref(), Some(name));
        assert!(!node("picker").scroll_axes[1] && node("listing").scroll_axes[1]);
        assert!(
            node("listing").rect[3] >= ui::chrome(&w.rt.state).row,
            "{mode:?} {:?}",
            node("listing").rect
        );
        for key in ["navigation", "breadcrumbs", "filename", "submit", "listing"] {
            assert_eq!(node(key).visible, node(key).rect, "{mode:?} {key}");
        }
        if mode == Mode::Save(Format::Circ) {
            let warning = node("legacyWarning");
            assert_eq!(warning.visible, warning.rect);
        }
        w.key(Key::Tab, Mods::NONE);
        w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("dismiss")));
        w.key(Key::Tab, Mods::NONE);
        w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("up")));
        w.key(Key::Escape, Mods::NONE);
        assert!(!w.rt.state.blocked());
    }
    w.close();
}

#[test]
fn plugin_import_picker_uses_the_shared_chooser() {
    let mut w = TestWindow::open(example(0).with_file_name("register-file.lrs"));
    let component =
        w.rt.state
            .m
            .editor
            .session
            .circuit
            .components
            .iter()
            .find(|c| c.label == "Register File")
            .unwrap()
            .id;
    w.act(A::File(F::ImportPlugin {
        component,
        import: 0,
    }));
    assert!(matches!(
        w.rt.state.panels.host,
        Some(H::PluginImportPicker { .. })
    ));
    w.picker_ready();
    w.dialog_shell(&["cancel", "submit"]);
    w.click("dismiss");
    assert!(w.rt.state.panels.host.is_none());
    assert!(!w.rt.state.doc.dirty);
    w.close();
}

#[test]
fn long_file_prompts_keep_the_decision_visible_during_scroll() {
    let mut w = TestWindow::new(0);
    let path = PathBuf::from("a long project directory/".repeat(100)).join("file.lrs");
    for (host, body, primary) in [
        (H::ReplaceSettings(path.clone()), "replaceFile", "replace"),
        (
            H::ImportSettings { path: path.clone() },
            "importSettings",
            "import",
        ),
        (H::ConfirmLegacy(path.clone()), "legacy", "save"),
    ] {
        w.rt.update(|s, _| s.present_host(host));
        w.frame(None);
        w.dialog_shell(&["cancel", primary]);
        w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("cancel")));
        let pinned = w.rt.presented(primary).unwrap().0;
        let path_y = |w: &TestWindow| {
            w.rt.elements()
                .iter()
                .find(|n| n.text.as_deref() == path.to_str())
                .unwrap()
                .rect[1]
        };
        let before = path_y(&w);
        w.rt.update(|_, tx| tx.scroll_to_instant(body, 0., 200.));
        w.frame(None);
        assert!(path_y(&w) < before);
        assert_eq!(w.rt.presented(primary).unwrap().0, pinned);
        if primary != "save" {
            w.key(Key::Tab, Mods::NONE);
            w.key(Key::Enter, Mods::NONE);
            w.dialog_shell(&["cancel", primary]);
        }
        w.key(Key::Escape, Mods::NONE);
        assert!(w.rt.state.panels.host.is_none());
    }
    w.close();
}
