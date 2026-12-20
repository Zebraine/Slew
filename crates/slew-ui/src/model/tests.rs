use super::*;
use crate::input;
use slew_editor::{
    FileAction,
    workspace::shortcuts::{Event, Focus},
};
#[test]
fn modal_text_popup_ime_and_plugin_keyboard_gate_global_shortcuts() {
    use slew_core::{Component, Point};
    use slew_editor::editor::Tool;
    let mut m = CanvasModel::default();
    let down = input::key_event(
        &gpui::Keystroke::parse("ctrl-s").unwrap(),
        false,
        true,
        false,
    )
    .unwrap();
    let active = Focus {
        window_focused: true,
        canvas_focused: true,
        ..Default::default()
    };
    let shortcuts = m.settings.shortcuts;
    for focus in [
        Focus {
            modal: true,
            ..active
        },
        Focus {
            text_edit: true,
            ..active
        },
        Focus {
            popup: true,
            ..active
        },
    ] {
        let mut events = vec![down];
        m.commands()
            .dispatch(focus, &shortcuts, &mut events, |k| Event::Key(*k));
        assert_eq!(events.len(), 1)
    }
    let mut events = vec![Event::Key(down), Event::Ime];
    m.commands()
        .dispatch(active, &shortcuts, &mut events, |k| *k);
    assert_eq!(events.len(), 2);
    m.set_blocked(true);
    assert!(!m.key(down, false));
    m.set_blocked(false);
    let plugin =
        slew_plugin::Plugin::load(include_bytes!("../../../../plugins/input/input.wasm")).unwrap();
    let id = m
        .editor
        .session
        .circuit
        .add_component(Component::from_plugin(
            plugin.manifest().components().remove(0),
            Point::ZERO,
        ));
    m.libraries.push(plugin.library());
    m.editor.set_tool(Tool::Poke);
    assert!(m.state.editor.focus_plugin_keyboard(id, &m.state.libraries));
    m.key(down, false);
    assert!(m.file_actions.is_empty());
    m.editor.simulation.release_keyboard();
    assert!(m.key(down, false));
    assert_eq!(m.file_actions, [FileAction::Save])
}
