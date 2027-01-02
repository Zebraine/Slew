#![forbid(unsafe_code)]
use super::*;
use crate::state::Edit;
use slew_app::{
    dialogs::{HostDialog as H, Input, PluginRow, Response as R},
    workspace::{Action as A, Dialog as D, interaction::Modal},
};
use slew_core::{
    Component, Kind, Point, Project,
    generation::{Analysis, Cell},
};
use slew_editor::{
    FileAction as F,
    appearance::{Command as Cmd, Tool as Art},
    project::CircuitCommand,
    shortcuts::Command as C,
};
fn fixture(name: &str, p: &Project) -> TestWindow {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/fixtures");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.lrs"));
    let mut p = p.clone();
    let c = &mut p.main_circuit_mut().circuit;
    c.agent_ids.circuit = Some(1);
    for (n, id) in c
        .components
        .iter()
        .map(|c| c.id)
        .chain(c.wires.iter().map(|w| w.id))
        .enumerate()
    {
        c.agent_ids.items.insert(id, n as u128 + 2);
    }
    fs::write(&path, slew_file::serialize_native(&p).unwrap()).unwrap();
    TestWindow::open(path)
}
impl TestWindow {
    fn assert_view(&mut self, name: &str, keys: &[&str]) {
        self.frame(Some(name));
        // Rune mirrors the focused textbox through the IME. Its rectangle
        // should still match the live caret even when omitted from web JSON.
        let a = self.rt.a11y_json();
        for k in keys {
            assert!(
                self.rt.presented(k).is_some()
                    && (a.contains(k)
                        || self
                            .rt
                            .elements()
                            .iter()
                            .any(|n| n.key.as_deref() == Some(k)
                                && n.role == "textbox"
                                && self.rt.ime_area().is_some_and(|[x, y, _, _]| {
                                    let [left, top, w, h] = n.rect;
                                    (left..=left + w).contains(&x) && (top..=top + h).contains(&y)
                                }))),
                "{name}: missing {k}"
            )
        }
    }
    fn replace(&mut self, key: &str, text: &str) {
        self.click(key);
        self.key(
            Key::Command('a'),
            Mods {
                ctrl: true,
                cmd: true,
                ..Mods::NONE
            },
        );
        self.key(Key::Text(text.into()), Mods::NONE)
    }
    fn use_builtin_picker(&mut self) {
        self.rt.state.m.settings.files.file_dialog = slew_editor::FileDialogMode::BuiltIn;
    }
    fn picker_ready(&mut self) {
        self.until(|s| s.panels.picker().is_some_and(|p| p.scanned && !p.pending))
    }
}
#[test]
fn memory_and_pla() {
    let mut circuit = slew_core::Circuit::default();
    let mut rom = Component::new(Kind::Rom, Point::new(250, 180));
    rom.memory.address_bits = 8;
    rom.bits = 16;
    for i in 0..64 {
        rom.memory.contents.set(i, 0x8100 + i * 17)
    }
    circuit.add_component(rom);
    circuit.add_component(Component::new(Kind::PlaRom, Point::new(500, 180)));
    let mut w = fixture("devices", &Project::single("Devices", circuit));
    let parts = &w.rt.state.m.editor.session.circuit.components;
    let (rom, pla) = (parts[0].id, parts[1].id);
    w.act(A::Dialog(D::Memory {
        placing: false,
        id: rom,
    }));
    w.click("next");
    assert_eq!(w.rt.state.m.memory.page(), 1);
    w.click("previous");
    w.replace("address", "02");
    w.key(Key::Enter, Mods::NONE);
    assert_eq!(w.rt.state.m.memory.address, 2);
    w.click("address");
    w.key(Key::Tab, Mods::NONE);
    assert!(w.rt.state.edit == Some(Edit::Panel(Input::Last)));
    w.key(Key::Tab, Mods::NONE);
    assert!(w.rt.state.edit == Some(Edit::Panel(Input::Word)));
    w.key(
        Key::Tab,
        Mods {
            shift: true,
            ..Mods::NONE
        },
    );
    assert!(w.rt.state.edit == Some(Edit::Panel(Input::Last)));
    w.replace("through", "06");
    w.replace("word", "CAFE");
    w.replace("address", "100");
    assert!(
        w.rt.state
            .panels
            .hex
            .validate(w.rt.state.m.editor.session.circuit.component(rom).unwrap())
            .is_err()
    );
    w.key(Key::Escape, Mods::NONE);
    let hex = &w.rt.state.panels.hex;
    assert_eq!(
        (&*hex.address, &*hex.through, &*hex.word),
        ("02", "06", "CAFE")
    );
    w.click("fill");
    assert_eq!(
        w.rt.state
            .m
            .editor
            .session
            .circuit
            .component(rom)
            .unwrap()
            .memory
            .contents
            .get(6),
        0xcafe
    );
    w.click("word7");
    w.replace("word", "BEEF");
    w.click("write");
    assert_eq!(
        w.rt.state
            .m
            .editor
            .session
            .circuit
            .component(rom)
            .unwrap()
            .memory
            .contents
            .get(7),
        0xbeef
    );
    w.dialog_shell(&["clear", "fill", "write"]);
    w.assert_view("memory", &["hexTable", "word7", "through", "write", "fill"]);
    w.click("clear");
    assert!(w.rt.state.panels.hex.confirm.is_some());
    w.click("keep");
    assert!(w.rt.state.panels.hex.confirm.is_none());
    w.click("clear");
    w.click("confirm");
    assert_eq!(
        w.rt.state
            .m
            .editor
            .session
            .circuit
            .component(rom)
            .unwrap()
            .memory
            .contents
            .get(6),
        0
    );
    w.click("dismiss");
    w.click("diagnostics");
    assert!(!w.rt.state.m.editor.simulation.view.issues.is_empty());
    w.assert_view("issues", &["diagnostics", "issue0"]);
    w.click("issue0");
    assert!(w.rt.state.m.editor.session.selection.contains(&pla));
    w.click("circuits");
    w.act(A::Dialog(D::Pla {
        placing: false,
        id: pla,
    }));
    w.click("clear");
    w.click("cell0-0");
    w.key(Key::Right, Mods::NONE);
    assert_eq!(w.rt.state.panels.grid.col, 1);
    for k in ["1", "0", "-", " "] {
        w.key(Key::Text(k.into()), Mods::NONE)
    }
    w.key(Key::Down, Mods::NONE);
    w.key(Key::Text("0".into()), Mods::NONE);
    let a = w.rt.state.panels.pla.draft().dimensions().0;
    w.click(&format!("cell0-{a}"));
    assert!(w.rt.state.panels.pla.draft().output(0, 0));
    w.click("clear");
    w.click("undo");
    assert!(w.rt.state.panels.pla.draft().output(0, 0));
    w.dialog_shell(&["clear", "undo", "apply"]);
    w.assert_view("pla", &["matrix", "cell0-0", "issues", "apply"]);
    w.click("issues");
    w.click("dismiss");
    assert!(w.rt.state.panels.discard);
    w.click("keep");
    w.click("apply");
    assert!(
        w.rt.state
            .m
            .editor
            .session
            .circuit
            .component(pla)
            .unwrap()
            .pla
            .output(0, 0)
    );
    w.act(A::Dialog(D::Pla {
        placing: false,
        id: pla,
    }));
    w.click("clear");
    w.key(Key::Escape, Mods::NONE);
    assert!(w.rt.state.panels.discard);
    w.key(Key::Escape, Mods::NONE);
    assert!(!w.rt.state.panels.discard);
    w.rt.state.m.editor.pla_target = None;
    w.key(Key::Enter, parity::PRIMARY);
    assert!(w.rt.state.panels.pla_failed);
    w.key(Key::Escape, Mods::NONE);
    w.click("discard");
    assert!(
        w.rt.state
            .m
            .editor
            .session
            .circuit
            .component(pla)
            .unwrap()
            .pla
            .output(0, 0)
    );
    w.close()
}

