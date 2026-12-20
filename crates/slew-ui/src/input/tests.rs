use super::*;
use crate::{CanvasModel, GpuiCanvasSink, export};
use slew_core::{Component, Kind, Point as Grid};
use slew_editor::{SimulationAction, Vec2F, appearance, editor::Tool, scene::DrawOp};
use slew_plugin_api::{
    Evaluation, Event, Signal,
    interaction::{InputEvent, Key},
};

fn key(s: &str) -> Keystroke {
    Keystroke {
        key: s.into(),
        key_char: None,
        modifiers: Default::default(),
    }
}

fn down(k: &str) -> KeyEvent {
    key_event(&key(k), false, true, false).unwrap()
}

#[test]
fn portable_keys_include_navigation_function_and_punctuation() {
    for i in 1..=35 {
        let f = format!("f{i}");
        assert_eq!(chord(&key(&f), false).unwrap().to_string(), f);
    }
    assert!(chord(&key("f36"), false).is_none());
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
    let mut stroke = key("s");
    stroke.modifiers.control = true;
    assert_eq!(chord(&stroke, true).unwrap().to_string(), "ctrl+s");
    assert_eq!(chord(&stroke, false).unwrap().to_string(), "primary+s");
    stroke.modifiers.platform = true;
    assert!(chord(&stroke, false).is_none());
    assert_eq!(chord(&stroke, true).unwrap().to_string(), "primary+ctrl+s");
    stroke.modifiers.control = false;
    assert_eq!(chord(&stroke, true).unwrap().to_string(), "primary+s");
    stroke.modifiers.shift = true;
    stroke.modifiers.alt = true;
    assert_eq!(
        chord(&stroke, true).unwrap().to_string(),
        "primary+shift+alt+s"
    );
}

#[test]
fn text_keyboard_receives_ime_keys_and_shortcuts_through_workspace() {
    use crate::GpuiWorkspace;
    use gpui::{AppContext, TestAppContext, VisualTestContext, px, size};
    use slew_plugin_api::interaction::SpecialKey;

    let mut app = TestAppContext::single();
    let window = app.open_window(size(px(900.), px(600.)), |w, cx| {
        let model = cx.new(|_| CanvasModel::default());
        GpuiWorkspace::new(model, w, cx)
    });
    let mut ui = VisualTestContext::from_window(window.into(), &app);
    let id = window
        .update(&mut ui, |ws, w, cx| {
            ws.focus_canvas(w, cx);
            ws.model.update(cx, |m, cx| {
                let plugin = slew_plugin::Plugin::load(include_bytes!(
                    "../../../../plugins/input/input.wasm"
                ))
                .unwrap();
                let mut library = plugin.library();
                let binding = &mut library.interaction.keyboards[0];
                binding.keys.clear();
                binding.text = true;
                m.libraries.push(library);
                let id = m
                    .editor
                    .session
                    .circuit
                    .add_component(Component::from_plugin(
                        plugin.manifest().components().remove(0),
                        Grid::ZERO,
                    ));
                m.editor.set_tool(Tool::Poke);
                assert!(m.state.editor.focus_plugin_keyboard(id, &m.state.libraries));
                cx.notify();
                id
            })
        })
        .unwrap();
    ui.run_until_parked();
    ui.simulate_input("Hi界");
    ui.simulate_keystrokes(
        "tab escape enter backspace delete home end up down left right ctrl-s ctrl-q ctrl-c ctrl-l",
    );
    ui.run_until_parked();
    window
        .update(&mut ui, |ws, _, cx| {
            let m = ws.model.read(cx);
            assert_eq!(m.editor.simulation.text_target(), Some(id));
            assert!(m.file_actions.is_empty());
            assert_eq!(m.editor.tool, Tool::Poke);
            let mut expected: Vec<_> = "Hi界"
                .chars()
                .map(|ch| InputEvent::Text {
                    text: ch.to_string(),
                })
                .collect();
            expected.extend(
                [
                    SpecialKey::Tab,
                    SpecialKey::Escape,
                    SpecialKey::Enter,
                    SpecialKey::Backspace,
                    SpecialKey::Delete,
                    SpecialKey::Home,
                    SpecialKey::End,
                    SpecialKey::ArrowUp,
                    SpecialKey::ArrowDown,
                    SpecialKey::ArrowLeft,
                    SpecialKey::ArrowRight,
                ]
                .map(|key| InputEvent::Special { key }),
            );
            expected.extend([Key::S, Key::Q, Key::C, Key::L].map(|key| InputEvent::Ctrl { key }));
            let events: Vec<_> = m
                .editor
                .simulation
                .actions
                .iter()
                .map(|a| {
                    let SimulationAction::PluginInput { event, .. } = a else {
                        panic!()
                    };
                    event.clone()
                })
                .collect();
            assert_eq!(events, expected);
        })
        .unwrap();
    ui.simulate_keystrokes("shift-escape");
    window
        .update(&mut ui, |ws, _, cx| {
            ws.model.update(cx, |m, cx| {
                assert!(!m.editor.simulation.typing());
                assert!(m.state.editor.focus_plugin_keyboard(id, &m.state.libraries));
                m.interact(&CanvasInput {
                    clicked: true,
                    pointer: Some(PointF::new(500., 500.)),
                    ..Default::default()
                });
                assert!(!m.editor.simulation.typing());
                assert!(m.state.editor.focus_plugin_keyboard(id, &m.state.libraries));
                cx.notify();
            })
        })
        .unwrap();
    ui.run_until_parked();
    ui.simulate_click(gpui::point(px(4.), px(200.)), gpui::Modifiers::none());
    window
        .update(&mut ui, |ws, _, cx| {
            let sim = &ws.model.read(cx).editor.simulation;
            assert!(!sim.typing());
            assert_eq!(
                sim.actions
                    .iter()
                    .filter(|a| matches!(
                        a,
                        SimulationAction::PluginInput {
                            event: InputEvent::ReleaseAll {},
                            ..
                        }
                    ))
                    .count(),
                3
            );
        })
        .unwrap();
}

