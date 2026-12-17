use super::*;
#[test]
fn naming_removal_and_main_checks_share_the_document_timeline() {
    let mut e: Editor = Editor::default();
    let main = e.session.context.active;
    let mut dialog = NameDialog::new(false, "");
    dialog.name = "  child  ".into();
    assert!(dialog.apply(&mut e));
    let child = e.session.context.active;
    assert_eq!(e.session.project.named("child").unwrap().id, child);
    let mut rename = NameDialog::new(true, "child");
    rename.name = "main".into();
    assert!(!rename.apply(&mut e));
    assert!(!rename.error.is_empty());
    rename.name = "part".into();
    assert!(rename.apply(&mut e));
    e.set_main_circuit(child);

    assert_eq!(e.session.project.main, child);
    assert!(CircuitCommand::Remove.enabled(&e.session.project, child));
    e.edit_project(CircuitCommand::Remove, String::new())
        .unwrap();
    assert_eq!(e.session.context.active, main);
    assert_eq!(e.session.project.main, main);
    assert!(e.session.project.circuit(child).is_none());
    assert!(!CircuitCommand::Remove.enabled(&e.session.project, main));
    assert!(
        e.edit_project(CircuitCommand::Remove, String::new())
            .is_err()
    );
    e.undo();
    assert_eq!(e.session.project.main, child);
    assert_eq!(e.session.project.circuit(child).unwrap().name, "part");
}