#[test]
fn analysis_and_build() {
    let mut a = Analysis::default();
    for name in ["A", "B"] {
        a.add_input(name.into()).unwrap()
    }
    for (i, (name, e)) in [("Sum", "A ^ B"), ("Carry", "A & B")]
        .into_iter()
        .enumerate()
    {
        a.add_output(name.into()).unwrap();
        a.apply_expression(i, e).unwrap()
    }
    let mut w = fixture(
        "half-adder",
        &Project::single("HalfAdder", a.generate().unwrap()),
    );
    w.rt.state.m.settings.truth_table = true;
    w.act(A::Dialog(D::Analysis(w.rt.state.m.active_circuit())));
    w.until(|s| !s.panels.analysis.open() || s.panels.analysis.error().is_some());
    assert!(
        w.rt.state.panels.analysis.error().is_none(),
        "{:?}",
        w.rt.state.panels.analysis.error()
    );
    w.click("table");
    let g = &w.rt.state.panels.generator;
    assert_eq!(
        g.analysis.outputs()[0].values(),
        [Cell::Zero, Cell::One, Cell::One, Cell::Zero]
    );
    w.dialog_shell(&["build"]);
    w.assert_view("analysis", &["truth", "value3-3", "table", "build"]);
    w.click("value0-2");
    assert_eq!(
        w.rt.state.panels.generator.analysis.outputs()[0].values()[0],
        Cell::One
    );
    w.key(Key::Text("0".into()), Mods::NONE);
    w.click("expressions");
    w.until(|s| !s.panels.generator.stage.running());
    let width = w.rt.presented("outputList").unwrap().0[2];
    assert!(
        (180.0..=240.0).contains(&width),
        "output list width {width}"
    );
    w.click("output1");
    w.until(|s| !s.panels.generator.stage.running());
    assert_eq!(w.rt.state.panels.generator.output, 1);
    w.click("output0");
    w.until(|s| !s.panels.generator.stage.running());
    w.replace("expression", "A ^ B");
    w.key(Key::Enter, parity::PRIMARY);
    assert!(w.rt.state.edit.is_none());
    w.until(|s| !s.panels.generator.stage.running());
    w.assert_view("expressions", &["expression", "simplify", "apply"]);
    assert!(!w.rt.state.panels.generator.replace_target);
    let before = w.rt.state.m.project().clone();
    w.click("buildOptions");
    w.click("replace");
    assert!(w.rt.state.panels.generator.replace_target);
    w.click("nand");
    w.click("build");
    w.until(|s| s.panels.workspace.prompt.is_some() || s.panels.generator.error.is_some());
    w.dialog_shell(&["cancel", "confirmReplace"]);
    assert!(w.rt.presented("impact").is_some());
    w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("cancel")));
    w.key(Key::Tab, Mods::NONE);
    w.key(Key::Enter, Mods::NONE);
    assert!(w.rt.state.panels.workspace.prompt.is_some());
    assert_eq!(w.rt.state.m.project(), &before);
    w.click("confirmReplace");
    assert!(w.rt.state.panels.page.is_none());
    assert_eq!(w.rt.state.m.project().circuits.len(), 1);
    assert_ne!(w.rt.state.m.project(), &before);
    w.act(A::Command(C::Undo));
    assert_eq!(w.rt.state.m.project(), &before);
    w.act(A::Dialog(D::Generator));
    assert!(!w.rt.state.panels.generator.replace_target);
    w.click("build");
    w.until(|s| s.panels.page.is_none() || s.panels.generator.error.is_some());
    assert!(
        w.rt.state.panels.page.is_none(),
        "{:?}",
        w.rt.state.panels.generator.error
    );
    assert_eq!(w.rt.state.m.project().circuits.len(), 2);
    w.act(A::Dialog(D::Generator));
    w.click("inputs");
    w.replace("variable", "C");
    w.click("add");
    assert!(
        w.rt.state
            .panels
            .generator
            .analysis
            .inputs()
            .iter()
            .any(|v| v == "C")
    );
    w.click("var1");
    w.key(Key::Function(2), Mods::NONE);
    assert!(w.rt.state.panels.workspace.rename.is_some());
    w.replace("renameField", "Temporary");
    w.key(Key::Escape, Mods::NONE);
    assert_eq!(w.rt.state.panels.generator.analysis.inputs()[1], "B");
    w.click("rename");
    w.replace("renameField", "Base");
    w.key(Key::Enter, Mods::NONE);
    assert_eq!(w.rt.state.panels.generator.analysis.inputs()[1], "Base");
    w.dialog_shell(&["build"]);
    w.assert_view("generator", &["variable", "add", "outputVariable", "build"]);
    w.click("dismiss");
    w.close()
}
#[test]
fn picker_preview_and_export() {
    let mut w = TestWindow::new(0);
    w.use_builtin_picker();
    w.act(A::File(F::Open));
    w.picker_ready();
    w.key(Key::Down, Mods::NONE);
    assert_eq!(w.rt.state.panels.picker().unwrap().cursor(), Some(0));
    w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("listing")));
    w.dialog_shell(&["cancel", "submit"]);
    w.assert_view("picker", &["listing", "breadcrumbs", "entry0", "raw"]);
    w.click("raw");
    assert!(w.rt.state.panels.picker().unwrap().raw);
    w.key(Key::Escape, Mods::NONE);
    assert!(!w.rt.state.panels.picker().unwrap().raw);
    w.click("cancel");
    w.act(A::File(F::SaveAs));
    w.picker_ready();
    assert!(
        w.rt.state
            .panels
            .picker()
            .unwrap()
            .filename
            .ends_with(".lrs")
    );
    w.click("cancel");
    w.act(A::File(F::ExportImage));
    w.rt.invalidate();
    w.frame(None);
    assert_eq!(w.canvas.slots, 3);
    for key in ["out", "in", "match", "grid", "fit"] {
        w.click(key)
    }
    w.image_ready();
    assert_ne!(w.image().policy.show_grid, w.rt.state.m.settings.show_grid);
    let before = w.image().frame().unwrap();
    let (x, y) = w.rt.find("preview").unwrap();
    w.rt.pointer_down(x, y);
    w.rt.pointer_move(x + 33., y + 27.);
    w.rt.pointer_up(x + 33., y + 27.);
    w.frame(None);
    assert!(w.image().frame().unwrap().center()[0] < before.center()[0]);
    w.replace("width", "960");
    w.key(Key::Enter, Mods::NONE);
    w.image_ready();
    let v = w.image().clone();
    let size = v.frame().unwrap().output().dimensions();
    assert_eq!(size.0, 960);
    w.dialog_shell(&["capture"]);
    w.assert_view(
        "preview",
        &["preview", "width", "height", "grid", "capture"],
    );
    assert_eq!(w.canvas.slots, 3);
    assert!(w.canvas.preview.is_some());
    let recent = w.rt.state.m.recent().to_owned();
    w.click("capture");
    w.act(A::Panel(slew_app::dialogs::Event::Preview(
        slew_app::dialogs::preview::Op::ChoosePath,
    )));
    w.picker_ready();
    assert!(w.canvas.preview.is_none());
    w.click("cancel");
    w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("capture")));
    assert_eq!(w.image().frame(), v.frame());
    assert_eq!(w.image().policy, v.policy);
    w.click("capture");
    w.picker_ready();
    let dir = slew_app::test_support::Temp::new();
    let path = dir.path("export.png");
    fs::write(&path, b"overwrite guard").unwrap();
    w.submit_path(&path);
    w.rt.invalidate();
    w.frame(None);
    assert!(matches!(w.rt.state.panels.host, Some(H::ReplaceImage(_))));
    assert_eq!(fs::read(&path).unwrap(), b"overwrite guard");
    w.dialog_shell(&["cancel", "replace"]);
    w.assert_view("replace", &["replace", "cancel"]);
    w.click("cancel");
    assert_eq!(fs::read(&path).unwrap(), b"overwrite guard");
    assert_eq!(w.image().frame(), v.frame());
    assert_eq!(w.image().policy, v.policy);
    assert!(w.image().ready());
    w.click("capture");
    w.picker_ready();
    w.submit_path(&path.with_extension(""));
    w.key(Key::Tab, Mods::NONE);
    w.key(Key::Enter, Mods::NONE);
    assert!(matches!(w.rt.state.panels.host, Some(H::ReplaceImage(_))));
    assert_eq!(fs::read(&path).unwrap(), b"overwrite guard");
    w.key(Key::Text(" ".into()), Mods::NONE);
    assert_eq!(w.rt.state.m.recent(), recent);
    assert!(!w.rt.state.doc.dirty);
    assert!(matches!(
        w.rt.state.panels.host,
        Some(H::ImageMessage {
            title: "Image exported",
            ..
        })
    ));
    let image = image::open(path).unwrap().into_rgba8();
    assert_eq!(image.dimensions(), size);
    assert!(image.pixels().any(|p| p != image.get_pixel(0, 0)));
    w.click("dismiss");
    w.close()
}
#[test]
fn base_visibility_checkboxes_refresh_retained_canvas_without_selecting_tools() {
    let mut circuit = slew_core::Circuit::default();
    let items = [(Kind::Text, 60), (Kind::Frame, 300), (Kind::Callout, 540)];
    for (kind, x) in items {
        let mut c = Component::new(kind, Point::new(x, 140));
        c.label = kind.name().into();
        circuit.add_component(c);
    }
    let mut w = fixture("base-visibility", &Project::single("Base", circuit));
    w.live_canvas();
    w.rt.update(|s, _| {
        s.m.settings.show_grid = false;
        s.fit = false;
        s.view.camera = slew_editor::Camera {
            zoom: 1.,
            offset: slew_editor::Vec2F::ZERO,
        };
    });
    w.act(A::Tool(Tool::Place(Kind::Pin)));
    w.click("components");
    w.reveal_and_click("groupBase");
    let project = w.rt.state.m.editor.session.project.clone();
    let revision = w.rt.state.m.document_revision();
    let ink = |w: &TestWindow| {
        let pixels = w.pixels();
        let [left, top] = w.rt.state.slot.map(|v| v.round() as u32);
        items.map(|(_, x)| {
            let region =
                image::imageops::crop_imm(&pixels, left + x as u32 - 10, top + 100, 210, 190)
                    .to_image();
            region.pixels().any(|p| *p != region[(0, 0)])
        })
    };
    assert_eq!(ink(&w), [true; 3]);
    for (i, (kind, _)) in items.into_iter().enumerate() {
        let key = format!("show{}", kind.name());
        let toggle =
            w.rt.elements()
                .into_iter()
                .find(|n| n.key.as_deref() == Some(&key))
                .unwrap();
        assert_eq!(toggle.role, "checkbox");
        assert!(toggle.focusable && !toggle.disabled);
        assert_eq!(
            toggle.label.unwrap(),
            format!("Show {} on canvas", kind.name())
        );
        for show in [false, true] {
            w.reveal("sidebar", &key);
            let (x, y) = w.rt.find(&key).unwrap();
            w.rt.pointer_move(x, y);
            w.rt.pointer_down(x, y);
            assert!(w.rt.state.placement.is_none());
            w.rt.pointer_up(x, y);
            w.frame(None);
            w.compare_cold(&key);
            let mut expected = [true; 3];
            expected[i] = show;
            assert_eq!(ink(&w), expected);
            let s = &w.rt.state;
            assert_eq!(s.m.editor.base_visibility.shows(kind), show);
            assert_eq!(s.m.editor.tool, Tool::Place(Kind::Pin));
            assert!(s.placement.is_none() && !s.doc.dirty);
            assert_eq!(s.m.editor.session.project, project);
            assert_eq!(s.m.document_revision(), revision);
            assert!(!s.m.editor.can_undo());
        }
    }
    for (kind, _) in items {
        w.reveal_and_click(&format!("kind{}", kind.name()));
        assert_eq!(w.rt.state.m.editor.tool, Tool::Place(kind));
    }
    w.reveal_and_click("showCallout");
    let (x, y) = w.rt.find("kindCallout").unwrap();
    w.rt.pointer_down(x, y);
    w.rt.pointer_move(900., 530.);
    w.frame(None);
    assert!(w.rt.presented("dragGhost").is_some());
    w.rt.pointer_up(900., 530.);
    w.frame(None);
    let editor = &w.rt.state.m.editor;
    assert!(editor.base_visibility.callout);
    assert_eq!(editor.session.circuit.components.len(), 4);
    assert_eq!(editor.session.circuit.components[3].kind, Kind::Callout);
    w.close();
}

