use super::*;
use crate::WorkspaceState;
use slew_core::{Component, Kind, Point as Grid};
use slew_editor::{SimulationAction, Vec2F, editor::Tool};
use slew_plugin_api::{
    Evaluation, Event, Signal,
    interaction::{InputEvent, Key},
};

fn down(k: &str) -> KeyEvent {
    key_event(k, KeyModifiers::default(), false, true, false).unwrap()
}

#[test]
fn portable_keys_include_navigation_function_and_punctuation() {
    for i in 1..=35 {
        let f = format!("f{i}");
        assert_eq!(
            chord(&f, KeyModifiers::default(), false)
                .unwrap()
                .to_string(),
            f
        );
    }
    assert!(chord("f36", KeyModifiers::default(), false).is_none());
    for (native, name) in [
        ("up", "Up"),
        ("down", "Down"),
        ("left", "Left"),
        ("right", "Right"),
        (" ", "Space"),
        ("space", "Space"),
        ("return", "Enter"),
        ("enter", "Enter"),
        ("escape", "Escape"),
        ("tab", "Tab"),
        ("iso_left_tab", "Tab"),
        ("+", "Plus"),
        ("=", "Equals"),
        ("-", "Minus"),
        ("/", "Slash"),
        ("!", "Exclamationmark"),
        ("[", "OpenBracket"),
        (".", "Period"),
        (",", "Comma"),
        (";", "Semicolon"),
        ("'", "Quote"),
        ("?", "Questionmark"),
        ("\\", "Backslash"),
    ] {
        assert_eq!(down(native).key.name(), name);
    }
    let mut stroke = KeyModifiers {
        control: true,
        ..Default::default()
    };
    assert_eq!(chord("s", stroke, true).unwrap().to_string(), "ctrl+s");
    assert_eq!(chord("s", stroke, false).unwrap().to_string(), "primary+s");
    stroke.platform = true;
    assert!(chord("s", stroke, false).is_none());
    assert_eq!(
        chord("s", stroke, true).unwrap().to_string(),
        "primary+ctrl+s"
    );
    stroke.control = false;
    assert_eq!(chord("s", stroke, true).unwrap().to_string(), "primary+s");
    stroke.shift = true;
    stroke.alt = true;
    assert_eq!(
        chord("s", stroke, true).unwrap().to_string(),
        "primary+shift+alt+s"
    );
}

#[test]
fn wasm_held_keys_and_release_all_follow_focus_and_ignore_repeats() {
    let plugin =
        slew_plugin::Plugin::load(include_bytes!("../../../../plugins/input/input.wasm")).unwrap();
    let mut m = WorkspaceState::default();
    let c = plugin.manifest().components().remove(0);
    let id = m
        .editor
        .session
        .circuit
        .add_component(Component::from_plugin(c.clone(), Grid::ZERO));
    m.libraries.push(plugin.library());
    m.editor.set_tool(Tool::Poke);
    assert!(m.editor.focus_plugin_keyboard(id, &m.libraries));
    assert!(m.key(down("up"), false));
    assert!(m.key(
        KeyEvent {
            repeat: true,
            ..down("up")
        },
        false
    ));
    assert!(m.key(down("up"), false));
    assert!(m.key(down("left"), false));
    let up = KeyModifiers {
        control: true,
        ..Default::default()
    };
    assert!(m.key(key_event("up", up, false, false, false).unwrap(), false));
    assert!(m.key(down("escape"), false));
    m.blur();
    let events = &m.editor.simulation.actions;
    assert_eq!(events.len(), 4);
    let mut instance = plugin.instantiate(&c).unwrap();
    let mut request = Evaluation {
        tool: c.tool.id.clone(),
        properties: c.properties.clone(),
        event: Event::Reset,
        state: Vec::new(),
        inputs: c
            .tool
            .ports
            .iter()
            .map(|p| Signal {
                width: p.width,
                value: 0,
                unknown: 0,
                error: 0,
            })
            .collect(),
    };
    request.state = instance.evaluate(&c, request.clone()).unwrap().state;
    for (action, expected) in events.iter().zip([(1, 1), (5, 2), (4, 3), (0, 0)]) {
        let SimulationAction::PluginInput { target, event } = action else {
            panic!("unexpected action")
        };
        assert_eq!(target.id, id);
        request.event = Event::Action {
            id: target.binding.action.clone(),
            argument: event.argument(),
        };
        let result = instance.evaluate(&c, request.clone()).unwrap();
        assert_eq!((result.outputs[3].value, result.outputs[8].value), expected);
        request.state = result.state;
    }
    for release in ["tab", "blur", "fault"] {
        assert!(m.editor.focus_plugin_keyboard(id, &m.libraries));
        m.key(down("a"), false);
        match release {
            "tab" => assert!(m.key(down("tab"), false)),
            "blur" => m.blur(),
            _ => {
                m.editor
                    .simulation
                    .view
                    .plugin_errors
                    .insert(id, "fault".into());
                m.refresh_focus();
            }
        }
        let actions = &m.editor.simulation.actions;
        assert!(matches!(
            &actions[actions.len() - 2..],
            [
                SimulationAction::PluginInput {
                    event: InputEvent::Key {
                        key: Key::A,
                        pressed: true
                    },
                    ..
                },
                SimulationAction::PluginInput {
                    event: InputEvent::ReleaseAll {},
                    ..
                }
            ]
        ));
        assert!(!m.editor.simulation.typing());
    }
}

