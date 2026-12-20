use super::*;
use std::fs;
#[test]
fn directory_picker_lists_only_directories_and_applies_only_on_accept() {
    let mut h = Harness::default();
    let temp = crate::tests::support::Temp::new();
    fs::create_dir(temp.path("modules")).unwrap();
    fs::write(temp.path("file.wasm"), []).unwrap();
    h.files.directory = temp.0.clone();
    for button in ["Cancel", "Use this folder"] {
        h.files
            .request(FileAction::ChoosePluginFallback, &mut h.ws, &mut h.sim);
        assert!(!h.files.suspends_simulation());
        h.frame();

        assert!(h.visible("modules/"));
        assert!(!h.visible("file.wasm"));
        h.click("modules/");
        h.click(button);
        assert!(!h.files.busy());
        if button == "Cancel" {
            assert!(h.ws.host.fallback_directory.is_none());
        }
    }
    assert_eq!(
        h.ws.host.fallback_directory,
        Some(temp.path("modules").canonicalize().unwrap())
    );
    h.preferences.synchronize(&mut h.ws);
    let mut restarted = Workspace::default();
    let _ = Preferences::at(Some(h.config_dir.path("preferences.json")), &mut restarted);
    assert_eq!(
        h.ws.host.fallback_directory,
        restarted.host.fallback_directory
    );
    assert!(!h.files.present(&h.ws).dirty);
}
