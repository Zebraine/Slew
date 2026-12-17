use super::{Harness, *};
use crate::{
    background::support::TIMEOUT,
    tests::support::{Temp, plugins::fixture},
};
use logisim_core::{Circuit, Project};
use std::{fs, sync::mpsc};

fn start(h: &mut Harness) -> mpsc::Receiver<()> {
    let (tx, rx) = mpsc::channel();
    h.files
        .enable_loading(move || {
            let _ = tx.send(());
        })
        .unwrap();
    rx
}

fn receive(h: &mut Harness, wake: &mpsc::Receiver<()>) {
    wake.recv_timeout(TIMEOUT).unwrap();
    assert!(h.files.load_ready());
    assert!(h.files.receive_load(&mut h.ws, &mut h.sim));
    assert!(!h.files.loading());
}

fn example(dir: &Temp, name: &str) -> PathBuf {
    let path = dir.path(&format!("{name}.circ"));
    let project = Project::single(name, Circuit::default());
    fs::write(&path, logisim_file::serialize(&project).unwrap()).unwrap();
    path
}

#[test]
fn newer_open_suppresses_already_prepared_result_and_its_recent_entry() {
    let temp = Temp::new();
    let a = example(&temp, "a");
    let b = example(&temp, "b");
    let mut h = Harness::default();
    let wake = start(&mut h);
    h.files.startup(Some(a), &mut h.ws, &mut h.sim);
    wake.recv_timeout(TIMEOUT).unwrap();
    assert!(h.files.load_ready() && h.files.storage.path.is_none());
    h.ws.recent = vec![b.display().to_string()];
    h.files
        .request(FileAction::OpenRecent(0), &mut h.ws, &mut h.sim);
    assert!(!h.files.take_replacement());
    receive(&mut h, &wake);
    assert_eq!(h.ws.circuit_name(), "b");
    assert_eq!(h.ws.recent(), &[b.display().to_string()]);
    assert!(h.files.take_replacement() && !h.files.take_replacement());
    assert!(!h.files.receive_load(&mut h.ws, &mut h.sim));
}

#[test]
fn unsaved_approval_precedes_load_and_cancel_preserves_live_state() {
    let temp = Temp::new();
    let mut h = Harness::default();
    let wake = start(&mut h);
    let before = Project::single("unsaved", Circuit::default());
    h.ws.replace_project(before.clone());
    h.ws.recent = vec![example(&temp, "other").display().to_string()];
    h.sim.set_enabled(false);
    let registry = h.files.plugins.clone();
    h.files
        .request(FileAction::OpenRecent(0), &mut h.ws, &mut h.sim);
    assert!(!h.files.loading() && !h.files.load_ready());
    let dialog = h.files.dialog.take().unwrap();
    assert!(matches!(dialog, Dialog::Unsaved(_)));
    h.files
        .respond(dialog, Response::Discard, &mut h.ws, &mut h.sim);
    wake.recv_timeout(TIMEOUT).unwrap();
    h.files.cancel_load();
    assert!(!h.files.receive_load(&mut h.ws, &mut h.sim));
    assert!(registry.same(&h.files.plugins));
    assert!(!h.sim.enabled() && !h.files.take_replacement() && !h.files.busy());
    assert_eq!(h.ws.project(), &before);
    assert!(h.files.present(&h.ws).dirty && h.files.storage.path.is_none());
}

#[test]
fn document_change_invalidates_preparation_and_close_still_requires_approval() {
    let temp = Temp::new();
    let mut h = Harness::default();
    let wake = start(&mut h);
    let path = example(&temp, "other");
    h.files.load(&path, &mut h.ws, &mut h.sim);
    wake.recv_timeout(TIMEOUT).unwrap();
    h.ws.replace_project(Project::single("edited", Circuit::default()));
    assert!(h.files.receive_load(&mut h.ws, &mut h.sim));
    assert!(!h.files.loading() && !h.files.take_replacement());
    assert_eq!(h.ws.circuit_name(), "edited");
    h.files.load(&path, &mut h.ws, &mut h.sim);
    h.files.request(FileAction::Close, &mut h.ws, &mut h.sim);
    assert!(!h.files.allow_close && !h.files.loading());
    assert!(matches!(
        h.files.dialog,
        Some(Dialog::Unsaved(NextDocument::Close))
    ));
    h.files.shutdown_loading();
    assert!(!h.files.load_ready());
}

