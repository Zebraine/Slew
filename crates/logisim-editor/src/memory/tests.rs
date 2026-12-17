use super::*;
use crate::editor::Tool;
use logisim_core::Id;
use logisim_core::Point;

fn memory(kind: Kind) -> (Editor, Id, MemoryEditor) {
    let mut e: Editor = Editor::default();
    let mut c = Component::new(kind, Point::ZERO);
    c.memory.address_bits = 7;
    c.bits = 7;
    let id = e.session.circuit.add_component(c);
    e.sync_project();
    e.memory_target = Some((false, id));
    let mut draft = MemoryEditor::default();
    draft.prepare(&mut e).unwrap();
    (e, id, draft)
}

#[test]
fn rom_paging_and_hex_ranges_commit_once_with_undo() {
    let (mut e, id, mut draft) = memory(Kind::Rom);
    let before = e.session.circuit.clone();
    let capacity = before.component(id).unwrap().memory_capacity();
    draft.set_page(90, capacity);
    assert_eq!(draft.addresses(capacity), 96..128);
    draft.select_address(63, &MemoryContents::default());
    assert_eq!(draft.page(), 1);
    assert_eq!(draft.addresses(capacity), 32..64);
    for invalid in ["", "-2", "0xff", "a b", "80", "100000000"] {
        draft.value = invalid.into();
        assert!(!draft.apply(&mut e, Edit::Word));
    }
    draft.value = "7f".into();
    for end in [62, 128, u32::MAX] {
        draft.last = end;
        assert!(!draft.apply(&mut e, Edit::Range));
    }
    assert!(!e.can_undo());
    draft.last = 65;
    assert!(draft.apply(&mut e, Edit::Range));
    let contents = &e
        .session
        .project
        .main_circuit()
        .circuit
        .component(id)
        .unwrap()
        .memory
        .contents;
    assert_eq!(
        [62, 63, 64, 65, 66].map(|i| contents.get(i)),
        [0, 127, 127, 127, 0]
    );
    assert!(e.simulation.actions.is_empty());
    e.undo();
    assert_eq!(e.session.circuit, before);
    assert!(!e.can_undo());
}
#[test]
fn ram_only_emits_runtime_fills_for_the_bound_instance() {
    let (mut e, id, mut draft) = memory(Kind::Ram);
    let before = e.session.project.clone();
    draft.address = 20;
    draft.last = 23;
    draft.value = "4A".into();
    assert!(draft.apply(&mut e, Edit::Range));
    assert!(draft.apply(&mut e, Edit::Clear));
    e.session.context.path.push(9);
    assert!(!draft.apply(&mut e, Edit::Word));
    assert_eq!(
        e.simulation.actions,
        [
            SimulationAction::FillMemory {
                id,
                start: 20,
                end: 24,
                value: 74
            },
            SimulationAction::FillMemory {
                id,
                start: 0,
                end: 128,
                value: 0
            },
        ]
    );
    assert_eq!(e.session.project, before);
    assert!(!e.can_undo());
}
#[test]
fn rom_template_stays_out_of_history_and_import_rejects_stale_contents() {
    let mut e: Editor = Editor::default();
    e.set_tool(Tool::Place(Kind::Rom));
    e.memory_target = Some((true, e.template.id));
    let mut draft = MemoryEditor::default();
    draft.prepare(&mut e).unwrap();
    let target = e.memory_import_target().unwrap();
    draft.value = "1".into();
    assert!(draft.apply(&mut e, Edit::Word));
    assert!(!draft.complete_memory_import(&mut e, &target, MemoryContents::default()));
    assert_eq!(e.template.memory.contents.get(0), 1);
    assert!(!e.can_undo());
}
