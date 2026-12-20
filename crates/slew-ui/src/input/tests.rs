use super::*;
use crate::{CanvasModel, GpuiCanvasSink, export};
use slew_core::{Component, Point as Grid};
use slew_editor::{
    Camera, RectF, SimulationAction, Vec2F, appearance, editor::Tool, input::CanvasInput,
    scene::DrawOp,
};
use slew_plugin_api::interaction::{InputEvent, Key};
fn key(s: &str) -> Keystroke {
    Keystroke {
        key: s.into(),
        key_char: None,
        modifiers: Default::default(),
    }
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
    let button = button(MouseButton::Left);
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
fn native_events_preserve_units_buttons_and_shortcuts() {
    use gpui::{point, px};
    assert_eq!(button(MouseButton::Right), PointerButton::Right);
    assert_eq!(button(MouseButton::Middle), PointerButton::Middle);
    assert!(matches!(
        scroll(ScrollDelta::Pixels(point(px(3.), px(-2.)))),
        ZoomEvent::Points(-2.)
    ));
    assert!(matches!(
        scroll(ScrollDelta::Lines(point(1., 4.))),
        ZoomEvent::Lines(4.)
    ));
    let mut stroke = key("s");
    stroke.modifiers.platform = true;
    assert_eq!(chord(&stroke, true).unwrap().to_string(), "primary+s");
    assert!(key_event(&stroke, false, true, false).is_none());
}