#[test]
fn wasm_held_keys_and_release_all_follow_focus_and_ignore_repeats() {
    let plugin =
        slew_plugin::Plugin::load(include_bytes!("../../../../plugins/input/input.wasm")).unwrap();
    let mut m = CanvasModel::default();
    let c = plugin.manifest().components().remove(0);
    let id = m
        .editor
        .session
        .circuit
        .add_component(Component::from_plugin(c.clone(), Grid::ZERO));
    m.libraries.push(plugin.library());
    m.editor.set_tool(Tool::Poke);
    assert!(m.state.editor.focus_plugin_keyboard(id, &m.state.libraries));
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
    let mut up = key("up");
    up.modifiers.control = true;
    assert!(m.key(key_event(&up, false, false, false).unwrap(), false));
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
        assert!(m.state.editor.focus_plugin_keyboard(id, &m.state.libraries));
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
    let mut m = CanvasModel::default();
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
    let mut m = CanvasModel::default();
    let mut p = Pointer::default();
    let mut camera = Camera::default();
    let rect = RectF::from_min_size(PointF::new(10., 10.), Vec2F::splat(500.));
    let start = PointF::new(54., 54.);
    let end = PointF::new(104., 84.);
    let left = MouseButton::Left;
    assert!(m.key(down("w"), false));
    m.interact(&p.press(left, start, camera, rect));
    let sample = p.motion(end, &mut camera, rect);
    assert_eq!(sample.drag_origin, Some(start));
    m.interact(&sample);
    assert!(m.editor.preview_wire(&sample).is_some());
    assert!(m.editor.session.circuit.wires.is_empty());
    m.interact(&p.release(left, 1, end, &mut camera, rect).unwrap());
    assert_eq!(m.editor.session.circuit.wires.len(), 2);
    let mut undo = key("z");
    undo.modifiers.control = true;
    assert!(m.key(key_event(&undo, false, true, false).unwrap(), false));
    assert!(m.editor.session.circuit.wires.is_empty());
    undo.modifiers.shift = true;
    assert!(m.key(key_event(&undo, false, true, false).unwrap(), false));
    assert_eq!(m.editor.session.circuit.wires.len(), 2);
    let pan = MouseButton::Middle;
    let world = camera.world(rect.min, start);
    m.interact(&p.press(pan, start, camera, rect));
    m.interact(&p.release(pan, 1, end, &mut camera, rect).unwrap());
    assert_eq!(camera.world(rect.min, end), world);
    camera.scroll(ZoomEvent::Pinch(1.25), end - rect.min, false);
    assert_eq!(camera.world(rect.min, end), world);
}

#[test]
fn appearance_drag_and_undo_emit_the_editor_preview_and_handles() {
    let mut m = CanvasModel::default();
    m.editor.session.context.appearance_mode = true;
    m.state
        .appearance
        .set_tool(&mut m.state.editor, appearance::Tool::Rect);
    let mut pointer = Pointer::default();
    let mut camera = Camera::default();
    let rect = RectF::from_min_size(PointF::new(2., 2.), Vec2F::splat(240.));
    let first = PointF::new(46., 46.);
    let last = PointF::new(126., 106.);
    let button = MouseButton::Left;
    let sink = GpuiCanvasSink::new(1.25);
    m.interact(&pointer.press(button, first, camera, rect));
    let motion = pointer.motion(last, &mut camera, rect);
    m.interact(&motion);
    assert!(m.appearance.drawing(None).is_some());
    let release = pointer.release(button, 1, last, &mut camera, rect).unwrap();
    m.interact(&release);
    assert!(m.appearance.has_selected_shape());
    sink.appearance(&m.editor, &m.appearance, &m.settings, &release);
    let scene = sink.take();
    assert!(
        scene
            .iter()
            .filter(|o| matches!(o, DrawOp::Rect { .. }))
            .count()
            > 4
    );
    assert!(export::render(&sink, rect, &scene).is_ok());
    let mut undo = key("z");
    undo.modifiers.control = true;
    assert!(m.key(key_event(&undo, false, true, false).unwrap(), false));
    assert!(m.editor.session.circuit.appearance.is_none());
}

#[test]
fn secondary_click_requires_a_matching_press_without_drag_or_pan() {
    let mut camera = Camera::default();
    let rect = RectF::from_min_size(PointF::new(0., 0.), Vec2F::splat(500.));
    let right = MouseButton::Right;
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
