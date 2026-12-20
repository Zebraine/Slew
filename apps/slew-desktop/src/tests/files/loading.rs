use super::*;
use crate::tests::support::{TIMEOUT, Temp};
use slew_core::{Circuit, Project};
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

fn example(dir: &Temp, name: &str) -> PathBuf {
    let path = dir.path(&format!("{name}.circ"));
    let project = Project::single(name, Circuit::default());
    fs::write(&path, slew_file::serialize(&project).unwrap()).unwrap();
    path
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