#[test]
fn catalogue_and_prompts() {
    let mut w = TestWindow::new(0);
    w.use_builtin_picker();
    let clipboard = rune::clipboard::memory();
    w.rt.use_clipboard(&clipboard);
    w.click("components");
    w.click("groupWiring");
    assert!(w.rt.presented("kindPin").is_some());
    w.click("groupWiring");
    assert!(w.rt.presented("kindPin").is_none());
    w.replace("catalogueSearch", "gate");
    let mods = Mods {
        ctrl: true,
        cmd: true,
        ..Mods::NONE
    };
    w.key(Key::Command('a'), mods);
    w.key(Key::Command('x'), mods);
    assert_eq!(
        clipboard.text().as_deref().map(String::as_str),
        Some("gate")
    );
    w.key(Key::Command('v'), mods);
    assert_eq!(
        w.rt.state.fields.model(Edit::Catalogue).unwrap().text,
        "gate"
    );

    w.click("groupWiring");
    assert!(w.rt.state.shell.nav.toggled.contains("search/Wiring"));
    w.rt.pointer_move(1030., 745.);
    w.assert_view(
        "catalogue",
        &["components", "groupGates", "catalogueSearch"],
    );
    w.click("clearSearch");
    w.click("diagnostics");
    assert!(w.rt.state.shell.issues);
    w.click("circuits");
    w.act(A::Tool(Tool::Place(Kind::Text)));
    let slot = Form::build(&w.rt.state.m)
        .rows
        .into_iter()
        .find_map(|r| match r {
            Row::Field(i, _, Control::Color(v)) if v.len() == 4 => Some(i),
            _ => None,
        })
        .unwrap();
    w.reveal_and_click(&format!("color{slot}"));
    w.replace("hex", "bad");
    w.key(Key::Enter, Mods::NONE);
    assert!(w.rt.a11y_json().contains("Enter 8 hex digits"));
    w.key(Key::Escape, Mods::NONE);
    assert!(!w.rt.state.shell.invalid);
    w.replace("hex", "186AD9EB");
    w.replace("channel0", "32");
    w.dialog_shell(&["accept"]);
    w.assert_view("color", &["hex", "channel0", "channel3", "accept"]);
    w.click("accept");
    assert!(
        Form::build(&w.rt.state.m)
            .rows
            .iter()
            .any(|r| matches!(r,Row::Field(_,_,Control::Color(v)) if v==&[32,106,217,235]))
    );
    w.act(A::Tool(Tool::Select));
    w.act(A::Dialog(D::ProjectOptions));
    w.dialog_shell(&[]);
    w.assert_view("options", &["resolve", "open1"]);
    w.click("open1");
    assert_eq!(w.rt.state.m.active_circuit(), 1);
    assert!(!w.rt.state.blocked());
    w.click("settings");
    w.click("category8");
    w.click("restoreSettings");
    w.assert_view("restore", &["keepSettings", "confirmSettings"]);
    w.click("keepSettings");
    w.click("exportSettings");
    w.picker_ready();
    w.click("cancel");
    w.click("dismiss");
    w.act(A::CustomRate);
    w.replace("rate", "64");
    w.dialog_shell(&["accept"]);
    w.assert_view("rate", &["rate", "accept"]);
    w.click("accept");
    assert_eq!(w.rt.state.m.settings.tick_hz.get(), 64);
    w.act(A::About);
    w.dialog_shell(&[]);
    w.assert_view("about", &["dismiss"]);
    w.click("dismiss");
    w.act(A::Project(
        w.rt.state.m.active_circuit(),
        CircuitCommand::Add,
    ));
    w.replace("name", "Example");
    w.dialog_shell(&["accept"]);
    w.assert_view("name", &["name", "accept"]);
    w.click("accept");
    assert_eq!(w.rt.state.m.circuit_name(), "Example");
    let id = w.rt.state.m.active_circuit();
    w.click(&format!("circuit{id}"));
    w.key(Key::Function(2), Mods::NONE);
    assert!(w.rt.a11y_json().contains("Rename circuit"));
    w.replace("name", "Demo");
    w.click("accept");
    assert_eq!(w.rt.state.m.circuit_name(), "Demo");
    w.act(A::Project(
        w.rt.state.m.active_circuit(),
        CircuitCommand::Remove,
    ));
    w.dialog_shell(&["cancel", "accept"]);
    w.assert_view("remove", &["accept", "cancel"]);
    w.click("accept");
    assert_eq!(w.rt.state.m.project().circuits.len(), 1);
    w.rt.state.show(Modal::Error("Example error".into()));
    w.rt.invalidate();
    w.frame(None);
    w.dialog_shell(&[]);
    w.assert_view("error", &["dismiss"]);
    assert!(w.rt.a11y_json().contains("Example error"));
    w.click("dismiss");
    let rows = (0..2)
        .map(|i| PluginRow {
            source: slew_core::plugin::PluginSource {
                plugin: format!("example{i}"),
                version: "1".into(),
                path: "demo.wasm".into(),
                fallback: "".into(),
            },
            location: format!("missing{i}.wasm"),
            error: Some("Missing".into()),
            fallback: None,
            changed: false,
        })
        .collect();
    w.rt.state.present_host(H::Plugins(rows));
    w.rt.invalidate();
    w.frame(None);
    w.compact_dialog_action("nextError");
    w.key(Key::Tab, Mods::NONE);
    w.key(Key::Tab, Mods::NONE);
    w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("dismiss")));
    w.click("nextError");
    assert!(w.rt.state.edit == Some(Edit::Panel(Input::Location(0))));
    w.click("nextError");
    assert!(w.rt.state.edit == Some(Edit::Panel(Input::Location(1))));
    w.key(Key::Tab, Mods::NONE);
    assert!(w.rt.state.panels.ring.active.is_some() && w.rt.state.edit.is_none());
    w.key(
        Key::Tab,
        Mods {
            shift: true,
            ..Mods::NONE
        },
    );
    assert!(w.rt.state.edit == Some(Edit::Panel(Input::Location(1))));
    w.key(Key::Text("x".into()), Mods::NONE);
    w.key(Key::Escape, Mods::NONE);
    assert!(matches!(&w.rt.state.panels.host, Some(H::Plugins(rows))
        if rows[1].location == "missing1.wasm" && rows[1].error.is_some() && !rows[1].changed));
    w.dialog_shell(&["cancel", "apply"]);
    w.assert_view("plugins", &["location0", "nextError", "all"]);
    w.rt.state.panels.host = None;
    let mut recovery = slew_editor::RecoveryView {
        owned: true,
        ..Default::default()
    };
    recovery.state = slew_editor::SnapshotState::Available {
        source: Some("test.lrs".into()),
        saved_at: 1,
    };
    w.rt.state.present_host(H::Recovery(recovery));
    w.rt.invalidate();
    w.frame(None);
    w.key(Key::Escape, Mods::NONE);
    w.assert_view("recovery", &["recover"]);
    assert!(w.rt.presented("recover").is_some() && w.rt.a11y_json().contains("recover"));
    w.rt.state.present_host(H::Message {
        title: "Notice".into(),
        body: "Saved copy".into(),
    });
    w.rt.invalidate();
    w.frame(None);
    w.dialog_shell(&[]);
    w.assert_view("notice", &["dismiss"]);
    assert!(w.rt.a11y_json().contains("Saved copy"));
    w.key(Key::Tab, Mods::NONE);
    w.key(
        Key::Tab,
        Mods {
            shift: true,
            ..Mods::NONE
        },
    );
    assert!(w.rt.state.panels.ring.active == Some(slew_app::dialogs::host_controls::Stop::Dismiss));
    w.key(Key::Enter, Mods::NONE);
    assert!(w.rt.state.panels.host.is_none());
    w.close()
}

