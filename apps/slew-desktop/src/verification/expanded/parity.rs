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
    w.use_builtin_picker();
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
    use slew_editor::{Camera, Vec2F};
    let mut w = TestWindow::new(0);
    w.use_builtin_picker();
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
    w.image_ready();
    assert!(w.rt.presented("captured").is_none());
    let frame = w.image().frame().unwrap();
    let (cx, cy) = w.rt.find("preview").unwrap();
    let (x, y) = (cx + 34., cy - 25.);
    let k = f64::from(w.image().bounds().unwrap().width()) / frame.logical()[0];
    for button in [PointerButton::Middle, PointerButton::Primary] {
        let before = w.image().frame().unwrap();
        w.rt.button_down(x, y, button);
        w.rt.pointer_move(x + 23., y - 12.);
        w.rt.button_up(x + 23., y - 12., button);
        w.frame(None);
        let after = w.image().frame().unwrap();
        assert!((after.center()[0] - before.center()[0] + 23. / k / before.zoom()).abs() < 0.01);
    }
    let anchor = [
        frame.logical()[0] * 0.5 + 34. / k,
        frame.logical()[1] * 0.5 - 25. / k,
    ];
    let world = w.image().frame().unwrap().world_at(anchor);
    w.rt.wheel_event(rune::WheelEvent::new(0., 20.).at(x, y));
    w.frame(None);
    let wheel = w.image().frame().unwrap();
    assert!((wheel.zoom() - 1.5 / 1.1_f64.sqrt()).abs() < 1e-6);
    w.rt.magnify_event(rune::MagnifyEvent::new(0.5).at(x, y));
    w.frame(None);
    let pinched = w.image().frame().unwrap();
    assert_eq!(pinched.zoom(), wheel.zoom() * 1.5);
    for (a, b) in pinched.world_at(anchor).into_iter().zip(world) {
        assert!((a - b).abs() < 0.02);
    }
    w.key(Key::Text("+".into()), Mods::NONE);
    assert!(w.image().frame().unwrap().zoom() > pinched.zoom());
    w.key(Key::Left, Mods::NONE);
    w.key(Key::Text("f".into()), Mods::NONE);
    w.image_ready();
    assert_ne!(w.image().frame().unwrap(), pinched);
    w.click("match");
    w.image_ready();
    assert_eq!(w.image().frame().unwrap(), frame);
    assert_eq!(w.rt.state.view.camera.offset, initial.offset);
    assert_eq!(w.rt.state.view.camera.zoom, initial.zoom);
    let files = Temp::new();
    let path = files.path("appearance.png");
    let v = w.image();
    let png = v
        .scene()
        .render(frame, v.policy, w.rt.state.fonts.clone())
        .unwrap()
        .png()
        .unwrap();
    w.click("capture");
    w.picker_ready();
    w.submit_path(&path);
    assert!(fs::read(&path).unwrap() == png);
    let image = image::open(path).unwrap().into_rgba8();
    assert!(image.pixels().any(|p| p != image.get_pixel(0, 0)));
    w.click("dismiss");
    w.close();
}

