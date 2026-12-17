use super::*;
use crate::tests::support::Temp;
use crate::workspace::{Workspace, WorkspaceExt};
use logisim_editor::FileAction;
use logisim_sim::ProjectSimulator;

#[test]
fn png_export_confirms_before_capture_and_atomically_replaces_only_the_chosen_target() {
    let temp = Temp::new();
    let path = temp.path("chosen.PNG");
    let mut ws = Workspace::default();
    let mut sim = ProjectSimulator::default();
    let preferences = Preferences::at(Some(temp.path("preferences.json")), &mut ws);
    let mut files = Files::default();
    fs::write(&path, b"previous image").unwrap();
    let pick = |files: &mut Files, ws: &mut Workspace, sim: &mut ProjectSimulator| {
        files.request(FileAction::ExportImage, ws, sim);
        assert!(!files.suspends_simulation());
        let dialog = files.dialog.take().unwrap();
        files.respond_to_image(dialog, Response::Pick(path.clone()), &preferences);
        assert!(files.capture.is_none());
        files.dialog.take().unwrap()
    };
    let dialog = pick(&mut files, &mut ws, &mut sim);
    assert!(matches!(dialog, Dialog::ReplaceImage(_)));
    files.respond_to_image(dialog, Response::Cancel, &preferences);
    assert!(!files.busy());
    assert_eq!(fs::read(&path).unwrap(), b"previous image");
    let dialog = pick(&mut files, &mut ws, &mut sim);
    files.respond_to_image(dialog, Response::Replace, &preferences);
    let Some(crate::files::capture::Target::Export(target)) = files.capture.take() else {
        panic!("missing export")
    };
    let mut map = tiny_skia::Pixmap::new(1, 1).unwrap();
    map.fill(tiny_skia::Color::from_rgba8(0, 128, 255, 255));
    let bytes = map.encode_png().unwrap();
    files.exported(target, Ok(bytes.clone()));
    assert_eq!(fs::read(&path).unwrap(), bytes);
    let png = ::image::open(&path).unwrap().into_rgba8();
    assert_eq!(png.dimensions(), (1, 1));
    assert_eq!(png.as_raw(), &[0, 128, 255, 255]);
    assert!(ws.recent().is_empty() && !files.present(&ws).dirty);
}

#[test]
fn png_export_protects_changed_files_read_only_targets_and_recovery_directory() {
    let temp = Temp::new();
    let mut ws = Workspace::default();
    let preferences = Preferences::at(Some(temp.path("preferences.json")), &mut ws);
    let files = Files::default();
    let path = temp.path("existing.png");
    let target = files.image_target(&path, &preferences).unwrap();
    fs::write(&path, b"created after picker").unwrap();
    assert!(
        target
            .write(&tiny_skia::Pixmap::new(1, 1).unwrap().encode_png().unwrap())
            .is_err()
    );
    let target = files.image_target(&path, &preferences).unwrap();
    fs::write(&path, b"modified externally").unwrap();
    assert!(
        target
            .write(&tiny_skia::Pixmap::new(1, 1).unwrap().encode_png().unwrap())
            .is_err()
    );
    let target = files.image_target(&path, &preferences).unwrap();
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
                .image_target(&temp.path(invalid), &preferences)
                .is_err()
        );
    }
}
