use super::*;
use crate::tests::support::Temp;
use std::fs;

#[test]
fn print_preview_cancels_and_reports_a_failed_cpu_render() {
    let mut h = Harness::default();
    let original = h.ws.project().clone();
    h.frame();
    h.files.request(FileAction::Print, &mut h.ws, &mut h.sim);
    assert!(h.visible("Print Preview"));
    h.key("escape");
    assert!(!h.files.busy());
    h.files.preview(Err("renderer failed".into()));
    assert!(
        matches!(&h.files.dialog, Some(Dialog::ImageMessage { title: "Print failed", body }) if body.contains("renderer"))
    );
    assert!(!h.files.suspends_simulation() && !h.files.present(&h.ws).dirty);
    assert_eq!(h.ws.project(), &original);
}

#[test]
fn renderer_failure_reports_error_without_replacing_existing_file() {
    let temp = Temp::new();
    let path = temp.path("chosen.png");
    fs::write(&path, b"original").unwrap();
    let mut h = Harness::default();
    h.files
        .request(FileAction::ExportImage, &mut h.ws, &mut h.sim);
    let picker = h.files.dialog.take().unwrap();
    h.files
        .respond_to_image(picker, Response::Pick(path.clone()), &h.preferences);
    let confirm = h.files.dialog.take().unwrap();
    h.files
        .respond_to_image(confirm, Response::Replace, &h.preferences);
    let Some(capture::Target::Export(target)) = h.files.capture.take() else {
        panic!("missing capture")
    };
    h.files.exported(target, Err("renderer failed".into()));
    assert!(
        matches!(h.files.dialog,Some(Dialog::ImageMessage{title:"Image export failed",ref body}) if body.contains("renderer") && body.contains("chosen.png"))
    );
    assert_eq!(fs::read(&path).unwrap(), b"original");
    assert!(!h.files.present(&h.ws).dirty);
}

#[test]
fn png_picker_filters_extends_and_rejects_names_and_localizes_the_controls() {
    use logisim_editor::{Language, ThemeMode, i18n::with_language};
    let dir = Temp::new();
    fs::write(dir.path("visible.PNG"), []).unwrap();
    fs::write(dir.path("hidden.circ"), []).unwrap();
    for language in Language::ALL {
        for theme in [ThemeMode::Light, ThemeMode::Dark] {
            for size in [(720., 480.), (1200., 820.)] {
                let mut h = Harness {
                    size,
                    ..Default::default()
                };
                h.ws.apply_settings(logisim_editor::Settings {
                    language,
                    theme,
                    ..Default::default()
                });
                h.files.directory.clone_from(&dir.0);
                let t = |key| with_language(language, || tr(key));
                h.click(t("File"));
                h.click(t("Export Image…"));
                for label in ["visible.PNG", "circuit.png", t("Cancel"), t("Save")] {
                    assert!(h.in_window(label))
                }
                assert!(!h.visible("hidden.circ"));
                h.filename("wrong.jpg");
                h.click(t("Save"));
                assert!(h.visible(t("Choose a .png image file.")));
                assert!(!h.files.capturing_image());
                h.click(t("Cancel"));
                assert!(!h.files.busy() && !h.files.present(&h.ws).dirty);
                h.files
                    .request(FileAction::ExportImage, &mut h.ws, &mut h.sim);
                h.filename("added");
                h.click(t("Save"));
                let path = dir.path("added.png");
                assert!(::image::open(&path).is_ok());
                fs::remove_file(path).unwrap();
            }
        }
    }
}
