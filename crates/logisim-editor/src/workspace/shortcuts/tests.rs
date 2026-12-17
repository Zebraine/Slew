use super::*;
use crate::{KeyId, Modifiers};
use logisim_core::Point;

fn primary(key: &'static str, shift: bool) -> Event<'static> {
    Event::Key(KeyEvent {
        key: KeyId::Named(key),
        modifiers: Modifiers {
            command: true,
            shift,
            ..Default::default()
        },
        pressed: true,
        repeat: false,
    })
}

fn focused() -> Focus {
    Focus {
        window_focused: true,
        canvas_focused: true,
        ..Default::default()
    }
}
fn dispatch(commands: &mut Commands, focus: Focus, events: &mut Vec<Event<'static>>) {
    commands.dispatch(focus, &Shortcuts::default(), events, |event| *event);
}

#[test]
fn text_modal_ime_and_unfocused_windows_leave_the_whole_batch_untouched() {
    let active = focused();
    let mut commands = Commands {
        editor: &mut Editor::default(),
        appearance: &mut AppearanceEditor::default(),
        file_actions: &mut vec![],
        name_dialog: &mut None,
    };
    for focus in [
        Focus {
            disabled: true,
            ..active
        },
        Focus {
            modal: true,
            ..active
        },
        Focus {
            popup: true,
            ..active
        },
        Focus {
            text_edit: true,
            ..active
        },
        Focus {
            window_focused: false,
            ..active
        },
    ] {
        let mut events = vec![primary("S", false), primary("T", false), Event::Copy];
        dispatch(&mut commands, focus, &mut events);
        assert_eq!(events.len(), 3);
    }
    let mut ime = vec![primary("S", false), Event::Ime, primary("T", false)];
    dispatch(&mut commands, active, &mut ime);
    assert_eq!(ime.len(), 3);
    assert!(commands.file_actions.is_empty());
    assert!(commands.editor.simulation.actions.is_empty());
}

#[test]
fn inactive_canvas_and_terminal_preserve_typing_but_allow_their_global_commands() {
    let mut commands = Commands {
        editor: &mut Editor::default(),
        appearance: &mut AppearanceEditor::default(),
        file_actions: &mut vec![],
        name_dialog: &mut None,
    };
    commands.editor.place(Point::ZERO);
    let mut events = vec![primary("S", false), Event::Copy, primary("V", false)];
    dispatch(
        &mut commands,
        Focus {
            canvas_focused: false,
            canvas_hovered: true,
            wants_keyboard: true,
            ..focused()
        },
        &mut events,
    );
    assert_eq!(*commands.file_actions, [FileAction::Save]);
    assert_eq!(events.len(), 2);
    assert!(!commands.editor.can_paste());
    commands.editor.simulation.keyboard_focus = Some(1);
    commands.editor.simulation.view.has_clocks = true;
    events.extend([primary("S", false), primary("T", false)]);
    dispatch(&mut commands, focused(), &mut events);
    assert_eq!(events.len(), 3);
    assert_eq!(commands.editor.simulation.actions, [SimulationAction::Tick]);
    assert_eq!(*commands.file_actions, [FileAction::Save]);
}

#[test]
fn ordered_batch_rechecks_scope_and_stops_when_a_dialog_opens() {
    let mut commands = Commands {
        editor: &mut Editor::default(),
        appearance: &mut AppearanceEditor::default(),
        file_actions: &mut vec![],
        name_dialog: &mut None,
    };
    commands.editor.place(Point::new(100, 100));
    let art_count = AppearanceEditor::current(commands.editor).shapes.len();
    let mut events = vec![
        Event::Copy,
        primary("C", false),
        primary("V", false),
        Event::Paste(CLIPBOARD_MARKER),
        primary("E", true),
        primary("A", false),
        Event::Copy,
        Event::Paste("appearance"),
        primary("V", false),
        primary("N", true),
        primary("S", false),
        Event::Other,
    ];
    dispatch(&mut commands, focused(), &mut events);
    assert_eq!(commands.editor.session.circuit.components.len(), 2);
    assert_eq!(
        AppearanceEditor::current(commands.editor).shapes.len(),
        art_count * 2
    );
    assert!(commands.name_dialog.is_some());
    assert!(commands.file_actions.is_empty());
    assert!(matches!(events.as_slice(), [Event::Key(_), Event::Other]));
}

#[test]
fn unrelated_text_paste_is_left_for_other_consumers_on_the_circuit() {
    let mut commands = Commands {
        editor: &mut Editor::default(),
        appearance: &mut AppearanceEditor::default(),
        file_actions: &mut vec![],
        name_dialog: &mut None,
    };
    commands.editor.place(Point::ZERO);
    let mut events = vec![
        Event::Copy,
        Event::Paste("external text"),
        Event::Paste(CLIPBOARD_MARKER),
        Event::Paste(CLIPBOARD_MARKER),
    ];
    dispatch(&mut commands, focused(), &mut events);
    assert!(matches!(events.as_slice(), [Event::Paste("external text")]));
    assert_eq!(commands.editor.session.circuit.components.len(), 2);
}