#[test]
fn open_errors_and_missing_modules_follow_the_normal_dialog_flow() {
    let temp = Temp::new();
    let mut h = Harness::default();
    let wake = start(&mut h);
    let path = temp.path("project.circ");
    h.ws.recent = vec![path.display().to_string()];
    h.files
        .request(FileAction::OpenRecent(0), &mut h.ws, &mut h.sim);
    receive(&mut h, &wake);
    assert!(matches!(
        h.files.dialog.take(),
        Some(Dialog::Message { .. })
    ));
    assert!(h.ws.recent().is_empty() && !h.files.take_replacement());
    let (project, bytes) = fixture("test.async", 1);
    fs::write(&path, logisim_file::serialize(&project).unwrap()).unwrap();
    h.files.load(&path, &mut h.ws, &mut h.sim);
    receive(&mut h, &wake);
    let dialog = h.files.dialog.take().unwrap();
    assert!(matches!(dialog, Dialog::Plugins(_)));
    h.files
        .respond(dialog, Response::Cancel, &mut h.ws, &mut h.sim);
    fs::write(temp.path("missing.wasm"), bytes).unwrap();
    h.files
        .request(FileAction::ResolvePlugins, &mut h.ws, &mut h.sim);
    receive(&mut h, &wake);
    assert!(h.ws.plugin_dependencies().next().unwrap().1);
    assert!(!h.files.busy() && !h.files.present(&h.ws).dirty);
}

#[test]
fn loading_banner_cancel_and_escape_consume_only_the_pending_open() {
    let temp = Temp::new();
    let mut h = Harness::default();
    let wake = start(&mut h);
    for escape in [false, true] {
        h.files
            .load(&example(&temp, "other"), &mut h.ws, &mut h.sim);
        wake.recv_timeout(TIMEOUT).unwrap();
        assert!(h.visible("loading-project"));
        if escape {
            h.key("escape");
        } else {
            h.click("Cancel");
        }
        assert!(!h.files.loading());
        assert!(!h.visible("loading-project") && h.files.storage.path.is_none());
    }
}

#[test]
fn library_and_its_relative_dependencies_commit_together() {
    let dir = Temp::new();
    let mut h = Harness::default();
    let wake = start(&mut h);
    let path = dir.path("library.circ");
    let (project, bytes) = fixture("test.library", 1);
    fs::write(&path, logisim_file::serialize(&project).unwrap()).unwrap();
    fs::write(dir.path("missing.wasm"), bytes).unwrap();
    let before = h.ws.project().clone();
    let registry = h.files.plugins.clone();
    for cancel in [true, false] {
        h.files
            .request(FileAction::ImportLibrary, &mut h.ws, &mut h.sim);
        let picker = h.files.dialog.take().unwrap();
        h.files
            .respond(picker, Response::Pick(path.clone()), &mut h.ws, &mut h.sim);
        assert!(h.files.loading() && registry.same(&h.files.plugins));
        assert_eq!(h.ws.project(), &before);
        if cancel {
            wake.recv_timeout(TIMEOUT).unwrap();
            h.files.cancel_load();
            assert!(registry.same(&h.files.plugins));
            assert_eq!(h.ws.project(), &before);
        } else {
            receive(&mut h, &wake);
            assert!(!h.files.busy() && h.files.present(&h.ws).dirty);
            assert_eq!(h.ws.project().circuits.len(), 2);
            assert!(h.ws.plugin_dependencies().next().unwrap().1);
            assert!(!h.files.take_replacement());
        }
    }
}
