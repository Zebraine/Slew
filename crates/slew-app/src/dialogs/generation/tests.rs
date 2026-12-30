use super::*;
use crate::workspace::Dialog;
use Side::{Input as In, Output as Out};
use slew_core::{Component, Kind, Point, generation::MAX_EXPRESSION_BYTES};
use slew_editor::analysis::Provenance;

fn workspace() -> (DialogState, WorkspaceState) {
    let mut m = WorkspaceState::default();
    let mut s = DialogState::default();
    m.settings.truth_table = true;
    s.open_page(&mut m, Dialog::Generator, false);
    (s, m)
}
fn finish(s: &mut DialogState, m: &mut WorkspaceState) -> bool {
    let task = s.generator.take_request().unwrap();
    let request = crate::generation::Request::new(m, task);
    let result = request.validate(m, request.task.execute(|| false));
    s.receive_generation(m, request.task.serial, result)
}

#[test]
fn navigation_and_last_assignment_are_independent_of_visible_rows() {
    use crate::dialogs::grid::Grid;
    let (mut s, mut m) = workspace();
    let mut a = Analysis::default();
    for i in 0..MAX_TABLE_INPUTS {
        a.add_input(format!("B{i}")).unwrap()
    }
    for i in 0..MAX_OUTPUTS {
        a.add_output(format!("Q{i}")).unwrap()
    }
    assert_eq!(a.rows(), 4096);
    s.generator.analysis = a;
    s.generation_action(&mut m, Op::Section(Section::TruthTable));
    assert_eq!(Grid::capacities(0, 32, 12), [0, 12]);
    assert_eq!(Grid::capacities(12, 1, 10), [9, 1]);
    assert_eq!(Grid::capacities(12, 32, 1), [1, 1]);
    assert_eq!(s.grid.window(1, 12..44, 12), 12..24);
    s.generation_key("end", false, None);
    for _ in 0..31 {
        s.generation_key("right", false, None);
    }
    assert_eq!((s.grid.row, s.grid.col), (4095, 43));
    assert_eq!(s.grid.window(1, 12..44, 12), 32..44);
    assert!(!s.grid.can_shift(1, true));
    for (k, v) in [
        ("0", Cell::Zero),
        ("1", Cell::One),
        ("X", Cell::DontCare),
        ("space", Cell::Zero),
    ] {
        let Key::Apply(op) = s.generation_key(k, false, None) else {
            panic!()
        };
        s.generation_action(&mut m, op);
        assert_eq!(s.generator.analysis.outputs()[31].values()[4095], v);
        assert_eq!(
            s.generator.analysis.outputs()[31].values()[4094],
            Cell::DontCare
        );
        assert!(s.generator.take_request().is_none());
    }
    s.close_page(&mut m);
    m.settings.truth_table = false;
    s.open_page(&mut m, Dialog::Generator, false);
    assert!(!s.table_active());
    assert!(s.disabled_reason(Op::Cell(0, 0)).is_some());
    let before = s.generator.analysis.clone();
    s.generation_action(&mut m, Op::Cell(0, 0));
    assert_eq!(s.generator.analysis, before);
    s.generation_action(&mut m, Op::Section(Section::Expressions));
    assert!(s.generator.take_request().is_some());
}

