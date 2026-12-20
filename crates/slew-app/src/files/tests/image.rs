use super::*;

#[test]
fn renderer_failure_reports_error_before_path_selection() {
    let mut h = Harness::default();
    h.files
        .request(FileAction::ExportImage, &mut h.ws, &mut h.sim);
    assert!(matches!(h.files.dialog, Some(Dialog::ExportPreview(None))));
    let preview = h.files.dialog.take().unwrap();
    h.files.respond_to_image(
        preview,
        Response::Captured(Err("renderer failed".into())),
        &h.preferences,
        "main",
    );
    assert!(
        matches!(&h.files.dialog, Some(Dialog::ImageMessage { title: "Image export failed", body }) if body.contains("renderer"))
    );
    assert!(!h.files.suspends_simulation() && !h.files.present(&h.ws).dirty);
}
