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