#[test]
fn multibyte_and_malformed_pending_edits_never_leak_into_another_output() {
    let (mut s, mut m) = workspace();
    s.typing(&mut m, Input::Variable(Out), "和");
    s.generation_action(&mut m, Op::Add(Out));
    s.generation_action(&mut m, Op::Section(Section::Expressions));
    for text in ["电".repeat(MAX_EXPRESSION_BYTES / 3 + 1), "A & (".into()] {
        s.typing(&mut m, Input::Expression, &text);
        s.generation_action(&mut m, Op::Output(1));
        assert!(matches!(s.workspace.prompt, Some(Prompt::Pending(_))));
        s.generation_action(&mut m, Op::Apply);
        let error = s.generator.error.as_ref().unwrap();
        if text.len() > MAX_EXPRESSION_BYTES {
            assert!(error.message.contains("16,384"));
        } else {
            assert!(!error.detail.is_empty());
        }
        assert_eq!(s.generator.output, 0);
        assert_eq!(s.generator.applied, "0");
        assert_eq!(s.generator.draft, text);
        s.generation_action(&mut m, Op::Build);
        assert!(s.generator.take_request().is_none());
    }
    s.typing(&mut m, Input::Expression, "A ^ B");
    s.generation_action(&mut m, Op::Mode(false));
    s.generation_action(&mut m, Op::Cancel);
    assert!(s.generator.pending());
    s.generation_action(&mut m, Op::Section(Section::InputsOutputs));
    s.generation_action(&mut m, Op::Apply);
    s.generation_action(&mut m, Op::Variable(In, 0));
    s.generation_action(&mut m, Op::Remove(In));
    assert!(s.generator.error.as_ref().unwrap().message.contains("used"));
    assert_eq!(s.generator.analysis.inputs().len(), 2);
    s.generation_action(&mut m, Op::Remove(Out));
    assert_eq!(s.generator.analysis.outputs().len(), 1);
    s.generation_action(&mut m, Op::Remove(Out));
    assert!(matches!(s.workspace.prompt, Some(Prompt::Loss(_, 1))));
    s.generation_action(&mut m, Op::Confirm);
    assert!(s.generator.analysis.outputs().is_empty());
    assert!(s.disabled_reason(Op::Build).is_some());
}

#[test]
fn selection_limits_and_loss_guards_precede_mutation() {
    let (mut s, mut m) = workspace();
    for side in [In, Out] {
        for op in [
            Op::Remove(side),
            Op::Rename(side),
            Op::Move(side, true),
            Op::Move(side, false),
        ] {
            assert!(s.disabled_reason(op).is_some());
            s.generation_action(&mut m, op);
        }
    }
    for i in 2..32 {
        s.typing(&mut m, Input::Variable(In), &format!("B{i}"));
        s.generation_action(&mut m, Op::Add(In));
        if i == 12 {
            assert!(s.disabled_reason(Op::Mode(false)).is_some());
        }
    }
    assert_eq!(s.generator.analysis.inputs().len(), 32);
    assert!(s.disabled_reason(Op::Add(In)).is_some());
    assert!(s.disabled_reason(Op::Move(In, false)).is_some());
    assert!(s.disabled_reason(Op::Simplify).is_some());
    s.generation_action(&mut m, Op::Remove(In));
    assert_eq!(s.generator.inputs.selected, Some(30));
    s.generation_action(&mut m, Op::New);
    assert!(matches!(s.workspace.prompt, Some(Prompt::Discard(_))));
    s.generation_action(&mut m, Op::Confirm);
    s.generator.analysis.apply_expression(0, "A").unwrap();
    s.generation_action(&mut m, Op::Mode(false));
    assert!(!finish(&mut s, &mut m));
    assert_eq!(s.generator.section, Section::InputsOutputs);
    s.generation_action(&mut m, Op::Variable(In, 0));
    s.generation_action(&mut m, Op::Remove(In));
    assert!(matches!(s.workspace.prompt, Some(Prompt::Loss(_, 2))));
    s.generation_action(&mut m, Op::Confirm);
    assert_eq!(
        s.generator.analysis.outputs()[0].values(),
        [Cell::DontCare; 2]
    );
    s.generation_action(&mut m, Op::Mode(true));
    assert!(matches!(s.workspace.prompt, Some(Prompt::Loss(_, 2))));
    s.generation_action(&mut m, Op::Cancel);
    assert_eq!(s.generator.analysis.rows(), 2);
}

