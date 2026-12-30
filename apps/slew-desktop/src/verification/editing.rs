use super::*;
use crate::state::Edit;
use slew_app::{
    dialogs::Input,
    workspace::{Action, Dialog, interaction::Modal},
};
use slew_core::Kind;

const CTRL: Mods = Mods {
    cmd: true,
    ctrl: true,
    ..Mods::NONE
};
const SHIFT: Mods = Mods {
    shift: true,
    ..Mods::NONE
};

impl TestWindow {
    fn active(&mut self) -> &mut rune::TextEdit {
        let s = &mut self.rt.state;
        let field = s.fields.model(s.edit.expect("active field")).unwrap();
        assert!(field.focused);
        field
    }
    fn type_chars(&mut self, text: &str) {
        self.key(Key::Text(text.into()), Mods::NONE);
    }
    fn ctrl(&mut self, c: char) {
        self.key(Key::Command(c), CTRL)
    }
    fn ime(&mut self, event: Ime) {
        self.rt.ime(event);
        self.frame(None)
    }
}

#[test]
fn native_caret_selection_history_and_clipboard() {
    let mut w = TestWindow::new(0);
    let clipboard = rune::clipboard::memory();
    w.rt.use_clipboard(&clipboard);
    w.click("catalogueSearch");
    w.type_chars("alpha beta");
    w.key(Key::Home, Mods::NONE);
    w.key(Key::Right, Mods::NONE);
    w.type_chars("!");
    assert_eq!(w.active().text, "a!lpha beta");
    w.key(Key::Left, Mods::NONE);
    w.key(Key::Delete, Mods::NONE);
    assert_eq!(w.active().text, "alpha beta");
    w.key(Key::End, Mods::NONE);
    w.key(Key::Left, CTRL);
    assert_eq!(w.active().focus, 6);
    w.key(Key::Right, CTRL);
    assert_eq!(w.active().focus, 10);
    w.key(Key::Left, SHIFT);
    w.key(Key::Left, SHIFT);
    assert_eq!(w.active().selected(), "ta");
    w.ctrl('c');
    assert_eq!(clipboard.text().unwrap().as_str(), "ta");
    w.type_chars("es");
    assert_eq!(w.active().text, "alpha bees");
    w.ctrl('z');
    assert_eq!(w.active().text, "alpha beta");
    w.key(
        Key::Command('z'),
        Mods {
            shift: true,
            ..CTRL
        },
    );
    assert_eq!(w.active().text, "alpha bees");
    w.key(Key::Left, SHIFT);
    w.ctrl('x');
    assert_eq!(w.active().text, "alpha bee");
    assert_eq!(clipboard.text().unwrap().as_str(), "s");
    w.key(Key::Home, Mods::NONE);
    w.ctrl('v');
    assert_eq!(w.active().text, "salpha bee");
    w.ctrl('a');
    assert_eq!(w.active().selected(), "salpha bee");
    w.type_chars("first second");
    let ([left, top, width, height], _) = w.rt.presented("catalogueSearch").unwrap();
    let y = top + height / 2.;
    let x = left + 17.;
    for _ in 0..2 {
        w.rt.pointer_move(x, y);
        w.rt.pointer_down(x, y);
        w.rt.pointer_up(x, y);
        w.frame(None);
    }
    assert_eq!(w.active().selected().trim(), "first");
    w.rt.pointer_down(left + width - 8., y);
    w.rt.pointer_move(left + 8., y);
    w.rt.pointer_up(left + 8., y);
    w.frame(None);
    assert_eq!(w.active().selected(), "first second");
    w.key(Key::Escape, Mods::NONE);
    assert!(w.rt.state.edit.is_none());
    assert_eq!(w.rt.state.shell.nav.query(w.rt.state.m.layout.tab), "");
    w.close();
}

