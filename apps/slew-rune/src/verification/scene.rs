//! Scene and PNG contracts shared with the native drawing surface.
#![forbid(unsafe_code)]
use super::*;
use slew_app::WorkspaceState;
use slew_editor::{Camera, Font, PointF, RectF, Rgba8, Vec2F, drawing::Viewport, scene::*};
use slew_render::{SceneSink, cpu as export, text::RasterMode};
use std::{rc::Rc, sync::Arc};

fn rect(x: f32, y: f32, w: f32, h: f32) -> RectF {
    RectF::from_min_size(PointF::new(x, y), Vec2F::new(w, h))
}

#[test]
fn native_examples_replay_identically_with_warm_caches_in_both_themes() {
    for name in [
        "cli/counter.lrs",
        "cli/register-file.lrs",
        "course/single-cycle.lrs",
        "course/redirect-pipeline.lrs",
        "game/game.lrs",
    ] {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples")
            .join(name);
        let mut w = TestWindow::open(path.canonicalize().unwrap());
        let m = &mut w.rt.state.m;
        let snapshot = &m.editor.simulation.view;
        assert!(!snapshot.wires.is_empty() || !snapshot.ports.is_empty());
        if name.contains("register-file") {
            assert!(!snapshot.plugin_graphics.is_empty());
        }
        let scene = SceneSink::with_fonts(1.25, w.rt.state.fonts.clone());
        let mut preview = slew_app::dialogs::ExportPreview::new(Camera::default(), false);
        let area = rect(-14., 3., 880., 540.);
        preview.rect.set(area);
        m.editor.fit(&mut preview.camera, area.size());
        let mut previous = None;
        for theme in [ThemeMode::Light, ThemeMode::Dark] {
            m.settings.theme = theme;
            m.settings.show_origin_marker = false;
            let render = || {
                crate::canvas::record_preview(&scene, m, &preview);
                let ops = scene.take();
                assert!(ops.iter().any(|op| matches!(op, DrawOp::Text(_))));
                export::png(&scene, area, &ops).unwrap()
            };
            let png = render();
            assert!(png == render(), "{name} {theme:?}");
            let image = image::load_from_memory(&png).unwrap().into_rgba8();
            assert_eq!(image.dimensions(), (1100, 675));
            assert!(
                image
                    .pixels()
                    .filter(|p| *p != image.get_pixel(0, 0))
                    .count()
                    > 500
            );
            assert!(previous.replace(png.clone()).is_none_or(|old| old != png));
        }
        w.close();
    }
}

#[test]
fn nearest_raster_rotation_tint_and_same_revision_replacement() {
    let sink = SceneSink::new(1.5);
    let view = rect(0., 0., 8., 8.);
    let mut op = ImageOp {
        component: 7,
        image: Arc::new(PluginRaster {
            revision: 8,
            width: 2,
            height: 1,
            bounds: [[0, 0], [8, 8]],
            pixels: vec![255, 0, 0, 255, 0, 0, 255, 255],
        }),
        corners: [
            view.left_top(),
            view.right_top(),
            view.right_bottom(),
            view.left_bottom(),
        ],
        tint: Rgba8::WHITE,
    };
    let draw =
        |image: &ImageOp| export::render(&sink, view, &[DrawOp::Image(image.clone())]).unwrap();
    for turn in 0..4 {
        let pix = draw(&op);
        for y in 0..12 {
            for x in 0..12 {
                let red = [x < 6, y < 6, x >= 6, y >= 6][turn];
                let p = pix.pixel(x, y).unwrap();
                assert_eq!(
                    (p.red(), p.blue(), p.alpha()),
                    if red { (255, 0, 255) } else { (0, 255, 255) }
                );
            }
        }
        op.corners.rotate_left(1);
    }
    op.tint = Rgba8::WHITE.opacity(0.45);
    assert_eq!(draw(&op).pixel(0, 0).unwrap().alpha(), 115);
    Arc::make_mut(&mut op.image).pixels[1] = 255;
    assert_eq!(draw(&op).pixel(0, 0).unwrap().green(), 115);
}