#[test]
fn alu_appearance() {
    let mut w = TestWindow::open(example(0).with_file_name("library").join("course-core.lrs"));
    let id = w.rt.state.m.project().named("◆ALU").unwrap().id;
    w.reveal_and_click(&format!("circuit{id}"));
    w.click(&format!("circuit{id}"));
    assert_eq!(w.rt.state.m.active_circuit(), id);
    w.reveal_and_click("appearance");
    assert!(w.rt.state.art());
    w.click("snap");
    w.click("snap");
    w.act(A::Draw(Art::Polyline));
    let [x, y] = w.rt.state.slot;
    for (a, b) in [(515., 235.), (625., 175.), (725., 255.), (830., 210.)] {
        w.rt.pointer_move(x + a, y + b);
        w.rt.pointer_down(x + a, y + b);
        w.rt.pointer_up(x + a, y + b);
        w.frame(None)
    }
    w.key(Key::Enter, Mods::NONE);
    let shape = |s: &State| {
        s.m.appearance
            .preview(&s.m.editor)
            .shapes
            .last()
            .unwrap()
            .clone()
    };
    let poly = shape(&w.rt.state);
    assert_eq!(poly.geometry.handles().len(), 4);
    w.act(A::Draw(Art::Select));
    w.act(A::Target(slew_editor::appearance::Target::Shape(poly.id)));
    w.act(A::Vertex(poly.id, 1));
    w.act(A::Artwork(Cmd::AddVertex));
    assert_eq!(shape(&w.rt.state).geometry.handles().len(), 5);
    w.act(A::Artwork(Cmd::RemoveVertex));
    assert_eq!(shape(&w.rt.state).geometry.handles().len(), 4);
    w.act(A::Command(C::AppearanceUndo));
    assert_eq!(shape(&w.rt.state).geometry.handles().len(), 5);
    w.act(A::Command(C::AppearanceRedo));
    assert_eq!(shape(&w.rt.state).geometry.handles().len(), 4);
    w.act(A::Target(slew_editor::appearance::Target::Shape(poly.id)));
    w.assert_view("alu", &["snap", "appearance", "tool0"]);
    let mods = Mods {
        ctrl: true,
        cmd: true,
        ..Mods::NONE
    };
    let clipboard = rune::clipboard::memory();
    w.rt.use_clipboard(&clipboard);
    w.act(A::Command(C::AppearanceCopy));
    assert!(clipboard.text().is_some_and(|s| s.contains("appearance")));
    w.key(Key::Command('c'), mods);
    assert_eq!(w.rt.state.m.appearance.clipboard.len(), 1);
    let n =
        w.rt.state
            .m
            .appearance
            .preview(&w.rt.state.m.editor)
            .shapes
            .len();
    w.key(Key::Command('x'), mods);
    assert_eq!(
        w.rt.state
            .m
            .appearance
            .preview(&w.rt.state.m.editor)
            .shapes
            .len(),
        n - 1
    );
    w.key(Key::Command('v'), mods);
    assert_eq!(
        shape(&w.rt.state).geometry.handles()[0],
        poly.geometry.handles()[0] + Point::new(10, 10)
    );
    w.act(A::Generate);
    w.dialog_shell(&["cancel", "accept"]);
    w.assert_view("generate-package", &["accept", "cancel"]);
    w.click("accept");
    assert!(w.rt.state.m.editor.session.circuit.appearance.is_some());
    w.act(A::Revert);
    assert!(w.rt.a11y_json().contains("Restore default appearance"));
    w.key(Key::Tab, Mods::NONE);
    w.key(Key::Enter, Mods::NONE);
    assert!(w.rt.state.m.editor.session.circuit.appearance.is_some());
    w.click("accept");
    assert!(w.rt.state.m.editor.session.circuit.appearance.is_none());
    w.close()
}

