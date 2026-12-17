use super::*;
use logisim_editor::SimulationAction;

#[test]
fn latest_view_does_not_replace_actions_or_cross_context_versions() {
    let mut model = CanvasModel::default();
    model.editor.simulation.actions.extend([
        SimulationAction::Step,
        SimulationAction::Step,
        SimulationAction::Tick,
    ]);
    let context = model.editor.session.context.clone();
    let (tx, rx) = async_channel::bounded(1);
    let sender = SnapshotSender(tx);
    let view = |steps| SimulationView {
        steps,
        ..Default::default()
    };
    assert!(sender.publish(view(1)));
    assert!(sender.publish(view(2)));
    assert!(model.apply_snapshot(0, &context, rx.try_recv().unwrap()));
    assert!(rx.try_recv().is_err());
    assert_eq!(model.editor.simulation.view.steps, 2);
    model.version += 1;
    assert!(!model.apply_snapshot(0, &context, view(3)));
    model.editor.session.context.path.push(9);
    assert!(!model.apply_snapshot(1, &context, view(4)));
    assert_eq!(model.editor.simulation.view.steps, 2);
    assert_eq!(
        model.editor.simulation.actions,
        [
            SimulationAction::Step,
            SimulationAction::Step,
            SimulationAction::Tick
        ]
    );
    drop(rx);
    assert!(!sender.publish(view(5)));
}

#[test]
fn worker_exit_before_first_snapshot_is_an_error_and_honors_versions() {
    let mut m = CanvasModel::default();
    let context = m.editor.session.context.clone();
    m.editor.simulation.view.awaiting_snapshot = true;
    assert!(!m.disconnected(1, &context));
    assert_eq!(m.editor.simulation.view.status(), "Preparing circuit");
    assert!(m.disconnected(0, &context));
    let v = &m.editor.simulation.view;
    assert_eq!(v.status(), "Error");
    assert_eq!(
        v.issues[0].message,
        "Simulation worker stopped. Restart the application."
    );
    let view = SimulationView {
        awaiting_snapshot: true,
        issues: v.issues.clone(),
        ..Default::default()
    };
    m.set_simulation(view);
    assert_eq!(m.editor.simulation.view.state_label(), "Error");
    assert!(!m.disconnected(0, &context));
}

#[test]
fn modal_text_popup_ime_and_plugin_keyboard_gate_global_shortcuts() {
    use logisim_core::{Component, Point};
    use logisim_editor::editor::Tool;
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
        logisim_plugin::Plugin::load(include_bytes!("../../../../plugins/input/input.wasm"))
            .unwrap();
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

#[test]
fn changing_workbench_preferences_preserves_selection_history_and_paused_simulation() {
    use logisim_core::{Kind, Point};
    use logisim_editor::{Accent, Density, Language, ThemeMode, editor::Tool};
    let mut m = CanvasModel::default();
    m.editor.set_tool(Tool::Place(Kind::Pin));
    m.editor.place(Point::new(100, 100));
    m.editor.place(Point::new(200, 200));
    m.editor.undo();
    m.editor.simulation.view.enabled = false;
    m.editor.simulation.view.ticks = 41;
    let before = m.editor.snapshot();
    for language in Language::ALL {
        for theme in [ThemeMode::Light, ThemeMode::Dark] {
            for accent in Accent::ALL {
                for density in [Density::Compact, Density::Comfortable] {
                    m.apply_settings(Settings {
                        language,
                        theme,
                        accent,
                        density,
                        ..m.settings
                    });
                    assert_eq!(m.editor.session.project, before.project);
                    assert_eq!(m.editor.session.selection, before.selection);
                    assert!(m.editor.can_undo() && m.editor.can_redo());
                    assert!(!m.editor.simulation.view.enabled);
                    assert_eq!(m.editor.simulation.view.ticks, 41);
                    assert!(m.editor.simulation.actions.is_empty());
                }
            }
        }
    }
    m.editor.redo();
    assert_eq!(m.editor.session.circuit.components.len(), 2);
}
