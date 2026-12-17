use super::*;
use crate::input::Modifiers;
use logisim_core::{Component, Point};

#[test]
fn captured_keys_preserve_order_and_release_even_when_modifiers_change() {
    let manifest = api::Manifest {
        execution: None,
        abi: 3,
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
    });
    let libraries = [library];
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
