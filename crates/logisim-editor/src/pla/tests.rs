use super::*;
use logisim_core::{PlaInput, Point};
#[test]
fn both_planes_commit_together_and_reject_bad_indices_and_stale_drafts() {
    let mut e: Editor = Editor::default();
    let id = e
        .session
        .circuit
        .add_component(Component::new(Kind::PlaRom, Point::ZERO));
    e.sync_project();
    e.pla_target = Some((false, id));
    let mut p = PlaEditor::default();
    let before = p.prepare(&mut e).unwrap();
    let (inputs, terms, outputs) = p.draft().dimensions();
    assert!(!p.cycle_input(terms, 0));
    assert!(!p.cycle_input(0, inputs));
    assert!(!p.toggle_output(0, outputs));
    assert!(!p.toggle_output(terms, 0));
    p.cycle_input(0, 0);
    p.cycle_input(0, 0);
    p.toggle_output(0, 0);
    assert_eq!(p.draft().input(0, 0), PlaInput::Inverted);
    assert!(p.draft().output(0, 0));
    assert_eq!(e.session.circuit.component(id), Some(&before));
    assert!(p.apply(&mut e));
    assert_eq!(&e.session.circuit.component(id).unwrap().pla, p.draft());
    e.undo();
    assert_eq!(e.session.circuit.component(id), Some(&before));
    assert!(!e.can_undo());
    e.pla_target = Some((false, id));
    p.prepare(&mut e).unwrap();
    p.toggle_output(1, 1);
    e.session.circuit.components[0].pla.resize(1, 1, 1);
    assert!(!p.apply(&mut e));
    assert!(e.pla_target.is_none());
    assert_eq!(e.session.circuit.components[0].pla.dimensions(), (1, 1, 1));
}