#[test]
fn preparation_cannot_install_after_stop_close_or_project_change() {
    let (mut s, mut m) = workspace();
    let before = m.editor.session.project.clone();
    s.generation_action(&mut m, Op::Section(Section::BuildOptions));
    let duplicate = before.main_circuit().name.clone();
    s.typing(&mut m, Input::Name, &duplicate);
    assert!(s.disabled_reason(Op::Build).is_some());
    s.typing(&mut m, Input::Name, "generated");
    for action in ["stop", "close", "stale"] {
        s.generation_action(&mut m, Op::Build);
        let request = crate::generation::Request::new(&m, s.generator.take_request().unwrap());
        let result = request.task.execute(|| false);
        match action {
            "stop" => {
                s.generation_action(&mut m, Op::Stop);
            }
            "close" => {
                s.close_page(&mut m);
                s.open_page(&mut m, Dialog::Generator, false);
            }
            _ => m.editor.session.project.circuits[0].name = "New name".into(),
        }
        let result = request.validate(&m, result);
        assert_eq!(result.is_err(), action == "stale");
        assert!(!s.receive_generation(&mut m, request.task.serial, result));
        assert_eq!(m.editor.session.project.circuits.len(), 1);
    }
    m.editor.session.project = before.clone();
    s.generation_action(&mut m, Op::Build);
    assert!(finish(&mut s, &mut m));
    assert_eq!(m.editor.session.project.circuits.len(), 2);
    let id = m.editor.session.context.active;
    s.close_page(&mut m);
    s.open_page(&mut m, Dialog::Analysis(id), false);
    assert!(s.analysis.provenance == Provenance::Remembered);
    assert!(!s.generator.replace_target);
    s.close_page(&mut m);
    m.editor.undo();
    assert_eq!(m.editor.session.project, before);
}

#[test]
fn replacement_revalidates_target_and_confirmation_before_installing() {
    let (mut s, mut m) = workspace();
    let id = m.editor.session.project.main;
    s.close_page(&mut m);
    s.open_page(&mut m, Dialog::Analysis(id), false);
    assert!(s.analysis.provenance == Provenance::Empty);
    assert!(!s.generator.replace_target);
    s.generation_action(&mut m, Op::Section(Section::InputsOutputs));
    s.typing(&mut m, Input::Variable(Out), "Q");
    s.generation_action(&mut m, Op::Add(Out));
    s.generation_action(&mut m, Op::Section(Section::BuildOptions));
    s.generation_action(&mut m, Op::Replace(true));
    for stale in [false, true] {
        s.generation_action(&mut m, Op::Build);
        assert!(!finish(&mut s, &mut m));
        assert_eq!(s.generator.stage, Stage::AwaitingReplaceConfirm);
        assert!(matches!(
            s.workspace.prompt,
            Some(Prompt::Replace(Impact {
                interface_changed: true,
                ..
            }))
        ));
        if stale {
            m.editor.session.project.main_circuit_mut().name = "changed".into();
            s.generation_action(&mut m, Op::Confirm);
            assert!(s.generator.error.is_some());
            assert!(s.disabled_reason(Op::Replace(true)).is_some());
        } else {
            s.generation_action(&mut m, Op::Cancel);
        }
        let d = m.editor.session.project.main_circuit();
        assert!(d.circuit.components.is_empty());
        assert!(s.expressions.recall(d).is_none());
    }
}

