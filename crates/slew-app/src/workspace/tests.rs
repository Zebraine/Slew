use super::*;
use slew_editor::SimulationAction;

#[test]
fn latest_view_does_not_replace_actions_or_cross_context_versions() {
    let mut model = WorkspaceState::default();
    model.editor.simulation.actions.extend([
        SimulationAction::ToggleEnabled,
        SimulationAction::Reset,
        SimulationAction::Tick,
    ]);
    let (sender, rx) = model.snapshots();
    let view = |steps| SimulationView {
        steps,
        ..Default::default()
    };
    assert!(sender.publish(view(1)));
    assert!(sender.publish(view(2)));
    assert!(rx.apply(&mut model, rx.try_recv().unwrap()));
    assert!(rx.try_recv().is_none());
    assert_eq!(model.editor.simulation.view.steps, 2);
    let (_next, current) = model.snapshots();
    model.editor.simulation.view.steps = 2;
    assert!(!rx.apply(&mut model, view(3)));
    model.editor.session.context.path.push(9);
    assert!(!current.apply(&mut model, view(4)));
    assert_eq!(model.editor.simulation.view.steps, 2);
    assert_eq!(
        model.editor.simulation.actions,
        [
            SimulationAction::ToggleEnabled,
            SimulationAction::Reset,
            SimulationAction::Tick
        ]
    );
    drop(rx);
    assert!(!sender.publish(view(5)));
}

#[test]
fn worker_exit_before_first_snapshot_is_an_error_and_honors_versions() {
    let mut m = WorkspaceState::default();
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
fn changing_workbench_preferences_preserves_selection_history_and_paused_simulation() {
    use slew_core::{Kind, Point};
    use slew_editor::{Accent, Density, Language, ThemeMode, editor::Tool};
    let mut m = WorkspaceState::default();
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
                        ..m.settings.clone()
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