#[test]
fn runtime_inspector_and_ram() {
    let mut c = slew_core::Circuit::default();
    let mut pin = Component::new(Kind::Pin, Point::new(150, 160));
    pin.bits = 8;
    let mut ram = Component::new(Kind::Ram, Point::new(480, 180));
    ram.bits = 8;
    ram.memory.address_bits = 8;
    c.add_component(pin);
    c.add_component(Component::new(Kind::Button, Point::new(220, 300)));
    c.add_component(ram);
    let mut w = fixture("runtime", &Project::single("Runtime", c));
    let parts = &w.rt.state.m.editor.session.circuit.components;
    let (pin, button, ram) = (parts[0].id, parts[1].id, parts[2].id);
    w.act(A::Issue([pin].into()));
    assert!(w.rt.presented("bit0").is_none());
    assert!(w.rt.presented(&format!("input{pin}")).is_none());
    assert!(
        !w.rt
            .elements()
            .iter()
            .any(|el| el.path.contains("/inspector/") && el.path.contains("section-0"))
    );
    w.act(A::Issue([button].into()));
    assert!(w.rt.presented("hold").is_none());
    assert!(
        !w.rt
            .elements()
            .iter()
            .any(|el| el.path.contains("/inspector/") && el.path.contains("section-0"))
    );
    w.act(A::Dialog(D::Memory {
        placing: false,
        id: ram,
    }));
    w.replace("through", "09");
    w.replace("word", "A7");
    w.click("fill");
    assert!(!w.rt.state.panels.hex.failed);
    w.until(|s| {
        s.m.editor
            .simulation
            .view
            .memories
            .get(&ram)
            .is_some_and(|d| d.get(9) == 0xa7)
    });
    w.assert_view("ram", &["word9", "through", "clear"]);
    for k in [Key::Escape, Key::Enter] {
        w.click("clear");
        w.key(k, Mods::NONE);
        assert!(w.rt.state.panels.hex.confirm.is_none());
        assert_eq!(
            w.rt.state.m.editor.simulation.view.memories[&ram].get(9),
            0xa7
        );
    }
    w.click("clear");
    w.key(Key::Tab, Mods::NONE);
    w.key(Key::Enter, Mods::NONE);
    assert!(w.rt.state.panels.hex.confirm.is_some());
    w.key(Key::Text(" ".into()), Mods::NONE);
    w.until(|s| s.m.editor.simulation.view.memories[&ram].get(9) == 0);
    w.click("dismiss");
    assert!(!w.rt.state.doc.dirty);
    w.close()
}

fn register_project(dir: &slew_plugin_fixtures::ModuleDir, location: &str) -> Vec<u8> {
    let bytes = slew_plugin_fixtures::registers();
    dir.write("registers.wasm", bytes);
    let guest = slew_plugin::Plugin::load(bytes).unwrap();
    let tool = guest.manifest().components().remove(0);
    let mut project = Project::default();
    project
        .plugin_sources
        .push(slew_core::plugin::PluginSource {
            plugin: tool.plugin.clone(),
            version: tool.version.clone(),
            path: location.into(),
            fallback: String::new(),
        });
    let mut component = Component::from_plugin(tool, Point::ZERO);
    component.label = "Register File".into();
    project.main_circuit_mut().circuit.add_component(component);
    slew_file::native::IdentityAssignments::default()
        .complete(&mut project)
        .unwrap();
    slew_file::serialize_native(&project).unwrap()
}

#[test]
fn relink_native_plugin() {
    let mut w = TestWindow::new(0);
    w.use_builtin_picker();
    let dir = slew_plugin_fixtures::ModuleDir::create();
    let bytes = register_project(&dir, "missing-course.wasm");
    let module = dir.path("registers.wasm");
    let path = dir.write("relink.lrs", &bytes);
    w.act(A::File(F::Open));
    w.picker_ready();
    w.rt.update(|s, _| s.answer(R::Pick(path.clone())));
    w.until(|s| !s.session.loading());
    assert!(matches!(&w.rt.state.panels.host,Some(H::Plugins(rows)) if rows[0].error.is_some()));
    w.click("nextError");
    w.assert_view("relink", &["location0", "browse0", "check0", "apply"]);
    w.key(Key::Tab, Mods::NONE);
    assert!(
        w.rt.state.panels.ring.active
            == Some(slew_app::dialogs::host_controls::Stop::Respond(
                R::BrowsePlugin(0)
            ))
    );
    w.key(Key::Enter, Mods::NONE);
    w.picker_ready();
    w.dialog_shell(&["cancel", "submit"]);
    w.click("cancel");
    w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("browse0")));
    w.click("location0");
    let clipboard = rune::clipboard::memory();
    w.rt.use_clipboard(&clipboard);
    let mods = Mods {
        ctrl: true,
        cmd: true,
        ..Mods::NONE
    };
    w.key(Key::Command('a'), mods);
    w.key(Key::Command('x'), mods);
    clipboard.set_text(module.to_str().unwrap());
    w.key(Key::Command('v'), mods);
    assert!(w.rt.a11y_json().contains("Location changed"));
    w.click("all");
    w.until(|s| !s.session.loading());
    assert!(matches!(&w.rt.state.panels.host,Some(H::Plugins(rows)) if rows[0].error.is_none()));
    assert!(w.rt.a11y_json().contains("Plugin ready"));
    w.click("apply");
    w.until(|s| !s.session.loading() && !s.m.editor.simulation.view.awaiting_snapshot);
    assert_eq!(w.rt.state.doc.path.as_ref(), Some(&path));
    assert!(!w.rt.state.m.needs_plugin_resolution());
    assert_eq!(w.rt.state.m.editor.simulation.view.plugin_error_count, 0);
    assert_eq!(fs::read(path).unwrap(), bytes);
    w.close()
}

#[test]
fn plain_text_clipboard_reaches_canvas_keyboard() {
    let mut circuit = slew_core::Circuit::default();
    let id = circuit.add_component(Component::new(Kind::Keyboard, Point::new(150, 160)));
    let mut w = fixture("keyboard", &Project::single("Typing", circuit));
    w.act(A::Tool(Tool::Poke));
    w.rt.state.m.editor.simulation.keyboard_focus = Some(id);
    let clipboard = rune::clipboard::memory();
    clipboard.set_text("ab");
    w.rt.use_clipboard(&clipboard);
    w.key(
        Key::Command('v'),
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::NONE
        },
    );
    let start = Instant::now();
    while w.rt.state.m.editor.simulation.view.keyboards[&id].len() < 2
        && start.elapsed() < Duration::from_secs(3)
    {
        w.frame(None);
    }
    assert_eq!(w.rt.state.m.editor.simulation.view.keyboards[&id], [97, 98]);
    w.close()
}