#[test]
fn reanalysis_preserves_unapplied_work_on_stop_and_failure() {
    let (mut s, mut m) = workspace();
    let id = m.editor.session.project.main;
    let circuit = &mut m.editor.session.project.main_circuit_mut().circuit;
    let mut pin = Component::new(Kind::Pin, Point::new(200, 0));
    pin.output = true;
    circuit.add_component(pin);
    circuit.add_component(Component::new(Kind::Register, Point::ZERO));
    s.generation_action(&mut m, Op::Section(Section::Expressions));
    s.typing(&mut m, Input::Expression, "A & B");
    s.close_page(&mut m);
    s.open_page(&mut m, Dialog::Analysis(id), false);
    assert!(matches!(s.workspace.prompt, Some(Prompt::Discard(_))));
    assert!(s.take_analysis().is_none());
    s.generation_action(&mut m, Op::Confirm);
    let req = s.take_analysis().unwrap();
    s.generation_action(&mut m, Op::Stop);
    assert!(req.cancelled());
    assert!(!s.receive_analysis(&m, req.serial, Ok(Analysis::default())));
    s.generation_action(&mut m, Op::Analyze);
    s.generation_action(&mut m, Op::Confirm);
    let req = s.take_analysis().unwrap();
    let result = slew_sim::analysis::analyze(&req.project, id);
    assert!(!s.receive_analysis(&m, req.serial, result));
    let diagnostic = s.analysis.error().unwrap();
    assert!(diagnostic.message.contains("stateful"));
    assert!(diagnostic.detail.contains("(0, 0)"));
    s.generation_action(&mut m, Op::Return);
    assert_eq!(s.generator.section, Section::Expressions);
    assert_eq!(s.generator.draft, "A & B");
}

#[test]
fn closing_a_prepared_replacement_drops_it_and_blocks_obsolete_actions() {
    let (mut s, mut m) = workspace();
    let id = m.editor.session.project.main;
    let before = m.editor.session.project.clone();
    s.close_page(&mut m);
    s.open_page(&mut m, Dialog::Analysis(id), false);
    s.generation_action(&mut m, Op::Section(Section::InputsOutputs));
    s.typing(&mut m, Input::Variable(Out), "Q");
    s.generation_action(&mut m, Op::Add(Out));
    s.generation_action(&mut m, Op::Section(Section::BuildOptions));
    s.generation_action(&mut m, Op::Replace(true));
    s.generation_action(&mut m, Op::Build);
    assert!(!finish(&mut s, &mut m));
    assert!(s.workspace.prepared.is_some());
    s.close_page(&mut m);
    assert!(s.workspace.prepared.is_none());
    s.open_page(&mut m, Dialog::Generator, false);
    assert!(!s.generation_action(&mut m, Op::Confirm));
    assert_eq!(m.editor.session.project, before);
    s.reset();
    assert!(s.generator.target.is_none() && s.workspace.source.is_none());
    assert!(s.workspace.prompt.is_none() && s.ring.active.is_none());
}

#[test]
fn busy_and_disabled_commands_leave_grid_focus_and_scroll_alone() {
    let (mut s, mut m) = workspace();
    s.generation_action(&mut m, Op::Section(Section::TruthTable));
    s.generation_action(&mut m, Op::Mode(false));
    finish(&mut s, &mut m);
    s.grid.select(3, 2);
    s.workspace.reset_scroll = false;
    s.generation_action(&mut m, Op::Build);
    for op in [
        Op::Cell(0, 0),
        Op::Section(Section::InputsOutputs),
        Op::Rename(In),
        Op::Remove(In),
    ] {
        assert!(s.disabled_reason(op).is_some());
        s.generation_action(&mut m, op);
    }
    assert!(matches!(s.generation_key("home", false, None), Key::Ignore));
    assert_eq!((s.grid.row, s.grid.col), (3, 2));
    assert!(!s.workspace.reset_scroll && s.workspace.rename.is_none());
    s.generation_action(&mut m, Op::Stop);
    assert_eq!(s.generator.analysis.rows(), 4);
    s.generation_action(&mut m, Op::Section(Section::InputsOutputs));
    assert!(s.workspace.reset_scroll);
}

#[test]
fn missing_source_does_not_analyze_the_active_circuit() {
    let (mut s, mut m) = workspace();
    s.close_page(&mut m);
    let missing = m.editor.session.project.main + 1;
    s.open_page(&mut m, Dialog::Analysis(missing), false);
    assert!(s.generator.target.is_none());
    assert_eq!(s.analysis.error(), Some(&changed()));
}
