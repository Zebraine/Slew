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

use crate::dialogs::{
    ExportPreview,
    preview::{InvalidSize, Op, Preset, Side},
};
use slew_editor::{Camera, PointF, RectF, Vec2F, drawing::Viewport, geometry::ZoomEvent};
use slew_render::export::{ExportError, OutputSize, SizeError};

fn preview(m: &Workspace, physical: [u32; 2]) -> ExportPreview {
    let view = Viewport {
        camera: Camera {
            zoom: 1.,
            offset: Vec2F::ZERO,
        },
        rect: RectF::from_min_size(PointF::ZERO, Vec2F::new(320., 200.)),
    };
    let mut p = ExportPreview::capture(m, view, physical, 2., 44);
    p.resize_slot(Vec2F::new(240., 120.), 1.);
    p
}

#[test]
fn export_preview_and_png_apply_base_visibility() {
    use crate::workspace::Action;
    use slew_core::{Component, Kind, Point};
    let mut m = Workspace::default();
    let sink = slew_render::SceneSink::new(2.);
    let capture = |m: &Workspace| {
        let p = preview(m, [640, 400]);
        assert_eq!(p.policy.base_visibility, m.editor.base_visibility);
        let frame = p.frame().unwrap();
        let ops = p.scene().record_into(&sink, frame, p.policy).unwrap();
        let png = p
            .scene()
            .render(frame, p.policy, Default::default())
            .unwrap()
            .png()
            .unwrap();
        (ops, png)
    };
    let blank = capture(&m);
    for kind in [Kind::Text, Kind::Frame, Kind::Callout] {
        m.editor
            .session
            .circuit
            .add_component(Component::new(kind, Point::new(60, 60)));
        let (ops, png) = capture(&m);
        assert_ne!(ops, blank.0);
        assert_ne!(png, blank.1);
        m.apply_action(Action::ToggleBaseVisibility(kind));
        assert_eq!(capture(&m), blank);
    }
}

#[test]
fn resolution_drafts_are_bounded_before_proof_allocation() {
    let m = Workspace::default();
    let fonts = slew_render::text::Fonts::default();
    let mut p = preview(&m, [8192, 4097]);
    assert_eq!(
        p.resolution.size(),
        Err(InvalidSize::Limit(
            SizeError::PixelCountTooLarge,
            8192,
            4097
        ))
    );
    assert!(p.frame().is_none() && !p.ready());
    assert!(p.validate().unwrap_err().contains("33562624"));
    p.apply(Op::ChoosePath, false, &fonts);
    assert!(!p.encoding());
    p.edit_zoom("215");
    p.apply(Op::UseLargestSafeSize, false, &fonts);
    assert_eq!(p.frame().unwrap().zoom(), 2.15);
    let safe = OutputSize::largest_safe(8192, 4097).unwrap();
    assert_eq!(p.frame().unwrap().output(), safe);
    p.apply(Op::AspectLock, false, &fonts);
    p.edit_size(Side::Height, "4096");
    p.edit_size(Side::Width, "8192");
    let frame = p.frame().unwrap();
    assert_eq!(frame.output().dimensions(), (8192, 4096));
    p.resize_slot(Vec2F::splat(8000.), 2.);
    assert_eq!(frame, p.frame().unwrap());
    assert!(p.ready());
    for text in [
        "",
        " ",
        "-1",
        "+1",
        "0",
        "1.2",
        "1e3",
        "４",
        "4294967296",
        "32769",
        "8193",
    ] {
        p.edit_size(Side::Width, text);
        assert!(p.validate().is_err(), "{text}");
        assert_eq!(p.resolution.width_text, text);
        assert_eq!(p.frame(), Some(frame));
        assert!(!p.enabled(Op::ChoosePath));
    }
    assert!(!p.ready());
}

