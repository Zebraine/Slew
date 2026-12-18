use super::*;
use crate::input::Modifiers;
use logisim_core::{Component, Point};

fn keyboard_fixture() -> (EditSession, Id, [Library; 1]) {
    let manifest = api::Manifest {
        execution: Default::default(),
        abi: 4,
        id: "keys".into(),
        version: "1".into(),
        name: "Keyboard".into(),
        tools: vec![api::Tool {
            id: "pad".into(),
            name: "Pad".into(),
            bounds: [[0, 0], [20, 20]],
            ports: vec![],
            graphics: vec![],
            properties: vec![],
            actions: vec![api::Action {
                id: "input".into(),
                label: "Input".into(),
                argument: Some("Event".into()),
            }],
        }],
    };
    let mut session = EditSession::default();
    let id = session.circuit.add_component(Component::from_plugin(
        manifest.components().remove(0),
        Point::ZERO,
    ));
    let mut library = Library::from(manifest);
    library.interaction.keyboards.push(Keyboard {
        tool: "pad".into(),
        action: "input".into(),
        keys: Key::ALL.to_vec(),
        text: false,
    });
    let libraries = [library];

    (session, id, libraries)
}

#[test]
fn plugin_focus_blocks_workspace_commands_until_released() {
    use crate::{
        Editor, FileAction,
        appearance::AppearanceEditor,
        shortcuts::Shortcuts,
        workspace::shortcuts::{Commands, Event, Focus as WindowFocus},
    };
    let (session, id, libraries) = keyboard_fixture();
    let mut e: Editor = Editor::default();
    e.session = session;
    assert!(e.focus_plugin_keyboard(id, &libraries));
    let mut commands = Commands {
        editor: &mut e,
        appearance: &mut AppearanceEditor::default(),
        file_actions: &mut vec![],
        name_dialog: &mut None,
    };
    let focus = WindowFocus {
        window_focused: true,
        canvas_focused: true,
        ..Default::default()
    };
    let mut events = vec![KeyEvent {
        key: KeyId::Named("S"),
        pressed: true,
        repeat: false,
        modifiers: Modifiers {
            command: true,
            ..Default::default()
        },
    }];
    commands.dispatch(focus, &Shortcuts::default(), &mut events, |event| {
        Event::Key(*event)
    });
    assert_eq!(events.len(), 1);
    assert!(commands.file_actions.is_empty());
    commands.editor.canvas_focus(false, true, &libraries);
    assert!(matches!(
        commands.editor.simulation.actions.as_slice(),
        [SimulationAction::PluginInput {
            event: InputEvent::ReleaseAll {},
            ..
        }]
    ));
    commands.dispatch(focus, &Shortcuts::default(), &mut events, |event| {
        Event::Key(*event)
    });
    assert!(events.is_empty());
    assert_eq!(*commands.file_actions, [FileAction::Save]);
}

#[test]
fn text_capture_chunks_commits_and_keeps_transitions_distinct() {
    use crate::{Editor, workspace::shortcuts::Event};
    let (session, id, mut libraries) = keyboard_fixture();
    let binding = &mut libraries[0].interaction.keyboards[0];
    binding.text = true;
    binding.keys = vec![Key::ArrowLeft];
    let mut editor: Editor = Editor::default();
    editor.session = session;
    assert!(editor.focus_plugin_keyboard(id, &libraries));
    let sim = &mut editor.simulation;
    assert_eq!(sim.text_target(), Some(id));
    assert!(!sim.keyboard_event(Event::Text("")));
    assert!(!sim.keyboard_event(Event::Text("a\0b")));
    let prefix = "x".repeat(255);
    assert!(sim.keyboard_event(Event::Text(&format!("{prefix}🌊\r\n\t\u{8}z"))));
    let mut key = KeyEvent {
        key: KeyId::Named("Left"),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::default(),
    };
    assert!(sim.keyboard_event(Event::Key(key)));
    key.repeat = true;
    assert!(sim.keyboard_event(Event::Key(key)));
    key.pressed = false;
    assert!(sim.keyboard_event(Event::Key(key)));
    key.pressed = true;
    key.key = KeyId::Named("Escape");
    assert!(sim.keyboard_event(Event::Key(key)));
    key.key = KeyId::Named("Tab");
    assert!(sim.keyboard_event(Event::Key(key)));
    key.key = KeyId::Named("S");
    key.modifiers.ctrl = true;
    assert!(sim.keyboard_event(Event::Key(key)));
    key.modifiers.alt = true;
    assert!(!sim.keyboard_event(Event::Key(key)));
    assert_eq!(sim.text_target(), Some(id));
    key.key = KeyId::Named("Escape");
    key.modifiers = Modifiers {
        shift: true,
        ..Default::default()
    };
    assert!(sim.keyboard_event(Event::Key(key)));
    assert!(!sim.typing());
    let events: Vec<_> = sim
        .actions
        .drain(..)
        .map(|a| {
            let SimulationAction::PluginInput { target, event } = a else {
                panic!()
            };
            event.validate_for(&target.binding).unwrap();
            event
        })
        .collect();
    assert_eq!(
        events,
        [
            InputEvent::Text { text: prefix },
            InputEvent::Text {
                text: "🌊z".into()
            },
            InputEvent::Key {
                key: Key::ArrowLeft,
                pressed: true
            },
            InputEvent::Key {
                key: Key::ArrowLeft,
                pressed: false
            },
            InputEvent::Special {
                key: SpecialKey::Escape
            },
            InputEvent::Special {
                key: SpecialKey::Tab
            },
            InputEvent::Ctrl { key: Key::S },
            InputEvent::ReleaseAll {},
        ]
    );
}

#[test]
fn captured_keys_preserve_order_and_release_even_when_modifiers_change() {
    let (session, id, libraries) = keyboard_fixture();
    let mut view = SimulationView::default();
    let mut focus = Focus::capture(&session, &view, id, &libraries).unwrap();
    let mut actions = Vec::new();
    let down = KeyEvent {
        key: KeyId::Named("Left"),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::default(),
    };
    let ctrl = Modifiers {
        ctrl: true,
        ..Default::default()
    };
    assert_eq!(
        focus.handle(
            KeyEvent {
                modifiers: ctrl,
                ..down
            },
            &mut actions
        ),
        KeyResponse::Pass
    );
    assert_eq!(focus.handle(down, &mut actions), KeyResponse::Consumed);
    focus.handle(
        KeyEvent {
            repeat: true,
            ..down
        },
        &mut actions,
    );
    focus.handle(
        KeyEvent {
            pressed: false,
            modifiers: ctrl,
            ..down
        },
        &mut actions,
    );
    assert_eq!(
        focus.handle(
            KeyEvent {
                key: KeyId::Named("Tab"),
                ..down
            },
            &mut actions
        ),
        KeyResponse::Release
    );
    assert!(focus.is_current(&session, &view, &libraries));
    view.plugin_errors.insert(id, "unavailable".into());
    assert!(!focus.is_current(&session, &view, &libraries));
    actions.push(focus.release());
    let events: Vec<_> = actions
        .into_iter()
        .map(|action| {
            let SimulationAction::PluginInput { target, event } = action else {
                panic!("unexpected action")
            };
            assert_eq!(target.id, id);
            event
        })
        .collect();
    assert_eq!(
        events,
        [
            InputEvent::Key {
                key: Key::ArrowLeft,
                pressed: true
            },
            InputEvent::Key {
                key: Key::ArrowLeft,
                pressed: false
            },
            InputEvent::ReleaseAll {},
        ]
    );
}