#[test]
fn terminal_commits_characters_and_control_keys_without_selecting_tools() {
    let mut m = WorkspaceState::default();
    let id = m
        .editor
        .session
        .circuit
        .add_component(Component::new(Kind::Keyboard, Grid::ZERO));
    m.editor.set_tool(Tool::Poke);
    m.editor.simulation.keyboard_focus = Some(id);
    assert!(!m.key(down("w"), false));
    assert_eq!(m.editor.tool, Tool::Poke);
    assert!(m.text("w中🎵"));
    assert!(m.key(down("enter"), false));
    assert!(m.key(down("backspace"), false));
    m.key(down("tab"), false);
    assert!(!m.text("outside"));
    let expected: Vec<_> = "w中🎵\n\u{8}"
        .chars()
        .map(|c| SimulationAction::TypeCharacter {
            id,
            value: c as u32 as u16,
        })
        .collect();
    assert_eq!(m.editor.simulation.actions, expected);
}

#[test]
fn drag_preview_commits_one_route_and_undo_redo_share_history() {
    let mut m = WorkspaceState::default();
    let mut p = Pointer::default();
    let mut camera = Camera::default();
    let rect = RectF::from_min_size(PointF::new(10., 10.), Vec2F::splat(500.));
    let start = PointF::new(54., 54.);
    let end = PointF::new(104., 84.);
    let left = PointerButton::Left;
    assert!(m.key(down("w"), false));
    m.interact(&p.press(left, start, camera, rect));
    let sample = p.motion(end, &mut camera, rect);
    assert_eq!(sample.drag_origin, Some(start));
    m.interact(&sample);
    assert!(m.editor.preview_wire(&sample).is_some());
    assert!(m.editor.session.circuit.wires.is_empty());
    m.interact(&p.release(left, 1, end, &mut camera, rect).unwrap());
    assert_eq!(m.editor.session.circuit.wires.len(), 2);
    let mut undo = KeyModifiers {
        control: true,
        ..Default::default()
    };
    assert!(m.key(key_event("z", undo, false, true, false).unwrap(), false));
    assert!(m.editor.session.circuit.wires.is_empty());
    undo.shift = true;
    assert!(m.key(key_event("z", undo, false, true, false).unwrap(), false));
    assert_eq!(m.editor.session.circuit.wires.len(), 2);
    let pan = PointerButton::Middle;
    let world = camera.world(rect.min, start);
    m.interact(&p.press(pan, start, camera, rect));
    m.interact(&p.release(pan, 1, end, &mut camera, rect).unwrap());
    assert_eq!(camera.world(rect.min, end), world);
    camera.scroll(ZoomEvent::Pinch(1.25), end - rect.min, false);
    assert_eq!(camera.world(rect.min, end), world);
}