#[test]
fn presets_and_lock_preserve_contain_intent_and_half_up_rounding() {
    let m = Workspace::default();
    let fonts = slew_render::text::Fonts::default();
    let mut p = preview(&m, [640, 400]);
    let first = p.frame().unwrap();
    p.apply(Op::Preset(Preset::FullHd), false, &fonts);
    let hd = p.frame().unwrap();
    assert_eq!(hd.output().dimensions(), (1920, 1080));
    assert_eq!(hd.intent_span(), first.intent_span());
    assert_eq!(hd.zoom(), first.zoom());
    assert!((hd.visible_span()[0] - 200. * 16. / 9.).abs() < 1e-9);
    for _ in 0..5 {
        p.edit_size(Side::Width, "8");
        assert_eq!(p.resolution.height_text, "5");
        p.edit_size(Side::Height, "5");
        assert_eq!(p.resolution.width_text, "9");
        p.edit_size(Side::Width, "1920");
        assert_eq!(p.frame(), Some(hd));
    }
    for (preset, expected) in [
        (Preset::Hd720, (1280, 720)),
        (Preset::FullHd, (1920, 1080)),
        (Preset::Qhd, (2560, 1440)),
        (Preset::Uhd4k, (3840, 2160)),
    ] {
        p.apply(Op::Preset(preset), false, &fonts);
        assert_eq!(p.resolution.preset(), Some(preset));
        assert_eq!(p.frame().unwrap().output().dimensions(), expected);
    }
    p.edit_size(Side::Width, "1280");
    assert_eq!(p.resolution.preset(), Some(Preset::Hd720));
    p.apply(Op::AspectLock, false, &fonts);
    p.edit_size(Side::Height, "721");
    assert_eq!(p.resolution.preset(), None);
    p.edit_size(Side::Height, "720");
    assert_eq!(p.resolution.preset(), Some(Preset::Hd720));
    p.edit_size(Side::Height, "400");
    p.edit_size(Side::Width, "640");
    assert_eq!(p.frame(), Some(first));
    p.edit_size(Side::Width, "200");
    assert_eq!(p.frame().unwrap().visible_span(), [320., 640.]);
}

#[test]
fn framing_zoom_pan_and_inverted_wheel_use_the_file_rectangle() {
    let m = Workspace::default();
    let fonts = slew_render::text::Fonts::default();
    let mut p = preview(&m, [640, 400]);
    let first = p.frame().unwrap();
    for (text, z) in [("0.01%", 0.0001), ("20", 0.2), ("400", 4.), ("1000", 10.)] {
        p.edit_zoom(text);
        assert!(p.validate().is_ok());
        assert_eq!(p.frame().unwrap().zoom(), z);
    }
    for text in ["1000.1", "0.009", "-1", "NaN", "1e3", "", "0", "1,2"] {
        p.edit_zoom(text);
        assert!(p.validate().is_err());
        assert_eq!(p.frame().unwrap().zoom(), 10.);
    }
    p.apply(Op::MatchView, false, &fonts);
    assert_eq!(p.frame().unwrap(), first);
    let at = PointF::new(84.6, 45.25);
    let anchor = [100., 75.];
    assert!(!p.scroll(PointF::new(2., 10.), ZoomEvent::Lines(1.), false));
    assert!(!p.scroll(at, ZoomEvent::Pinch(0.), false));
    assert!(!p.scroll(at, ZoomEvent::Points(f32::INFINITY), false));
    assert!(p.scroll(at, ZoomEvent::Points(20.), true));
    let wheel = p.frame().unwrap();
    assert!((wheel.zoom() - 1. / 1.1_f64.sqrt()).abs() < 1e-12);
    for (x, y) in first
        .world_at(anchor)
        .into_iter()
        .zip(wheel.world_at(anchor))
    {
        assert!((x - y).abs() < 1e-5);
    }
    assert!(p.scroll(at, ZoomEvent::Pinch(1.5), true));
    assert_eq!(p.frame().unwrap().zoom(), wheel.zoom() * 1.5);
    p.apply(Op::Zoom(true), true, &fonts);
    assert_eq!(p.frame().unwrap().zoom(), wheel.zoom() * 3.);
    p.apply(Op::MatchView, false, &fonts);
    p.pan(Vec2F::new(1_400_000., 0.));
    let far = p.frame().unwrap();
    assert!(far.center()[0] < -1e6);
    assert_eq!(far.output(), first.output());
    p.edit_zoom("1000");
    assert_eq!(p.failure.as_deref(), Some(&ExportError::PrecisionLoss));
    p.apply(Op::Grid, false, &fonts);
    assert!(p.validate().is_err());
    assert_eq!(p.frame(), Some(far));
    p.pan(Vec2F::new(1e12, 0.));
    assert_eq!(p.failure.as_deref(), Some(&ExportError::PrecisionLoss));
    assert_eq!(p.frame(), Some(far));
    p.apply(Op::MatchView, false, &fonts);
    assert_eq!(p.frame(), Some(first));
}