#[test]
fn native_ime_replaces_selection_once_and_cancels_preedit() {
    let mut w = TestWindow::new(0);
    w.click("settings");
    w.click("search");
    w.type_chars("a🙂b");
    w.key(Key::Left, Mods::NONE);
    w.key(Key::Left, SHIFT);
    assert_eq!(w.active().selected(), "🙂");
    for t in ["中", "中文"] {
        w.ime(Ime::Preedit(t.into(), Some((t.len(), t.len())), vec![]));
        assert_eq!(w.active().text, "a🙂b");
        assert_eq!(w.rt.state.panels.settings.query, "a🙂b");
        assert_eq!(w.rt.focused_preedit().unwrap().0, t);
        let [x, y, _, height] = w.rt.ime_area().unwrap();
        let ([left, top, width, h], _) = w.rt.presented("search").unwrap();
        assert!((left..=left + width).contains(&x) && (top..=top + h).contains(&y) && height > 0.);
    }
    w.ime(Ime::Commit("中文".into()));
    assert_eq!(w.active().text, "a中文b");
    assert_eq!(w.rt.state.panels.settings.query, "a中文b");
    w.ime(Ime::Preedit("拼".into(), None, vec![]));
    w.ime(Ime::Preedit(String::new(), None, vec![]));
    assert_eq!(w.active().text, "a中文b");
    assert!(w.rt.focused_preedit().is_none());
    w.ime(Ime::Preedit("音".into(), None, vec![]));
    w.key(Key::Escape, Mods::NONE);
    assert_eq!(w.rt.focused_preedit().unwrap().0, "音");
    assert!(w.rt.state.edit == Some(Edit::Search));
    assert_eq!(w.active().text, "a中文b");
    w.ime(Ime::Disabled);
    assert!(w.rt.focused_preedit().is_none());
    assert_eq!(w.active().text, "a中文b");
    w.key(Key::Escape, Mods::NONE);
    assert!(w.rt.state.panels.settings.query.is_empty());
    w.click("dismiss");
    w.close();
}

#[test]
fn inspector_focus_validation_and_canvas_shortcuts() {
    let mut w = TestWindow::new(0);
    let clipboard = rune::clipboard::memory();
    w.rt.use_clipboard(&clipboard);
    w.click("prop0");
    w.type_chars("pending");
    w.key(Key::Tab, Mods::NONE);
    assert!(w.rt.state.edit.is_none());
    w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("choice1")));
    w.key(Key::Tab, SHIFT);
    assert_eq!(w.active().text, "pending");
    w.key(Key::Escape, Mods::NONE);
    w.click("prop2");
    w.ctrl('a');
    w.type_chars("bad");
    w.key(Key::Enter, Mods::NONE);
    assert_eq!(w.active().text, "bad");
    assert!(w.rt.a11y_json().contains("Invalid number"));
    w.key(Key::Escape, Mods::NONE);
    w.click("prop2");
    assert_eq!(w.active().text, "12");
    w.ctrl('a');
    w.type_chars("14");
    w.key(Key::Enter, Mods::NONE);
    assert!(w.rt.state.edit.is_none());
    assert!(
        Form::build(&w.rt.state.m)
            .rows
            .iter()
            .any(|row| matches!(row,Row::Field(2,_, Control::Number(n)) if n.value == 14))
    );
    let id =
        w.rt.state
            .m
            .editor
            .session
            .circuit
            .components
            .iter()
            .find(|part| part.kind == Kind::Counter)
            .unwrap()
            .id;
    w.act(Action::Issue([id].into()));
    w.click("catalogueSearch");
    w.type_chars("r");
    w.ctrl('a');
    w.ctrl('c');
    assert_eq!(clipboard.text().unwrap().as_str(), "r");
    w.key(Key::Delete, Mods::NONE);
    w.key(Key::Backspace, Mods::NONE);
    w.ctrl('z');
    assert!(w.rt.state.m.editor.session.circuit.component(id).is_some());
    assert_eq!(w.rt.state.m.editor.session.selection.len(), 1);
    w.click("canvas");
    assert!(w.rt.state.edit.is_none() && w.rt.ime_area().is_none());
    w.act(Action::Issue([id].into()));
    let n = w.rt.state.m.editor.session.circuit.components.len();
    w.ctrl('x');
    assert_eq!(
        clipboard.text().unwrap().as_str(),
        slew_editor::editor::CLIPBOARD_MARKER
    );
    assert_eq!(w.rt.state.m.editor.session.circuit.components.len(), n - 1);
    w.ctrl('v');
    assert_eq!(w.rt.state.m.editor.session.circuit.components.len(), n);
    w.key(Key::Delete, Mods::NONE);
    assert_eq!(w.rt.state.m.editor.session.circuit.components.len(), n - 1);
    w.close();
}