#[test]
fn secondary_click_requires_a_matching_press_without_drag_or_pan() {
    let mut camera = Camera::default();
    let rect = RectF::from_min_size(PointF::new(0., 0.), Vec2F::splat(500.));
    let right = PointerButton::Right;
    let at = PointF::new(12., 16.);
    let mut p = Pointer::default();
    assert!(p.release(right, 1, at, &mut camera, rect).is_none());
    for (space, drag, expected) in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        p.space = space;
        p.press(right, at, camera, rect);
        if drag {
            p.motion(PointF::new(20., 20.), &mut camera, rect);
        }
        assert_eq!(
            p.release(right, 1, at, &mut camera, rect)
                .unwrap()
                .secondary_clicked,
            expected
        );
    }
}

#[test]
fn hover_resolves_circuit_artwork_and_pan_cursors() {
    use slew_editor::editor::HoverIndex;
    let mut m = WorkspaceState::default();
    let mut index = HoverIndex::default();
    let mut sample = CanvasInput {
        hovered: true,
        pointer: Some(PointF::new(40., 50.)),
        ..Default::default()
    };
    m.editor.set_tool(Tool::Wire);
    assert_eq!(
        HoverState::at::<false>(&m, &mut index, &sample).cursor,
        Some(CursorKind::Crosshair)
    );
    m.appearance
        .set_tool(&mut m.editor, slew_editor::appearance::Tool::Text);
    let hover = HoverState::at::<true>(&m, &mut index, &sample);
    assert_eq!(hover.cursor, Some(CursorKind::IBeam));
    sample.panning = true;
    assert_eq!(
        hover.cursor_for(&sample, false, None),
        Some(CursorKind::OpenHand)
    );
    assert_eq!(
        hover.cursor_for(&sample, true, None),
        Some(CursorKind::Grab)
    );
    sample.hovered = false;
    assert!(
        HoverState::at::<true>(&m, &mut index, &sample)
            .cursor
            .is_none()
    );
}

#[test]
fn space_pan_and_reset_require_focus_and_yield_to_terminal_input() {
    let mut m = WorkspaceState::default();
    let mut p = Pointer::default();
    let space = down("space");
    assert_eq!(p.key::<false>(&m, space, false), KeyAction::Ignore);
    assert_eq!(p.key::<true>(&m, space, true), KeyAction::Ignore);
    assert_eq!(p.key::<false>(&m, space, true), KeyAction::Pan);
    assert!(p.space);
    p.key::<false>(
        &m,
        KeyEvent {
            pressed: false,
            ..space
        },
        true,
    );
    assert!(!p.space);
    let primary = KeyModifiers {
        control: true,
        ..Default::default()
    };
    let reset = key_event("0", primary, false, true, false).unwrap();
    assert_eq!(p.key::<false>(&m, reset, true), KeyAction::ResetCamera);
    let id = m
        .editor
        .session
        .circuit
        .add_component(Component::new(Kind::Keyboard, Grid::ZERO));
    m.editor.simulation.keyboard_focus = Some(id);
    assert_eq!(p.key::<false>(&m, reset, true), KeyAction::Dispatch);
    assert_eq!(p.key::<false>(&m, space, true), KeyAction::Dispatch);
    assert_eq!(
        p.key::<false>(
            &m,
            key_event("v", primary, false, true, false).unwrap(),
            true
        ),
        KeyAction::Paste
    );
    let mut ime = Composition::default();
    assert!(ime.replace(None, "中", None));
    assert!(!ime.handles_key_down(&m, "enter", primary, false));
}

#[test]
fn modal_text_popup_ime_and_plugin_keyboard_gate_global_shortcuts() {
    use slew_core::Point;
    use slew_editor::{
        FileAction,
        workspace::shortcuts::{Event, Focus},
    };
    let mut m = WorkspaceState::default();
    let down = key_event(
        "s",
        KeyModifiers {
            control: true,
            ..Default::default()
        },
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
    assert!(m.editor.focus_plugin_keyboard(id, &m.libraries));
    m.key(down, false);
    assert!(m.file_actions.is_empty());
    m.editor.simulation.release_keyboard();
    assert!(m.key(down, false));
    assert_eq!(m.file_actions, [FileAction::Save])
}