#[test]
fn export_size_guards_and_localized_compact_picker() {
    let mut w = TestWindow::new(0);
    w.act(A::File(F::ExportImage));
    w.image_ready();
    let old = w.image().frame();
    for (key, value) in [("width", "99999"), ("width", "NaN"), ("width", "0")] {
        w.replace(key, value);
        assert!(w.rt.presented("previewError").is_some(), "{value}");
        assert_eq!(w.image().frame(), old);
        assert_eq!(w.rt.presented("safeSize").is_some(), value == "99999");
        assert!(!w.image().ready());
        w.click("capture");
        assert!(matches!(w.rt.state.panels.host, Some(H::ExportPreview(_))));
    }
    w.click("hd720");
    w.replace("previewZoom", "0");
    assert!(!w.image().ready());
    assert!(w.rt.a11y_json().contains("1000%"));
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
        let mut settings = slew_editor::Settings {
            language,
            theme,
            ..Default::default()
        };
        settings.files.file_dialog = slew_editor::FileDialogMode::BuiltIn;
        m.apply_settings(settings);
        w.act(A::File(F::ExportImage));
        for key in ["preview", "optionsTab", "fit", "capture"] {
            w.visible_in("dialog", key);
        }
        assert!(w.rt.presented("previewError").is_none());
        w.image_ready();
        w.click("capture");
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

fn preview_pixels(w: &TestWindow) -> image::RgbaImage {
    let [left, top, ..] = w.rt.presented("preview").unwrap().0;
    let rect = w.image().bounds().unwrap();
    let x = (left + rect.min.x).round() as u32;
    let y = (top + rect.min.y).round() as u32;
    let width = rect.width().round() as u32;
    let height = rect.height().round() as u32;
    let screen = w.pixels();
    // The crop border is one device pixel and remains outside the image.
    let border = screen[(x - 1, y)];
    assert_eq!(border, screen[(x + width, y + height)]);
    assert_ne!(border, screen[(x - 2, y)]);
    image::imageops::crop_imm(&screen, x, y, width, height).to_image()
}

#[test]
fn export_gpu_preview_updates_on_the_next_frame_and_keeps_grid_and_labels_visible() {
    use slew_editor::{Camera, Settings, theme::ColorSlot};
    let mut c = slew_core::Circuit::default();
    let mut label = Component::new(Kind::Text, Point::ZERO);
    label.label = "Slew 42".into();
    label.font.size = 16;
    c.add_component(label);
    let mut w = fixture("preview-grid", &Project::single("Grid", c));
    let mut settings = Settings {
        show_grid: true,
        show_origin_marker: false,
        ..Default::default()
    };
    settings.files.file_dialog = slew_editor::FileDialogMode::BuiltIn;
    settings
        .colors_mut()
        .set(ColorSlot::Grid, Some([255, 0, 0]));
    settings.colors_mut().set(ColorSlot::Canvas, Some([255; 3]));
    w.rt.state.m.apply_settings(settings);
    let view = &mut w.rt.state.view;
    view.camera = Camera {
        zoom: 1.,
        offset: view.rect.size() * 0.5,
    };
    w.act(A::File(F::ExportImage));
    w.image_ready();
    let dots = |img: &image::RgbaImage| {
        img.pixels()
            .filter(|p| p[0] > 230 && p[1] < 150 && p[2] < 150)
            .count()
    };
    let initial = preview_pixels(&w);
    assert!(dots(&initial) > 100);
    let (x, y) = w.rt.find("preview").unwrap();
    w.rt.pointer_down(x, y);
    w.rt.pointer_move(x + 26., y + 32.);
    w.frame(None);
    w.image_ready();
    let panned = preview_pixels(&w);
    assert!(panned != initial);
    w.rt.pointer_up(x + 26., y + 32.);
    w.rt.wheel_event(rune::WheelEvent::new(0., 40.).at(x, y));
    w.frame(None);
    w.image_ready();
    assert!(preview_pixels(&w) != panned);
    w.click("match");
    assert!(preview_pixels(&w) == initial);
    w.replace("previewZoom", "1000");
    w.key(Key::Enter, Mods::NONE);
    assert_eq!(w.image().frame().unwrap().zoom(), 10.);
    for (key, dimensions) in [("fullHd", (1920, 1080)), ("uhd4k", (3840, 2160))] {
        w.click(key);
        for grid in [true, false] {
            w.image_ready();
            let v = w.image();
            assert_eq!(v.policy.show_grid, grid);
            let crop = preview_pixels(&w);
            let frame = v.frame().unwrap();
            let png = v
                .scene()
                .render(frame, v.policy, w.rt.state.fonts.clone())
                .unwrap()
                .png()
                .unwrap();
            let image = image::load_from_memory(&png).unwrap().into_rgba8();
            assert_eq!(image.dimensions(), dimensions);
            for img in [&crop, &image] {
                if grid {
                    assert!(dots(img) > 10, "missing grid at {:?}", img.dimensions());
                } else {
                    assert_eq!(dots(img), 0);
                }
            }
            // Compare dark text interiors at corresponding file coordinates.
            // Analytic edges and live glyph levels can differ by a pixel.
            let mut ink = 0;
            let mut matched = 0;
            for (i, j, pixel) in crop.enumerate_pixels() {
                if pixel[0] < 80 {
                    ink += 1;
                    let col = (i * image.width() + image.width() / 2) / crop.width();
                    let row = (j * image.height() + image.height() / 2) / crop.height();
                    matched += usize::from(image[(col, row)][0] < 150);
                }
            }
            assert!(
                ink > 100 && matched * 100 > ink * 90,
                "label coverage {matched}/{ink}"
            );
            w.click("grid");
        }
    }
    w.click("grid");
    w.click("transparent");
    let checker = preview_pixels(&w);
    assert_ne!(checker[(1, 1)], checker[(10, 1)]);
    let files = Temp::new();
    let path = files.path("transparent.png");
    w.click("capture");
    assert!(w.image().encoding() && w.rt.a11y_json().contains("Exporting…"));
    w.picker_ready();
    w.submit_path(&path);
    let image = image::open(path).unwrap().into_rgba8();
    assert_eq!(image.dimensions(), (3840, 2160));
    assert!(image[(1, 1)][3] == 0 && image[(10, 1)][3] == 0);
    assert!(image.pixels().any(|p| p[3] == 255));
    w.click("dismiss");
    w.close();
}

#[test]
fn framed_png_freezes_grid_camera_scale_and_palette_before_path_selection() {
    use slew_editor::{Settings, theme::ColorSlot};
    let files = Temp::new();
    let mut c = slew_core::Circuit::default();
    c.add_wire(Point::new(200, 100), Point::new(350, 100))
        .unwrap();
    c.add_component(Component::new(Kind::Clock, Point::new(100, 60)));
    let mut w = fixture("framed", &Project::single("Framed", c));
    let mut settings = Settings {
        show_grid: true,
        show_origin_marker: false,
        show_connection_markers: false,
        ..Default::default()
    };
    settings.files.file_dialog = slew_editor::FileDialogMode::BuiltIn;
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
    w.click("hd720");
    w.image_ready();
    let v = w.image();
    let frame = v.frame().unwrap();
    let (width, height) = frame.output().dimensions();
    assert_eq!((width, height), (1280, 720));
    assert!(w.rt.a11y_json().contains(&format!("{width} × {height} px")));
    assert_eq!(frame.zoom(), 1.25);
    assert!(!v.policy.show_grid);
    let wire = frame.viewport().screen(Point::new(270, 100)).to_vec() * frame.density() as f32;
    let proof = v
        .scene()
        .render(frame, v.policy, w.rt.state.fonts.clone())
        .unwrap();
    let crop = preview_pixels(&w);
    let pos = (
        wire.x * crop.width() as f32 / width as f32,
        wire.y * crop.height() as f32 / height as f32,
    );
    assert_ne!(crop[(pos.0 as u32, pos.1 as u32)].0, [12, 34, 56, 255]);
    assert_eq!(crop[(2, 2)].0, [12, 34, 56, 255]);
    w.click("capture");
    w.picker_ready();
    w.key(Key::Escape, Mods::NONE);
    w.image_ready();
    w.click("capture");
    w.picker_ready();
    assert_eq!(w.rt.state.m.settings, settings);
    let tick = w.rt.state.m.editor.simulation.view.ticks;
    w.rt.state
        .m
        .editor
        .simulation
        .actions
        .push(slew_editor::SimulationAction::Tick);
    w.rt.state.sync(Trigger::Workspace);
    w.until(|s| s.m.editor.simulation.view.ticks > tick);
    w.rt.state.m.apply_settings(Settings {
        ui_scale: slew_editor::UiScale::P150,
        ..Default::default()
    });
    w.rt.set_viewport((980., 620.), 1.25);
    w.frame(None);
    w.submit_path(&files.path("framed"));
    let bytes = fs::read(files.path("framed.png")).unwrap();
    assert!(bytes == proof.png().unwrap());
    let image = image::load_from_memory(&bytes).unwrap().into_rgba8();
    assert_eq!(image.dimensions(), (width, height));
    assert_ne!(image[(wire.x as u32, wire.y as u32)].0, [12, 34, 56, 255]);
    assert_eq!(image[(0, 0)].0, [12, 34, 56, 255]);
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
    let dir = slew_plugin_fixtures::ModuleDir::create();
    let project = register_project(&dir, "registers.wasm");
    let mut w = TestWindow::open(dir.write("register-file.lrs", &project));
    w.use_builtin_picker();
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

#[test]
fn export_layout_keeps_controls_compact_and_output_fixed_across_displays() {
    use slew_editor::{Density, UiScale};
    let mut w = TestWindow::new(0);
    w.act(A::File(F::ExportImage));
    w.image_ready();
    let frame = w.image().frame();
    let initial = w.rt.state.canvas_pixels;
    assert_eq!(
        frame.unwrap().output().dimensions(),
        (initial[0], initial[1])
    );
    for language in Language::ALL {
        for (window, ui_scale, density, theme) in [
            (
                (720., 480.),
                UiScale::P150,
                Density::Comfortable,
                ThemeMode::Dark,
            ),
            (
                (1280., 800.),
                UiScale::P100,
                Density::Comfortable,
                ThemeMode::Light,
            ),
            (
                (1600., 1000.),
                UiScale::P80,
                Density::Compact,
                ThemeMode::Dark,
            ),
        ] {
            w.rt.update(|s, _| {
                s.m.apply_settings(slew_editor::Settings {
                    language,
                    ui_scale,
                    density,
                    theme,
                    reduce_motion: true,
                    ..Default::default()
                })
            });
            w.rt.set_viewport(window, 1.);
            w.frame(None);
            w.image_ready();
            w.dialog_shell(&["capture"]);
            assert!(
                w.rt.a11y_json()
                    .contains(language.translate("Export image"))
            );
            assert!(w.rt.presented("cancel").is_none());
            for key in ["match", "fit", "out", "in", "capture"] {
                w.compact_dialog_action(key);
                w.visible_in("dialog", key);
            }
            let [x, y, pw, ph] = w.rt.presented("preview").unwrap().0;
            let footer = w.rt.presented("footer").unwrap().0;
            assert!(
                pw > 250. && ph > 65. && y + ph < footer[1],
                "preview {pw}×{ph} at {x},{y}"
            );
            let tabs = window.0 < 800.;
            if tabs {
                w.click("optionsTab");
            }
            let [left, top, width, height] = w.rt.presented("imageOptions").unwrap().0;
            if !tabs {
                assert!((280. ..=310.).contains(&width) && left >= x + pw);
            }
            assert!(top + height <= footer[1] + 1.);
            for key in [
                "canvasPixels",
                "custom",
                "edge1024",
                "fullDetail",
                "matchDetail",
                "clean",
                "captured",
                "stateOff",
                "origin",
                "refresh",
                "previewStrip",
                "inspect",
                "stale",
                "framing",
                "density",
                "safeSize",
            ] {
                assert!(w.rt.presented(key).is_none(), "obsolete control {key}");
            }
            let a11y = w.rt.a11y_json();
            for name in ["1280 × 720", "1920 × 1080", "2560 × 1440", "3840 × 2160"] {
                assert!(a11y.contains(name), "missing {name}");
            }
            for key in [
                "width",
                "height",
                "hd720",
                "fullHd",
                "qhd",
                "uhd4k",
                "canvasBackground",
                "transparent",
                "grid",
            ] {
                if tabs {
                    w.reveal("imageOptions", key);
                }
                let [a, b, c, d] = w.rt.presented(key).unwrap().0;
                assert!(
                    a >= left - 1.
                        && a + c <= left + width + 1.
                        && b >= top - 1.
                        && b + d <= top + height + 1.,
                    "{key} {:?} outside {:?}",
                    [a, b, c, d],
                    [left, top, width, height]
                );
                if !matches!(key, "width" | "height" | "grid") {
                    w.compact_dialog_action(key);
                }
            }
            if tabs {
                w.click("previewTab");
            }
            w.image_ready();
            assert_eq!(w.image().frame(), frame);
        }
    }
    w.key(Key::Escape, Mods::NONE);
    w.close();
}
