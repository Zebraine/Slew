//! Drive the public session API without a window or a GUI executor.
use super::support::Temp;
use crate::{
    DesktopSession, Layout, Preferences, Trigger, WorkspaceState,
    dialogs::{HostDialog, Response},
    test_support::TIMEOUT,
    workspace::Requests,
};
use slew_editor::FileAction;
use std::{fs, sync::mpsc};

#[test]
fn startup_wake_and_dirty_close_round_trip_without_a_window() {
    let dir = Temp::new();
    let path = dir.path("counter.lrs");
    let bytes = include_bytes!("../../../../examples/cli/counter.lrs");
    fs::write(&path, bytes).unwrap();
    let mut model = WorkspaceState::default();
    let preferences = Preferences::at(Some(dir.path("preferences.json")), &mut model);
    let (tx, rx) = mpsc::sync_channel(1);
    let mut session =
        DesktopSession::start(&mut model, preferences, Some(path.clone()), move || {
            let _ = tx.try_send(());
        })
        .unwrap();
    // Let the file worker publish before sending the first foreground batch.
    rx.recv_timeout(TIMEOUT).unwrap();
    assert!(session.load_ready());
    let layout = Layout::default();
    let update = session
        .synchronize(&mut model, Trigger::Startup, Requests::default(), layout)
        .unwrap();
    assert!(update.replaced && !session.loading());
    assert_eq!(update.document.path.as_ref(), Some(&path));
    assert!(!update.document.dirty);

    model
        .editor
        .session
        .circuit
        .add_component(slew_core::Component::new(
            slew_core::Kind::Pin,
            slew_core::Point::ZERO,
        ));
    model.editor.sync_project();
    let update = session
        .synchronize(&mut model, Trigger::Close, Requests::default(), layout)
        .unwrap();
    assert!(update.document.dirty && !session.closed());
    let dialog = session.dialog(|| panic!("unexpected export")).unwrap();
    assert!(matches!(dialog, HostDialog::Unsaved));
    let cancel = Requests {
        responses: vec![(dialog, Response::Cancel)],
        ..Default::default()
    };
    assert!(
        session
            .synchronize(&mut model, Trigger::Workspace, cancel, layout)
            .is_some()
    );
    assert!(session.dialog(|| panic!("unexpected export")).is_none());

    let close = Requests {
        files: vec![FileAction::Close],
        ..Default::default()
    };
    session
        .synchronize(&mut model, Trigger::Workspace, close, layout)
        .unwrap();
    let dialog = session.dialog(|| panic!("unexpected export")).unwrap();
    let discard = Requests {
        responses: vec![(dialog, Response::Discard)],
        ..Default::default()
    };
    assert!(
        session
            .synchronize(&mut model, Trigger::Workspace, discard, layout)
            .is_none()
    );
    assert!(session.closed() && !session.jobs_active() && !session.loading());
    assert_eq!(fs::read(path).unwrap(), bytes);
}