impl TestWindow {
    fn reveal(&mut self, scope: &str, key: &str) {
        self.rt
            .update(|_, tx| tx.scroll_center_unless_visible_in_instant(scope, key));
        self.frame(None);
    }
    fn submit_path(&mut self, path: &std::path::Path) {
        self.replace("filename", path.to_str().unwrap());
        self.key(Key::Enter, Mods::NONE);
        self.until(|s| s.panels.picker().is_none_or(|p| !p.pending));
    }
    fn visible_in(&mut self, scope: &str, key: &str) {
        for _ in 0..4 {
            self.frame(None);
        }
        let ([_, top, _, height], _) = self.rt.presented(scope).unwrap();
        let ([_, y, _, h], _) = self
            .rt
            .presented(key)
            .unwrap_or_else(|| panic!("missing {key}"));
        assert!(
            y >= top - 1. && y + h <= top + height + 1.,
            "{key} {y}+{h} outside {scope} {top}+{height}"
        );
    }
}
#[test]
fn virtual_tables_and_picker() {
    let mut circuit = slew_core::Circuit::default();
    let mut pla = Component::new(Kind::PlaRom, Point::new(200, 200));
    pla.pla = slew_core::Pla::new(4, 32, 4);
    for r in 0..31 {
        pla.pla.set_input(r, 0, slew_core::PlaInput::Direct);
    }
    for output in 0..4 {
        pla.pla.set_output(0, output, true);
    }
    let id = circuit.add_component(pla);
    let mut w = fixture("virtual", &Project::single("Virtual", circuit));
    w.use_builtin_picker();
    w.act(A::Dialog(D::Pla { placing: false, id }));
    w.rt.update(|_, tx| tx.scroll_to_instant("matrix", 0., 512.));
    w.visible_in("matrix", "cell17-0");
    assert_eq!(w.rt.state.panels.grid.row, 0);
    w.click("issues");
    assert_eq!(w.rt.state.panels.grid.row, 31);
    w.visible_in("matrix", "cell31-0");
    w.rt.update(|_, tx| tx.scroll_to_instant("matrix", 0., 0.));
    w.visible_in("matrix", "cell0-0");
    w.click("issues");
    w.visible_in("matrix", "cell31-0");
    w.key(Key::Home, Mods::NONE);
    w.visible_in("matrix", "cell0-0");
    w.key(Key::End, Mods::NONE);
    w.visible_in("matrix", "cell31-0");
    w.click("dismiss");
    w.rt.state.m.settings.truth_table = true;
    w.act(A::Dialog(D::Generator));
    let mut a = Analysis::default();
    for i in 0..12 {
        a.add_input(format!("A{i}")).unwrap();
    }
    for i in 0..32 {
        a.add_output(format!("Y{i}")).unwrap();
    }
    assert_eq!(a.rows(), 4096);
    w.rt.state.panels.generator.analysis = a;
    w.click("table");
    assert!(w.rt.presented("value4095-12").is_none());
    w.rt.update(|_, tx| tx.scroll_to_instant("truth", 0., 32. * 1900.));
    w.visible_in("truth", "value1901-12");
    assert_eq!(w.rt.state.panels.grid.row, 0);
    assert!(w.rt.presented("value0-12").is_none());
    w.key(Key::Home, Mods::NONE);
    w.visible_in("truth", "value0-12");
    w.click("right0");
    w.click("right1");
    assert!(w.rt.presented("input6").is_some() && w.rt.presented("output18").is_some());
    for (key, r) in [
        (Key::End, 4095),
        (Key::Up, 4094),
        (Key::PageUp, 4084),
        (Key::PageDown, 4094),
        (Key::Down, 4095),
        (Key::Home, 0),
    ] {
        w.key(key, Mods::NONE);
        assert_eq!(w.rt.state.panels.grid.row, r);
        w.visible_in("truth", &format!("value{r}-12"));
        if r == 4095 {
            w.key(Key::Text("1".into()), Mods::NONE);
            assert_eq!(
                w.rt.state.panels.generator.analysis.outputs()[0].values()[4095],
                Cell::One
            );
        }
    }
    for _ in 0..31 {
        w.key(Key::Right, Mods::NONE);
    }
    w.key(Key::End, Mods::NONE);
    w.visible_in("truth", "value4095-43");
    assert!(w.rt.presented("value0-43").is_none());
    for (key, cell) in [
        ("0", Cell::Zero),
        ("1", Cell::One),
        ("X", Cell::DontCare),
        (" ", Cell::Zero),
    ] {
        w.key(Key::Text(key.into()), Mods::NONE);
        assert_eq!(
            w.rt.state.panels.generator.analysis.outputs()[31].values()[4095],
            cell
        );
    }
    w.click("toExpressions");
    w.dialog_shell(&["cancel", "confirmConvert"]);
    w.click("cancel");
    w.click("dismiss");
    w.rt.state.m.settings.truth_table = false;
    w.act(A::Dialog(D::Generator));
    assert!(w.rt.presented("truth").is_none() && w.rt.presented("hiddenReason").is_some());
    assert_eq!(
        w.rt.state.panels.generator.analysis.outputs()[31].values()[4095],
        Cell::Zero
    );
    w.click("dismiss");
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
        "target/fixtures/deep-{}/a/b/c/d/e/f/g/h/i/j/k",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    let last = slew_app::dialogs::picker::LIMIT + 1;
    for i in 0..=last {
        fs::write(dir.join(format!("{i:05}.lrs")), "").unwrap();
    }
    w.act(A::File(F::Open));
    w.picker_ready();
    w.act(A::Panel(slew_app::dialogs::Event::Picker(
        slew_app::dialogs::picker::Op::Visit(dir.clone()),
    )));
    w.picker_ready();
    assert!(
        w.rt.presented(&format!("crumb{}", dir.ancestors().count() - 1))
            .is_some()
    );
    assert!(w.rt.presented("crumb0").is_some());
    let fixed = |w: &TestWindow| {
        ["breadcrumbs", "filename", "submit"].map(|key| w.rt.presented(key).unwrap().0)
    };
    let before = fixed(&w);
    w.rt.update(|_, tx| tx.scroll_to_instant("listing", 0., 32. * 130.));
    w.visible_in("listing", "entry131");
    assert_eq!(fixed(&w), before);
    assert!(w.rt.presented(&format!("entry{last}")).is_none());
    w.key(Key::End, Mods::NONE);
    assert_eq!(w.rt.state.panels.picker().unwrap().cursor(), Some(last));
    w.visible_in("listing", &format!("entry{last}"));
    w.rt.update(|_, tx| tx.scroll_to_instant("listing", 0., 0.));
    w.visible_in("listing", "entry0");
    w.key(Key::End, Mods::NONE);
    w.visible_in("listing", &format!("entry{last}"));
    w.key(Key::Home, Mods::NONE);
    w.visible_in("listing", "entry0");
    fs::remove_dir_all(&dir).unwrap();
    w.click("cancel");
    w.close();
}
#[test]
fn import_memory_images() {
    for kind in [Kind::Rom, Kind::Ram] {
        let mut circuit = slew_core::Circuit::default();
        let mut part = Component::new(kind, Point::new(300, 180));
        part.bits = 8;
        part.memory.address_bits = 16;
        let id = circuit.add_component(part);
        let mut w = fixture(
            &format!("import-{kind:?}"),
            &Project::single("Import", circuit),
        );
        w.use_builtin_picker();
        let path = w.rt.state.doc.path.clone().unwrap().with_extension("hex");
        fs::write(&path, "v2.0 raw\nAB 12 34\n").unwrap();
        w.act(A::Dialog(D::Memory { placing: false, id }));
        let source = w.rt.state.doc.path.clone().unwrap();
        let saved = fs::read(&source).unwrap();
        let invalid = path.with_extension("bad.hex");
        fs::write(&invalid, "v2.0 raw\n12 zz").unwrap();
        w.click("import");
        w.picker_ready();
        assert!(
            w.rt.state
                .panels
                .picker()
                .unwrap()
                .entries()
                .iter()
                .all(|(p, dir)| *dir || p.extension().unwrap().eq_ignore_ascii_case("hex"))
        );
        w.click("cancel");
        w.click("import");
        w.picker_ready();
        w.submit_path(&invalid);
        assert!(matches!(w.rt.state.panels.host, Some(H::Message { .. })));
        w.click("dismiss");
        assert!(!w.rt.state.doc.dirty);
        w.click("import");
        w.picker_ready();
        w.submit_path(&path);
        assert!(w.rt.state.panels.host.is_none());
        if kind == Kind::Ram {
            w.until(|s| {
                s.m.editor
                    .simulation
                    .view
                    .memories
                    .get(&id)
                    .is_some_and(|m| m.get(0) == 0xab)
            });
            w.click("import");
            w.picker_ready();
            w.submit_path(&invalid);
            w.click("dismiss");
            assert_eq!(
                w.rt.state.m.editor.simulation.view.memories[&id].get(0),
                0xab
            );
            assert!(!w.rt.state.doc.dirty);
        } else {
            assert_eq!(
                w.rt.state
                    .m
                    .editor
                    .session
                    .circuit
                    .component(id)
                    .unwrap()
                    .memory
                    .contents
                    .get(0),
                0xab
            );
            assert!(w.rt.state.doc.dirty);
        }
        assert_eq!(fs::read(&source).unwrap(), saved);
        let export = path.with_extension("export.hex");
        let _ = fs::remove_file(&export);
        w.click("exportMemory");
        w.picker_ready();
        w.submit_path(&export);
        assert!(w.rt.state.panels.host.is_none());
        let saved = fs::read_to_string(&export).unwrap();
        assert_eq!(
            slew_file::parse_hex(&saved, 16, 8).unwrap(),
            slew_file::parse_hex("v2.0 raw\nAB 12 34", 16, 8).unwrap()
        );
        fs::remove_file(export).unwrap();
        assert_eq!(w.rt.state.panels.hex.word, "AB");
        assert!(w.rt.a11y_json().contains("AB"));
        w.click("word2");
        assert_eq!(w.rt.state.panels.hex.word, "34");
        w.replace("address", "FFFF");
        w.key(Key::Enter, Mods::NONE);
        assert_eq!(w.rt.state.m.memory.address, 65535);
        assert!(w.rt.presented("word65535").is_some());
        w.click("previous");
        assert_eq!(w.rt.state.m.memory.address, 65503);
        w.click("next");
        assert_eq!(w.rt.state.m.memory.address, 65535);
        w.click("dismiss");
        w.close();
    }
}