#[test]
fn modals_absorb_blank_clicks_but_popups_dismiss_outside() {
    let mut w = TestWindow::new(0);
    for page in [Dialog::Settings, Dialog::ProjectOptions] {
        w.act(Action::Dialog(page));
        let ([x, y, ..], _) = w.rt.presented("dialog").unwrap();
        w.click_at(x + 12., y + 12.);
        assert_eq!(w.rt.state.panels.page, Some(page));
        w.click_at(10., 10.);
        assert_eq!(w.rt.state.panels.page, Some(page));
        assert!(w.rt.state.popup.is_none());
        w.click("dismiss");
        assert!(!w.rt.state.blocked());
    }
    w.click("settings");
    w.key(Key::Escape, Mods::NONE);
    assert!(!w.rt.state.blocked());
    w.click("menu1");
    assert!(w.rt.state.popup.is_some());
    w.click("canvas");
    assert!(w.rt.state.popup.is_none());
    w.close();
}

#[test]
fn modal_submit_escape_and_traversal() {
    let mut w = TestWindow::new(0);
    w.act(Action::About);
    w.dialog_shell(&[]);
    for key in [Mods::NONE, SHIFT] {
        w.key(Key::Tab, key);
        w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("dismiss")));
    }
    w.key(Key::Enter, Mods::NONE);
    assert!(!w.rt.state.blocked());
    w.act(Action::CustomRate);
    assert!(w.rt.a11y_json().contains("0 = Unlimited"));
    w.ctrl('a');
    w.type_chars("0");
    w.key(Key::Enter, Mods::NONE);
    assert!(w.rt.state.shell.modal.is_none() && w.rt.state.edit.is_none());
    assert!(w.rt.state.m.settings.tick_hz.is_unlimited());
    w.act(Action::CustomRate);
    let original = w.active().text.clone();
    assert_eq!(original, "0");
    w.ctrl('a');
    w.type_chars("32769");
    w.key(Key::Enter, Mods::NONE);
    assert!(w.rt.state.shell.modal.is_some());
    assert_eq!(w.active().text, "32769");
    w.key(Key::Escape, Mods::NONE);
    assert!(matches!(&w.rt.state.shell.modal, Some(Modal::Rate(t)) if t == &original));
    w.click("rate");
    w.ctrl('a');
    w.type_chars("64");
    w.key(Key::Enter, Mods::NONE);
    assert!(w.rt.state.shell.modal.is_none() && w.rt.state.edit.is_none());
    assert_eq!(w.rt.state.m.settings.tick_hz.get(), 64);
    w.act(Action::Dialog(Dialog::Generator));
    w.click("variable");
    w.type_chars("C");
    w.key(Key::Tab, Mods::NONE);
    w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("add")));
    w.key(Key::Tab, SHIFT);
    assert!(matches!(
        w.rt.state.edit,
        Some(Edit::Panel(Input::Variable(_)))
    ));
    w.click("dismiss");
    w.close();
}

#[test]
fn close_commits_an_active_inspector_edit_before_guarding_and_updating_title() {
    use slew_app::dialogs::HostDialog;
    let mut w = TestWindow::new(0);
    let title = w.rt.window_title().unwrap().to_owned();
    assert!(title.starts_with("Slew — ") && title.contains("counter.lrs"));
    w.click("prop0");
    w.ctrl('a');
    w.type_chars("In flight");
    assert!(!w.rt.state.doc.dirty);
    w.rt.update(|s, _| s.sync(Trigger::Close));
    w.frame(None);
    assert!(!w.rt.state.session.closed() && w.rt.state.doc.dirty);
    assert!(w.rt.state.edit.is_none());
    assert!(matches!(w.rt.state.panels.host, Some(HostDialog::Unsaved)));
    assert!(w.rt.window_title().unwrap().ends_with(" *"));
    w.click("cancel");
    w.click("prop0");
    assert_eq!(w.active().text, "In flight");
    w.key(Key::Escape, Mods::NONE);
    w.click("canvas");
    w.ctrl('z');
    assert!(!w.rt.state.doc.dirty);
    assert_eq!(w.rt.window_title(), Some(title.as_str()));
    w.close();
}