#[test]
fn empty_tiny_and_huge_fit_have_nonzero_editable_zoom() {
    use slew_core::Point;
    let fonts = slew_render::text::Fonts::default();
    for half in [0, 5, 5_000_000] {
        let mut m = Workspace::default();
        if half > 0 {
            m.editor
                .session
                .circuit
                .add_wire(Point::new(-half, 0), Point::new(half, 0))
                .unwrap();
        }
        let mut p = preview(&m, [640, 400]);
        p.apply(Op::FitAll, false, &fonts);
        let fit = p.frame().unwrap();
        assert_eq!(fit.center(), [0., 0.]);
        if half == 0 {
            assert_eq!(fit.zoom(), 0.9);
        }
        if half == 5 {
            assert!(fit.zoom() > 4.);
        }
        if half > 5 {
            assert!(fit.zoom() < 0.0001);
        }
        let text = format!("{}%", p.zoom);
        p.edit_zoom(&text);
        assert!(p.validate().is_ok(), "{text}");
        assert!((p.frame().unwrap().zoom() / fit.zoom() - 1.).abs() < 0.0001);
    }
}

#[test]
fn document_and_protected_import_cannot_become_export_targets() {
    let temp = Temp::new();
    let mut ws = Workspace::default();
    let preferences = Preferences::at(Some(temp.path("preferences.json")), &mut ws);
    let mut files = Files::default();
    let original = temp.path("partial.png");
    let project = temp.path("document.png");
    for path in [&original, &project] {
        fs::write(path, b"original project").unwrap();
    }
    files.storage.path = Some(project.canonicalize().unwrap());
    files.storage.protected = Some(original.canonicalize().unwrap());
    for path in [&original, &project] {
        assert!(
            files
                .export_target(Mode::ExportImage, path, &preferences)
                .is_err()
        );
        assert_eq!(fs::read(path).unwrap(), b"original project");
    }
}

#[cfg(unix)]
#[test]
fn replacing_a_picker_alias_cannot_redirect_an_approved_write() {
    let temp = Temp::new();
    let mut ws = Workspace::default();
    let preferences = Preferences::at(Some(temp.path("preferences.json")), &mut ws);
    let files = Files::default();
    let alias = temp.path("link.png");
    let original = temp.path("before.png");
    let other = temp.path("after.png");
    fs::write(&original, b"before").unwrap();
    fs::write(&other, b"after").unwrap();
    std::os::unix::fs::symlink(&original, &alias).unwrap();
    let target = files
        .export_target(Mode::ExportImage, &alias, &preferences)
        .unwrap();
    fs::remove_file(&alias).unwrap();
    std::os::unix::fs::symlink(&other, &alias).unwrap();
    assert!(target.write(b"unapproved").is_err());
    assert_eq!(fs::read(original).unwrap(), b"before");
    assert_eq!(fs::read(other).unwrap(), b"after");
}
