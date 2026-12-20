use super::*;
use crate::gpu::{ImageDrops, bitmap_texture};
use slew_editor::{
    Camera, Editor, Font, PointF, RectF, Rgba8, Settings, ThemeMode, Vec2F, drawing::Viewport,
    scene::*,
};
use slew_render::{
    SceneSink,
    raster::RasterCache,
    text::{Fonts, RasterMode},
};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
    sync::Arc,
};

fn rect(x: f32, y: f32, w: f32, h: f32) -> RectF {
    RectF::from_min_size(PointF::new(x, y), Vec2F::new(w, h))
}

fn hash(bytes: &[u8]) -> u64 {
    let mut hash = DefaultHasher::new();
    bytes.hash(&mut hash);
    hash.finish()
}

#[test]
fn repository_circuits_replay_deterministically_for_png_export() {
    let fonts = Fonts::default();
    let sink = GpuiCanvasSink::with_fonts(1.25, fonts.clone());
    let direct = SceneSink::with_fonts(1.25, fonts);
    for name in [
        "cli/counter.lrs",
        "cli/register-file.lrs",
        "course/single-cycle.lrs",
        "course/redirect-pipeline.lrs",
        "game/game.lrs",
    ] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples")
            .join(name);
        let (project, plugins) = support::load(&path).unwrap();
        let mut sim = support::simulation(&project, plugins);
        let snapshot = support::snapshot(&project, &mut sim);
        assert!(!snapshot.wires.is_empty() || !snapshot.ports.is_empty());
        if name.contains("register-file") {
            assert!(!snapshot.plugin_graphics.is_empty())
        }
        let mut editor: Editor = Editor::new(project, Settings::default());
        editor.simulation.view = snapshot;
        let mut viewport = Viewport {
            camera: Camera::default(),
            rect: rect(-14., 3., 880., 540.),
        };
        editor.fit(&mut viewport.camera, viewport.rect.size());
        let mut previous = None;
        for theme in [ThemeMode::Light, ThemeMode::Dark] {
            let settings = Settings {
                theme,
                show_grid: false,
                show_origin_marker: false,
                ..Default::default()
            };
            sink.circuit(&editor, &settings, viewport, None);
            let scene = sink.take();
            direct.circuit(&editor, &settings, viewport, None);
            assert_eq!(scene, direct.take(), "{name} {theme:?}");
            assert!(scene.iter().any(|op| matches!(op, DrawOp::Text(_))));
            let png = export::png(&sink, viewport.rect, &scene).unwrap();
            let image = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
                .unwrap()
                .to_rgba8();
            assert_eq!(image.dimensions(), (1100, 675));
            let bg = theme.palette().canvas;
            assert!(
                image
                    .pixels()
                    .filter(|p| p.0 != [bg.r, bg.g, bg.b, 255])
                    .count()
                    > 500
            );
            // Re-emit with a warm CircuitCache, including culling.
            sink.circuit(&editor, &settings, viewport, None);
            let repeated = export::png(&sink, viewport.rect, &sink.take()).unwrap();
            assert_eq!(hash(&png), hash(&repeated), "{name}");
            assert!(
                previous
                    .replace(hash(&png))
                    .is_none_or(|old| old != hash(&png))
            );
            println!("{name} {theme:?} {:016x}", hash(&png));
        }
    }
}

#[test]
fn nearest_raster_rotation_tint_and_same_revision_replacement() {
    let sink = GpuiCanvasSink::new(1.5);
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
    let mut cache = RasterCache::default();
    let mut textures = Vec::new();
    let drops = ImageDrops::default();
    for _ in 0..2 {
        cache.draw(&op, view, 1.5, |_, b| {
            textures.push(bitmap_texture(b, &drops))
        });
    }
    assert!(Arc::ptr_eq(&textures[0], &textures[1]));
    assert_eq!(
        &textures[0].as_bytes(0).unwrap()[..8],
        &[0, 255, 255, 115, 0, 255, 255, 115]
    );
}

#[test]
fn text_cache_reuses_translations_and_preserves_every_turned_pixel() {
    let sink = GpuiCanvasSink::new(1.);
    let mut op = TextOp::new(
        PointF::new(50., 50.),
        Align::Center,
        "简体中文 jW",
        Font::proportional(20.),
        Rgba8::new(10, 40, 90, 255),
    );
    let ink = sink.scene.label(&op, RasterMode::Live).unwrap();
    let bitmap = &ink.tiles[0].1;
    let drops = ImageDrops::default();
    let bgra = bitmap_texture(bitmap, &drops);
    let p = bgra
        .as_bytes(0)
        .unwrap()
        .as_chunks::<4>()
        .0
        .iter()
        .find(|p| p[3] != 0)
        .unwrap();
    assert_eq!(&p[..3], &[90, 40, 10]);
    op.anchor.x += 10.;
    op.align = Align::LeftBottom;
    let texture = |op| {
        let ink = sink.scene.label(op, RasterMode::Live).unwrap();
        bitmap_texture(&ink.tiles[0].1, &drops)
    };
    assert!(Arc::ptr_eq(&bgra, &texture(&op)));
    sink.set_scale(1.5);
    assert!(!Arc::ptr_eq(&bgra, &texture(&op)));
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
            sink.scene.label(&op, RasterMode::Live).unwrap().tiles[0]
                .1
                .rgba,
            expected
        );
    }
    op.text = "简体中文".repeat(32);
    let long = sink.scene.label(&op, RasterMode::Live).unwrap();
    assert!(long.tiles.len() > 1);
    assert!(long.tiles.iter().all(|(_, b)| b.rgba.height() <= 1024));
}

#[test]
fn component_selection_and_placement_ghost_use_the_live_editor_scene() {
    use slew_core::{Kind, Point};
    use slew_editor::{editor::Tool, input::CanvasInput};
    let sink = GpuiCanvasSink::new(1.);
    let mut m = CanvasModel::default();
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
    let mut m = CanvasModel::default();
    m.settings.color_scheme = ColorScheme::Nord;
    m.settings.show_origin_marker = false;
    let viewport = Viewport {
        camera: Camera::default(),
        rect: rect(0., 0., 48., 48.),
    };
    let sink = GpuiCanvasSink::new(1.);
    let render = |m: &CanvasModel| {
        sink.circuit(&m.editor, &m.display_settings(), viewport, None);
        let scene = sink.take();
        let preview = export::render(&sink, viewport.rect, &scene).unwrap();
        let png = export::png(&sink, viewport.rect, &scene).unwrap();
        assert_eq!(
            preview.data(),
            tiny_skia::Pixmap::decode_png(&png).unwrap().data()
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
