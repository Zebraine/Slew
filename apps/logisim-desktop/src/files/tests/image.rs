use super::*;
use crate::tests::support::Temp;
use std::fs;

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
                for label in [
                    "export-frame",
                    t("Export scale"),
                    t("Show grid"),
                    t("Choose Path…"),
                ] {
                    assert!(h.in_window(label), "{label}");
                }
                assert!(!h.visible("visible.PNG"));
                h.click(t("Choose Path…"));
                for label in ["visible.PNG", "main.png", t("Cancel"), t("Save")] {
                    assert!(h.in_window(label))
                }
                assert!(!h.visible("hidden.circ"));
                h.filename("wrong.jpg");
                h.click(t("Save"));
                assert!(h.visible(t("Choose a .png image file.")));
                assert!(matches!(h.files.dialog, Some(Dialog::ImagePicker { .. })));
                h.click(t("Cancel"));
                assert!(h.visible("export-frame"));
                h.key("escape");
                assert!(!h.files.busy() && !h.files.present(&h.ws).dirty);
            }
        }
    }
}

#[test]
fn png_export_confirms_before_writing_and_atomically_replaces_only_the_chosen_target() {
    let temp = Temp::new();
    let path = temp.path("chosen.PNG");
    let mut h = Harness::default();
    h.files.directory.clone_from(&temp.0);
    fs::write(&path, b"previous image").unwrap();
    let pick = |h: &mut Harness| {
        h.click("File");
        h.click("Export Image…");
        assert!(!h.files.suspends_simulation());
        h.click("Choose Path…");
        h.filename("chosen.PNG");
        h.click("Save");
        assert!(matches!(h.files.dialog, Some(Dialog::ReplaceImage { .. })));
        assert_eq!(fs::read(&path).unwrap(), b"previous image");
    };
    pick(&mut h);
    h.click("Cancel");
    assert!(!h.files.busy());
    assert_eq!(fs::read(&path).unwrap(), b"previous image");
    pick(&mut h);
    let Some(Dialog::ReplaceImage { png, .. }) = &h.files.dialog else {
        unreachable!()
    };
    let expected = png.clone();
    h.click("Replace");
    assert_eq!(fs::read(&path).unwrap(), expected);
    assert!(::image::open(&path).is_ok());
    assert!(h.ws.recent().is_empty() && !h.files.present(&h.ws).dirty);
}

#[test]
fn framed_png_keeps_custom_scale_grid_and_camera_across_picker_cancel() {
    use logisim_core::{Circuit, Point as GridPoint};
    use logisim_editor::{Settings, theme::ColorSlot};
    let temp = Temp::new();
    let mut h = Harness::default();
    h.files.directory.clone_from(&temp.0);
    let mut circuit = Circuit::default();
    circuit.add_wire(GridPoint::new(200, 100), GridPoint::new(350, 100));
    h.ws.replace_circuit(circuit);
    let mut settings = Settings {
        show_grid: true,
        show_origin_marker: false,
        show_connection_markers: false,
        ..Default::default()
    };
    settings
        .colors_mut()
        .set(ColorSlot::Canvas, Some([12, 34, 56]));
    h.ws.apply_settings(settings);
    h.click("File");
    h.click("Export Image…");
    h.click("Show grid");
    h.click("export-zoom");
    h.filename("125");
    h.key("enter");
    let at = h.position("export-frame");
    let pan = point(px(35.), px(66.));
    h.interact(|cx| {
        use gpui::MouseButton::Left;
        cx.simulate_mouse_down(at, Left, Modifiers::none());
        cx.simulate_mouse_move(at + pan, Some(Left), Modifiers::none());
        cx.simulate_mouse_up(at + pan, Left, Modifiers::none());
    });
    h.click("2×");
    assert!(h.visible("1800 × 1060 px"));
    h.click("export-scale");
    h.filename("1.5");
    h.key("enter");
    let frame = h.interact(|cx| cx.debug_bounds("export-frame").unwrap());
    let dimensions = (
        (f32::from(frame.size.width) * 1.5).ceil() as u32,
        (f32::from(frame.size.height) * 1.5).ceil() as u32,
    );
    h.click("Choose Path…");
    let Some(Dialog::ImagePicker { preview, png, .. }) = &h.files.dialog else {
        panic!("expected picker")
    };
    let v = preview.viewport();
    let first = png.clone();
    assert_eq!(v.camera.zoom, 1.25);
    h.key("escape");
    assert!(h.visible("export-frame"));
    h.click("Choose Path…");
    let Some(Dialog::ImagePicker { preview, png, .. }) = &h.files.dialog else {
        panic!("expected picker")
    };
    assert_eq!(preview.viewport().camera.offset, v.camera.offset);
    assert!(*png == first);
    h.filename("framed");
    // Later model changes cannot affect a captured image.
    assert_eq!(h.ws.settings, settings);
    h.ws.apply_settings(Settings::default());
    h.click("Save");
    let path = temp.path("framed.png");
    assert_eq!(fs::read(&path).unwrap(), first);
    let image = ::image::open(&path).unwrap().into_rgba8();
    assert_eq!(image.dimensions(), dimensions);
    let wire = (v.screen(GridPoint::new(270, 100)) - v.rect.min) * 1.5;
    assert_ne!(image[(wire.x as u32, wire.y as u32)].0, [12, 34, 56, 255]);
    // Every pixel outside the horizontal wire band is the custom canvas
    // color, even at the grid points of the original document view.
    assert!(
        image
            .enumerate_pixels()
            .all(|(_, y, p)| (y as f32 - wire.y).abs() < 5. || p.0 == [12, 34, 56, 255])
    );
}