mod inspector;
mod parity;
mod preferences;

#[test]
fn project_options_and_focus() {
    let mut w = TestWindow::new(0);
    w.use_builtin_picker();
    let m = &mut w.rt.state.m;
    let a = m.editor.session.project.add("ModuleA".into()).unwrap();
    let b = m.editor.session.project.add("ModuleB".into()).unwrap();
    for (id, name) in [(a, "Library A"), (b, "Library B")] {
        m.editor
            .session
            .project
            .circuit_libraries
            .push(slew_core::CircuitLibrarySource {
                id: format!("lib{id}"),
                name: name.into(),
                path: format!("lib{id}.lrs"),
                fallback: String::new(),
                content_sha256: "1".repeat(64),
            });
        m.editor
            .session
            .project
            .plugin_sources
            .push(slew_core::plugin::PluginSource {
                plugin: format!("dep{id}"),
                version: "1".into(),
                path: format!("plugin{id}.wasm"),
                fallback: String::new(),
            });
    }
    w.act(A::Dialog(D::ProjectOptions));
    let tree = w.rt.a11y_json();
    for label in [
        "Library A",
        "Library B",
        "Missing",
        "dependency0",
        "dependency1",
    ] {
        assert!(tree.contains(label), "{label}");
    }
    w.click(&format!("main{b}"));
    assert_eq!(w.rt.state.m.project().main, b);
    w.click(&format!("open{a}"));
    assert_eq!(w.rt.state.m.active_circuit(), a);
    assert!(!w.rt.state.blocked());
    w.act(A::Dialog(D::ProjectOptions));
    w.click("loadPlugin");
    w.picker_ready();
    w.click("cancel");
    assert!(!w.rt.state.blocked());
    for dialog in [D::ProjectOptions, D::Generator] {
        w.act(A::Dialog(dialog));
        w.key(Key::Tab, Mods::NONE);
        w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("dismiss")));
        w.key(Key::Tab, Mods::NONE);
        w.rt.update(|_, tx| assert_ne!(tx.focused(), Some("dismiss")));
        w.key(
            Key::Tab,
            Mods {
                shift: true,
                ..Mods::NONE
            },
        );
        w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("dismiss")));
        w.key(Key::Enter, Mods::NONE);
        assert!(!w.rt.state.blocked());
    }
    w.close();
}

