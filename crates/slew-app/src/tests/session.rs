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
fn session_owns_audio_on_the_simulation_worker_until_close() {
    use std::{
        sync::{Arc, OnceLock},
        thread,
    };

    struct Sink(Arc<OnceLock<thread::ThreadId>>);
    impl crate::AudioSink for Sink {
        fn push(&mut self, _: slew_sim::PluginAudioEvent) {
            panic!("unexpected audio from a blank document");
        }
        fn clear(&mut self) {
            self.0.get_or_init(|| thread::current().id());
        }
    }

    let mut model = WorkspaceState::default();
    let preferences = Preferences::at(None, &mut model);
    let cleared = Arc::new(OnceLock::new());
    let mut session = DesktopSession::start_with_audio(
        &mut model,
        preferences,
        None,
        Sink(cleared.clone()),
        || {},
    )
    .unwrap();
    crate::test_support::wait_until(|| session.load_ready());
    let layout = Layout::default();
    session
        .synchronize(&mut model, Trigger::Startup, Requests::default(), layout)
        .unwrap();
    crate::test_support::wait_until(|| cleared.get().is_some());
    assert_ne!(cleared.get(), Some(&thread::current().id()));
    assert!(
        session
            .synchronize(&mut model, Trigger::Close, Requests::default(), layout)
            .is_none()
    );
    assert_eq!(Arc::strong_count(&cleared), 1, "audio sink outlived close");
}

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

#[test]
fn idle_refresh_and_revision_reads_leave_the_pending_view_alone() {
    let dir = Temp::new();
    let mut model = WorkspaceState::default();
    let preferences = Preferences::at(Some(dir.path("preferences.json")), &mut model);
    let mut session = DesktopSession::start(&mut model, preferences, None, || {}).unwrap();
    for _ in 0..2 {
        let refresh = session.refresh(&mut model, None, std::time::Instant::now(), 0, false);
        assert!(!refresh.snapshot_applied);
        assert_eq!(refresh.snapshot_revision, 0);
        assert_eq!(session.snapshot_revision(), 0);
        assert!(model.editor.simulation.view.awaiting_snapshot);
    }
}

#[test]
fn snapshot_revision_tracks_deliveries_without_resetting_live_counter() {
    use crate::test_support::wait_until;
    use slew_editor::SimulationAction;
    use std::time::Instant;

    let dir = Temp::new();
    let path = dir.path("counter.lrs");
    fs::write(
        &path,
        include_bytes!("../../../../examples/cli/counter.lrs"),
    )
    .unwrap();
    let mut model = WorkspaceState::default();
    let config = dir.path("preferences.json");
    fs::write(&config, br#"{"version":21,"simulation":{"tick_hz":0}}"#).unwrap();
    let preferences = Preferences::at(Some(config), &mut model);
    assert!(model.settings.tick_hz.is_unlimited());
    let mut session = DesktopSession::start(&mut model, preferences, Some(path), || {}).unwrap();
    wait_until(|| session.load_ready());
    let layout = Layout::default();
    session
        .synchronize(&mut model, Trigger::Startup, Requests::default(), layout)
        .unwrap();
    assert_eq!(session.snapshot_revision(), 0);
    let mut revision = 0;
    for ticks in 0..=2 {
        if ticks != 0 {
            let requests = Requests {
                simulation: vec![SimulationAction::Tick],
                ..Default::default()
            };
            session
                .synchronize(&mut model, Trigger::Workspace, requests, layout)
                .unwrap();
        }
        wait_until(|| {
            let refresh = session.refresh(&mut model, None, Instant::now(), 0, false);
            revision += u64::from(refresh.snapshot_applied);
            assert_eq!(refresh.snapshot_revision, revision);
            assert_eq!(session.snapshot_revision(), revision);
            let view = &model.editor.simulation.view;
            assert!(view.tick_hz.is_unlimited());
            refresh.snapshot_applied
                && !view.awaiting_snapshot
                && view.pending == 0
                && view.ticks == ticks
        });
        assert!(revision > ticks);
        assert_eq!(session.snapshot_revision(), revision);
        assert!(model.editor.simulation.view.has_clocks);
        assert_eq!(model.editor.simulation.view.ticks, ticks);
    }

    assert!(
        session
            .synchronize(&mut model, Trigger::Close, Requests::default(), layout)
            .is_none()
    );
    let after = session.refresh(&mut model, None, Instant::now(), 0, false);
    assert!(!after.snapshot_applied);
    assert_eq!(after.snapshot_revision, revision);
    assert_eq!(session.snapshot_revision(), revision);
}

#[test]
fn closing_cancels_and_joins_in_flight_preparation() {
    let dir = Temp::new();
    let mut model = WorkspaceState::default();
    let preferences = Preferences::at(Some(dir.path("preferences.json")), &mut model);
    let mut session = DesktopSession::start(&mut model, preferences, None, || {}).unwrap();
    let (started, running) = mpsc::channel();
    let (finished, joined) = mpsc::channel();
    session.block_preparation(&mut model, started, finished);
    assert_ne!(
        running.recv_timeout(TIMEOUT).unwrap(),
        std::thread::current().id()
    );
    assert!(
        session
            .synchronize(
                &mut model,
                Trigger::Close,
                Requests::default(),
                Layout::default()
            )
            .is_none()
    );
    assert!(session.closed() && session.loader_stopped());
    joined
        .try_recv()
        .expect("preparation still running after close");
}