#[test]
fn numeric_steps_and_invalid_input_stay_in_local_history() {
    let mut w = TestWindow::new(0);
    w.click("prop2");
    w.key(Key::Up, Mods::NONE);
    w.key(Key::Up, SHIFT);
    assert_eq!(w.active().text, "23");
    w.key(Key::End, Mods::NONE);
    w.type_chars("x");
    w.key(Key::Enter, Mods::NONE);
    assert_eq!(w.active().text, "23x");
    w.ctrl('z');
    assert_eq!(w.active().text, "23");
    w.key(
        Key::Command('z'),
        Mods {
            shift: true,
            ..CTRL
        },
    );
    assert_eq!(w.active().text, "23x");
    w.key(Key::Escape, Mods::NONE);
    w.click("prop2");
    assert_eq!(w.active().text, "12");
    assert!(!w.rt.state.doc.dirty && !w.rt.state.m.editor.can_undo());
    w.close();
}

#[test]
fn plugin_text_captures_shortcuts_and_yields_to_other_controls() {
    use slew_app::{
        WorkspaceState,
        input::{KeyModifiers, key_event},
    };
    use slew_core::{Component, Point};
    use slew_editor::SimulationAction;
    use slew_plugin_api::interaction::{InputEvent, Key as GuestKey, SpecialKey};
    let mut w = TestWindow::with_state(State::new(None, None));
    w.until(|s| !s.session.loading() && !s.m.editor.simulation.view.awaiting_snapshot);
    w.act(Action::File(slew_editor::FileAction::LoadPlugin));
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../plugins/input/input.wasm")
        .canonicalize()
        .unwrap();
    w.rt.update(|s, _| s.answer(slew_app::dialogs::Response::Pick(path)));
    w.until(|s| !s.session.loading() && s.panels.host.is_none());
    let m: &mut WorkspaceState = &mut w.rt.state.m;
    let library = m.libraries.last_mut().unwrap();
    // Exercise the host's text binding using the bundled keyboard fixture.
    let binding = &mut library.interaction.keyboards[0];
    binding.keys.clear();
    binding.text = true;
    let id = m
        .editor
        .session
        .circuit
        .add_component(Component::from_plugin(
            library.manifest.components().remove(0),
            Point::ZERO,
        ));
    m.editor.set_tool(Tool::Poke);
    assert!(m.editor.focus_plugin_keyboard(id, &m.libraries));
    for text in ["H", "i", "界"] {
        assert!(m.text(text));
    }
    let mut expected: Vec<_> = "Hi界"
        .chars()
        .map(|c| InputEvent::Text {
            text: c.to_string(),
        })
        .collect();
    for (name, key) in [
        ("tab", SpecialKey::Tab),
        ("escape", SpecialKey::Escape),
        ("enter", SpecialKey::Enter),
        ("backspace", SpecialKey::Backspace),
        ("delete", SpecialKey::Delete),
        ("home", SpecialKey::Home),
        ("end", SpecialKey::End),
        ("up", SpecialKey::ArrowUp),
        ("down", SpecialKey::ArrowDown),
        ("left", SpecialKey::ArrowLeft),
        ("right", SpecialKey::ArrowRight),
    ] {
        assert!(m.key(
            key_event(name, KeyModifiers::default(), false, true, false).unwrap(),
            false
        ));
        expected.push(InputEvent::Special { key });
    }
    for (name, key) in [
        ("s", GuestKey::S),
        ("q", GuestKey::Q),
        ("c", GuestKey::C),
        ("l", GuestKey::L),
    ] {
        let mods = KeyModifiers {
            control: true,
            ..Default::default()
        };
        assert!(m.key(key_event(name, mods, false, true, false).unwrap(), false));
        expected.push(InputEvent::Ctrl { key });
    }
    let events = m
        .editor
        .simulation
        .actions
        .iter()
        .map(|action| match action {
            SimulationAction::PluginInput { event, .. } => event.clone(),
            _ => panic!("unexpected action"),
        })
        .collect::<Vec<_>>();
    assert_eq!(events, expected);
    assert!(m.file_actions.is_empty());
    w.ime(Ime::Commit("界".into()));
    assert_eq!(
        w.rt.state.m.editor.simulation.text_target(),
        Some(id),
        "after IME {:?}",
        w.rt.state.m.editor.simulation.view.plugin_errors
    );
    w.key(Key::Tab, Mods::NONE);
    assert_eq!(
        w.rt.state.m.editor.simulation.text_target(),
        Some(id),
        "after Tab {:?}",
        w.rt.state.m.editor.simulation.view.plugin_errors
    );
    w.key(Key::Escape, SHIFT);
    assert!(!w.rt.state.m.editor.simulation.typing());
    let m: &mut WorkspaceState = &mut w.rt.state.m;
    assert!(m.editor.focus_plugin_keyboard(id, &m.libraries));
    w.click("catalogueSearch");
    assert!(!w.rt.state.m.editor.simulation.typing());
    w.close();
}

