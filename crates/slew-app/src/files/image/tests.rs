use super::*;
use crate::tests::support::Temp;
use crate::workspace::Workspace;

#[test]
fn png_export_protects_changed_files_read_only_targets_and_recovery_directory() {
    let temp = Temp::new();
    let mut ws = Workspace::default();
    let preferences = Preferences::at(Some(temp.path("preferences.json")), &mut ws);
    let files = Files::default();
    let path = temp.path("existing.png");
    let target = files
        .export_target(Mode::ExportImage, &path, &preferences)
        .unwrap();
    fs::write(&path, b"created after picker").unwrap();
    assert!(
        target
            .write(&tiny_skia::Pixmap::new(1, 1).unwrap().encode_png().unwrap())
            .is_err()
    );
    let target = files
        .export_target(Mode::ExportImage, &path, &preferences)
        .unwrap();
    fs::write(&path, b"modified externally").unwrap();
    assert!(
        target
            .write(&tiny_skia::Pixmap::new(1, 1).unwrap().encode_png().unwrap())
            .is_err()
    );
    let target = files
        .export_target(Mode::ExportImage, &path, &preferences)
        .unwrap();
    let writable = fs::metadata(&path).unwrap().permissions();
    let mut readonly = writable.clone();
    readonly.set_readonly(true);
    fs::set_permissions(&path, readonly).unwrap();
    assert!(
        target
            .write(&tiny_skia::Pixmap::new(1, 1).unwrap().encode_png().unwrap())
            .is_err()
    );
    fs::set_permissions(&path, writable).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"modified externally");
    fs::create_dir_all(temp.path("recovery/subdir")).unwrap();
    for invalid in [
        "existing.jpg",
        "recovery/subdir/image.png",
        "recovery",
        "missing/image.png",
    ] {
        assert!(
            files
                .export_target(Mode::ExportImage, &temp.path(invalid), &preferences)
                .is_err()
        );
    }
}