#[test]
fn guarded_dialog_keys() {
    use slew_app::dialogs::host_controls::Stop;
    let mut c = slew_core::Circuit::default();
    let rom = c.add_component(Component::new(Kind::Rom, Point::new(120, 120)));
    let pla = c.add_component(Component::new(Kind::PlaRom, Point::new(350, 120)));
    let mut w = fixture("ring", &Project::single("Ring", c));
    w.use_builtin_picker();
    let shift = Mods {
        shift: true,
        ..Mods::NONE
    };
    w.act(A::Dialog(D::Memory {
        placing: false,
        id: rom,
    }));
    w.click("clear");
    w.dialog_shell(&["keep", "confirm"]);
    w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("keep")));
    w.click("word1");
    assert_eq!(w.rt.state.m.memory.address, 0);
    w.click("import");
    assert!(w.rt.state.panels.host.is_none());
    w.click("dismiss");
    assert!(w.rt.state.panels.hex.confirm.is_none() && w.rt.state.panels.page.is_some());
    w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("clear")));
    w.click("clear");
    w.key(Key::Tab, Mods::NONE);
    assert!(w.rt.state.panels.ring.active == Some(Stop::Clear));
    w.key(Key::Tab, shift);
    w.key(Key::Enter, Mods::NONE);
    assert!(w.rt.state.panels.hex.confirm.is_none());
    w.click("clear");
    w.key(Key::Escape, Mods::NONE);
    assert!(w.rt.state.panels.hex.confirm.is_none());
    w.key(Key::Escape, Mods::NONE);
    w.act(A::Dialog(D::Pla {
        placing: false,
        id: pla,
    }));
    w.click("cell0-0");
    w.key(Key::Escape, Mods::NONE);
    assert!(w.rt.state.panels.discard);
    w.dialog_shell(&["keep", "discard"]);
    let draft = w.rt.state.panels.pla.draft().clone();
    w.click("cell0-0");
    w.key(Key::Text("0".into()), Mods::NONE);
    assert_eq!(w.rt.state.panels.pla.draft(), &draft);
    w.click("dismiss");
    assert!(!w.rt.state.panels.discard && w.rt.state.panels.pla.dirty());
    w.click("dismiss");
    w.key(Key::Tab, shift);
    assert!(w.rt.state.panels.ring.active == Some(Stop::Dismiss));
    w.key(Key::Tab, shift);
    assert!(w.rt.state.panels.ring.active == Some(Stop::Discard));
    w.key(Key::Enter, Mods::NONE);
    assert!(w.rt.state.panels.discard);
    w.key(Key::Tab, Mods::NONE);
    w.key(Key::Enter, Mods::NONE);
    assert!(!w.rt.state.panels.discard);
    w.key(Key::Escape, Mods::NONE);
    w.key(Key::Tab, Mods::NONE);
    w.key(Key::Text(" ".into()), Mods::NONE);
    assert!(!w.rt.state.blocked());
    w.act(A::File(F::Open));
    w.picker_ready();
    w.key(Key::Tab, shift);
    assert!(
        w.rt.state.panels.ring.active == Some(Stop::Picker(slew_app::dialogs::picker::Op::Submit))
    );
    w.key(Key::Tab, Mods::NONE);
    assert!(w.rt.state.panels.ring.active == Some(Stop::Dismiss));
    w.key(Key::Tab, shift);
    w.key(Key::Tab, shift);
    assert!(w.rt.state.panels.ring.active == Some(Stop::Respond(R::Cancel)));
    w.key(Key::Enter, Mods::NONE);
    assert!(!w.rt.state.blocked());
    w.act(A::File(F::ExportImage));
    w.key(Key::Tab, Mods::NONE);
    w.key(Key::Tab, shift);
    w.key(Key::Enter, Mods::NONE);
    assert!(!w.rt.state.blocked());
    w.act(A::Project(
        w.rt.state.m.active_circuit(),
        CircuitCommand::Add,
    ));
    w.replace("name", "Extra");
    w.click("accept");
    w.rt.update(|s, _| s.sync(Trigger::Close));
    w.frame(None);
    assert!(matches!(w.rt.state.panels.host, Some(H::Unsaved)));
    w.dialog_shell(&["discard", "cancel", "save"]);
    w.key(Key::Tab, shift);
    w.key(Key::Enter, Mods::NONE);
    assert!(matches!(w.rt.state.panels.host, Some(H::Unsaved)) && w.rt.state.doc.dirty);
    w.key(Key::Tab, Mods::NONE);
    w.key(Key::Tab, Mods::NONE);
    assert!(w.rt.state.panels.ring.active == Some(Stop::Respond(R::Save)));
    w.key(Key::Tab, shift);
    w.key(Key::Enter, Mods::NONE);
    assert!(w.rt.state.panels.host.is_none() && w.rt.state.doc.dirty);
    w.close();
}

mod native;

#[test]
fn analysis_sections_localize_and_fit_at_all_workspace_scales() {
    use slew_editor::{Language, UiScale};
    let mut w = TestWindow::new(0);
    for language in Language::ALL {
        for (size, ui_scale) in [
            ((720., 480.), UiScale::P150),
            ((1280., 800.), UiScale::P100),
            ((1600., 1000.), UiScale::P80),
        ] {
            w.rt.update(|s, _| {
                s.m.apply_settings(slew_editor::Settings {
                    language,
                    ui_scale,
                    reduce_motion: true,
                    truth_table: true,
                    ..Default::default()
                })
            });
            w.rt.set_viewport(size, 1.);
            w.frame(None);
            w.act(A::Dialog(D::Generator));
            for (section, anchor) in [
                ("inputs", "inputVars"),
                ("source", "target"),
                ("buildOptions", "generatedName"),
                ("expressions", "expressionPane"),
                ("table", "truth"),
            ] {
                if w.rt.presented("sectionChooser").is_some() {
                    w.click("sectionChooser");
                    w.reveal("sections", section);
                }
                w.click(section);
                if section == "table" && w.rt.presented("convert").is_some() {
                    w.click("convert");
                    w.until(|s| !s.panels.generator.stage.running());
                }
                if section == "source" {
                    w.dialog_shell(&["analyze"])
                } else {
                    w.dialog_shell(&["build"])
                }
                assert!(
                    w.rt.a11y_json()
                        .contains(language.translate("Combinational analysis"))
                );
                let [x, y, width, height] = w.rt.presented("dialog").unwrap().0;
                for key in [
                    anchor,
                    "summary",
                    "analysisTabs",
                    "destination",
                    "footerActions",
                ] {
                    let [left, top, wide, tall] =
                        w.rt.presented(key)
                            .unwrap_or_else(|| panic!("missing {key} {size:?}"))
                            .0;
                    assert!(
                        left >= x
                            && top >= y
                            && left + wide <= x + width + 0.5
                            && top + tall <= y + height + 0.5
                            && tall > 10.,
                        "{section} {key} {size:?} {language:?} {:?}",
                        [left, top, wide, tall]
                    );
                }
                if section == "inputs" {
                    for key in ["add", "rename", "moveUp", "moveDown", "remove"] {
                        w.compact_dialog_action(key);
                    }
                }
                if section == "table" {
                    w.visible_in("truth", "value0-2");
                    w.compact_dialog_action("toExpressions");
                }
            }
            w.click("dismiss");
        }
    }
    w.close();
}

#[test]
fn footer_auto_wire_toggle_disables_automatic_wire_transformations() {
    let mut circuit = slew_core::Circuit::default();
    circuit.add_component(Component::new(Kind::Pin, Point::new(100, 100)));
    let moving = circuit.add_component(Component::new(Kind::Probe, Point::new(100, 100)));
    let gate = circuit.add_component(Component::new(
        Kind::Gate(slew_core::Gate::Not),
        Point::new(300, 100),
    ));
    let gate_in = circuit.component(gate).unwrap().ports()[1];
    circuit.add_wire(Point::new(200, 100), gate_in);
    let mut w = fixture("auto_wire", &Project::single("AutoWire", circuit));
    w.frame(None);
    assert!(w.rt.state.m.settings.auto_wire);
    assert!(w.rt.state.m.editor.auto_wire);
    assert!(w.rt.presented("autoWire").is_some());

    w.click("autoWire");
    w.frame(None);
    assert!(!w.rt.state.m.settings.auto_wire);
    assert!(!w.rt.state.m.editor.auto_wire);

    w.rt.update(|s, _| {
        s.m.editor.session.selection.clear();
        s.m.editor.session.selection.insert(moving);
        s.m.editor.nudge(Point::new(40, 0));
    });
    assert_eq!(w.rt.state.m.editor.session.circuit.wires.len(), 1);
    assert_eq!(
        (
            w.rt.state.m.editor.session.circuit.wires[0].a,
            w.rt.state.m.editor.session.circuit.wires[0].b,
        ),
        (Point::new(200, 100), gate_in)
    );

    w.rt.update(|s, _| {
        s.m.editor.session.selection.clear();
        s.m.editor.session.selection.insert(gate);
        s.m.editor.nudge(Point::new(30, 20));
    });
    assert_eq!(w.rt.state.m.editor.session.circuit.wires.len(), 1);
    assert_eq!(
        (
            w.rt.state.m.editor.session.circuit.wires[0].a,
            w.rt.state.m.editor.session.circuit.wires[0].b,
        ),
        (Point::new(200, 100), gate_in)
    );

    w.click("autoWire");
    w.frame(None);
    assert!(w.rt.state.m.settings.auto_wire);
    assert!(w.rt.state.m.editor.auto_wire);
    w.rt.update(|s, _| {
        s.m.editor.undo();
        s.m.editor.undo();
        s.m.editor.session.selection.clear();
        s.m.editor.session.selection.insert(moving);
        s.m.editor.nudge(Point::new(40, 0));
    });
    assert!(w.rt.state.m.editor.session.circuit.wires.len() > 1);
    w.close();
}