#[test]
fn text_cache_reuses_translations_and_preserves_every_turned_pixel() {
    let sink = SceneSink::new(1.);
    let mut op = TextOp::new(
        PointF::new(50., 50.),
        Align::Center,
        "简体中文 jW",
        Font::proportional(20.),
        Rgba8::new(10, 40, 90, 255),
    );
    let ink = sink.label(&op, RasterMode::Live).unwrap();
    let bitmap = &ink.tiles[0].1;
    let tile = |op| sink.label(op, RasterMode::Live).unwrap().tiles[0].1.clone();
    op.anchor.x += 10.;
    op.align = Align::LeftBottom;
    assert!(Rc::ptr_eq(bitmap, &tile(&op)));
    sink.set_scale(1.5);
    assert!(!Rc::ptr_eq(bitmap, &tile(&op)));
    sink.set_scale(1.);
    for (turn, expected) in [
        (Rotation::Clockwise, image::imageops::rotate90(&bitmap.rgba)),
        (Rotation::Half, image::imageops::rotate180(&bitmap.rgba)),
        (
            Rotation::CounterClockwise,
            image::imageops::rotate270(&bitmap.rgba),
        ),
    ] {
        op.rotation = turn;
        assert_eq!(
            sink.label(&op, RasterMode::Live).unwrap().tiles[0].1.rgba,
            expected
        );
    }
    op.text = "简体中文".repeat(32);
    let long = sink.label(&op, RasterMode::Live).unwrap();
    assert!(long.tiles.len() > 1);
    assert!(long.tiles.iter().all(|(_, b)| b.rgba.height() <= 1024));
}

#[test]
fn component_selection_and_placement_ghost_use_the_live_editor_scene() {
    use slew_core::{Kind, Point};
    use slew_editor::{editor::Tool, input::CanvasInput};
    let sink = SceneSink::new(1.);
    let mut m = WorkspaceState::default();
    let mut input = CanvasInput {
        rect: rect(0., 0., 500., 500.),
        pointer: Some(PointF::new(124., 124.)),
        hovered: true,
        ..Default::default()
    };
    let viewport = Viewport {
        camera: input.camera,
        rect: input.rect,
    };
    m.editor.set_tool(Tool::Place(Kind::Constant));
    sink.circuit(&m.editor, &m.settings, viewport, Some(&input));
    assert!(
        sink.take()
            .iter()
            .any(|op| matches!(op,DrawOp::Path{stroke,..} if stroke.color.a<255))
    );
    assert!(m.editor.session.circuit.components.is_empty());
    input.clicked = true;
    m.interact(&input);
    let comp = &m.editor.session.circuit.components[0];
    assert_eq!(comp.position, Point::new(100, 100));
    let id = comp.id;
    m.editor.set_tool(Tool::Select);
    input.pointer = Some(viewport.screen(Point::new(80, 100)));
    m.interact(&input);
    assert!(m.editor.session.selection.contains(&id));
    sink.circuit(&m.editor, &m.settings, viewport, Some(&input));
    assert!(
        sink.take()
            .iter()
            .any(|op| matches!(op,DrawOp::Rect{stroke,..} if stroke.placement==Placement::Outside))
    );
}

#[test]
fn preview_changes_the_live_scene_and_cpu_export_before_preferences_commit() {
    use slew_editor::{ColorScheme, theme::ColorSlot};
    let mut m = WorkspaceState::default();
    m.settings.color_scheme = ColorScheme::Nord;
    m.settings.show_origin_marker = false;
    let viewport = Viewport {
        camera: Camera::default(),
        rect: rect(0., 0., 48., 48.),
    };
    let sink = SceneSink::new(1.);
    let render = |m: &WorkspaceState| {
        sink.circuit(&m.editor, &m.display_settings(), viewport, None);
        let scene = sink.take();
        let preview = export::render(&sink, viewport.rect, &scene).unwrap();
        let png = export::png(&sink, viewport.rect, &scene).unwrap();
        assert_eq!(
            preview.data(),
            image::load_from_memory(&png).unwrap().to_rgba8().as_raw()
        );
        preview
    };
    let original = render(&m);
    assert_eq!(&original.data()[4 * 49..4 * 50], &[236, 239, 244, 255]);
    m.preview_color(ColorSlot::Canvas, [10, 20, 30]);
    assert_eq!(m.settings.colors().canvas, None);
    let preview = render(&m);
    assert_eq!(&preview.data()[4 * 49..4 * 50], &[10, 20, 30, 255]);
    m.finish_color(true);
    assert_eq!(m.settings.colors().canvas, Some([10, 20, 30]));
    m.preview_color(ColorSlot::Grid, [255, 0, 0]);
    assert_ne!(preview.data(), render(&m).data());
    m.finish_color(false);
    assert_eq!(preview.data(), render(&m).data());

    use slew_core::Point;
    let wire = m
        .editor
        .session
        .circuit
        .add_wire(Point::new(-10, 0), Point::new(10, 0))
        .unwrap();
    m.editor.simulation.view.wires.insert(
        wire,
        Arc::new(slew_editor::SignalView {
            text: "1".into(),
            binary: "1".into(),
            tone: slew_editor::SignalTone::High,
        }),
    );
    m.preview_color(ColorSlot::SignalHigh, [255, 99, 45]);
    let high = render(&m);
    assert_eq!(high.pixel(20, 24).unwrap().red(), 255);
    assert_eq!(high.pixel(20, 24).unwrap().green(), 99);
}
