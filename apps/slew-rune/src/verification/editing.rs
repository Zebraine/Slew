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
    assert!(matches!(w.rt.state.edit, Some(Edit::Text(1, ..))));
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
fn modal_submit_escape_and_traversal() {
    let mut w = TestWindow::new(0);
    w.act(Action::CustomRate);
    let original = w.active().text.clone();
    w.ctrl('a');
    w.type_chars("0");
    w.key(Key::Enter, Mods::NONE);
    assert!(w.rt.state.shell.modal.is_some());
    assert_eq!(w.active().text, "0");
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
    w.key(Key::Tab, Mods::NONE);
    w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("add")));
    w.key(Key::Tab, SHIFT);
    assert!(matches!(
        w.rt.state.edit,
        Some(Edit::Panel(Input::Variable(_)))
    ));
    w.click("closePage");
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