#[test]
fn appearance_drag_previews_handles_and_undo_restores_default_artwork() {
    use slew_editor::appearance::Tool as Art;
    let mut w = TestWindow::new(0);
    w.act(Action::Mode(true));
    let before = w.rt.state.m.editor.session.circuit.appearance.clone();
    w.act(Action::Draw(Art::Rect));
    let (x, y) = w.rt.find("canvas").unwrap();
    w.rt.pointer_down(x, y);
    w.rt.pointer_move(x + 80., y + 60.);
    w.frame(None);
    assert!(w.rt.state.m.appearance.drawing(None).is_some());
    w.rt.pointer_up(x + 80., y + 60.);
    w.frame(None);
    let s = &w.rt.state;
    assert!(s.m.appearance.has_selected_shape());
    let scene = slew_render::SceneSink::new(1.25);
    scene.appearance(
        &s.m.editor,
        &s.m.appearance,
        &s.m.settings,
        &s.pointer.sample(s.view.camera, s.view.rect),
    );
    let ops = scene.take();
    assert!(
        ops.iter()
            .filter(|o| matches!(o, slew_editor::scene::DrawOp::Rect { .. }))
            .count()
            > 4
    );
    assert!(slew_render::cpu::render(&scene, s.view.rect, &ops).is_ok());
    w.ctrl('z');
    assert_eq!(w.rt.state.m.editor.session.circuit.appearance, before);
    w.close();
}

#[test]
fn analysis_fields_preserve_pending_edits_and_never_install_on_enter() {
    let mut w = TestWindow::new(0);
    let id = w.rt.state.m.active_circuit();
    let before = w.rt.state.m.project().clone();
    w.act(Action::Dialog(Dialog::Generator));
    w.click("expressions");
    w.click("expression");
    w.ctrl('a');
    w.type_chars("A & (");
    w.key(Key::Enter, Mods::NONE);
    assert!(w.rt.state.panels.generator.error.is_some());
    w.click("inputs");
    w.dialog_shell(&["cancel", "revert", "apply"]);
    w.click("cancel");
    w.click("dismiss");
    w.act(Action::Dialog(Dialog::Generator));
    assert_eq!(w.rt.state.panels.generator.draft, "A & (");
    w.click("expression");
    w.ctrl('a');
    w.type_chars("A | B");
    w.key(Key::Enter, Mods::NONE);
    assert_eq!(w.rt.state.panels.generator.applied, "A | B");
    w.click("source");
    w.click("newDraft");
    w.dialog_shell(&["cancel", "discardDraft"]);
    w.key(Key::Escape, Mods::NONE);
    w.click("dismiss");
    w.act(Action::Dialog(Dialog::Analysis(id)));
    w.dialog_shell(&["cancel", "discardDraft"]);
    w.click("cancel");
    assert_eq!(w.rt.state.panels.generator.applied, "A | B");
    assert_eq!(w.rt.state.m.project(), &before);
    w.click("dismiss");
    w.close();
}
