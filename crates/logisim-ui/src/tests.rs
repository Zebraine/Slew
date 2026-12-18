use super::*;
use logisim_editor::{
    Camera, Editor, Font, FontFamily, PointF, RectF, Rgba8, Settings, ThemeMode, Vec2F,
    drawing::{ArtworkContrast, Viewport},
    scene::*,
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
    let sink = GpuiCanvasSink::new(1.25);
    for name in [
        "agent/counter.lrs",
        "agent/register-file.lrs",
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
fn signed_rotated_ink_matches_exact_export_extents() {
    let sink = GpuiCanvasSink::new(1.5);
    let mut label = TextOp::new(
        PointF::new(150., 150.),
        Align::Center,
        "j简体中文\nƒj",
        Font {
            size: 24.,
            family: FontFamily::Serif,
            italic: true,
            bold: true,
        },
        Rgba8::new(20, 40, 90, 175),
    );
    label.bold_offset = 1.;
    let view = rect(0., 0., 300., 300.);
    let mut original = None;
    let mut text = text::TextSystem::new(Default::default());
    for rotation in [
        Rotation::Zero,
        Rotation::Clockwise,
        Rotation::Half,
        Rotation::CounterClockwise,
    ] {
        label.rotation = rotation;
        let metrics = sink.measure(&label);
        let out = export::render(&sink, view, &[DrawOp::Text(label.clone())]).unwrap();
        let mut bounds = RectF::EMPTY;
        let mut alphas = Vec::new();
        for (i, p) in out.pixels().iter().enumerate() {
            if p.alpha() != 0 {
                let v = Vec2F::new((i % 450) as f32, (i / 450) as f32);
                bounds.extend_with((v / 1.5).to_point());
                bounds.extend_with(((v + Vec2F::splat(1.)) / 1.5).to_point());
                alphas.push(p.alpha());
            }
        }
        // Canonical ink scales continuously. The exact output also includes
        // the raster's fractional edge coverage and integer pixel placement.
        let exact = text.label(&label, 1.5, text::RasterMode::Exact).unwrap();
        let (offset, bitmap) = &exact.tiles[0];
        let origin = label.origin(metrics.size).to_vec() * 1.5;
        let min = (Vec2F::new(origin.x.round(), origin.y.round()) + *offset) / 1.5;
        let (w, h) = bitmap.rgba.dimensions();
        let max = min + Vec2F::new(w as f32, h as f32) / 1.5;
        assert!((bounds.min.to_vec() - min).length() < 0.001);
        assert!((bounds.max.to_vec() - max).length() < 0.001);
        assert!((bounds.min - metrics.ink.min).length() < 2.);
        assert!((bounds.max - metrics.ink.max).length() < 2.);
        alphas.sort_unstable();
        assert_eq!(alphas.last(), Some(&175));
        assert!(alphas.len() > 800);
        assert_eq!(original.get_or_insert_with(|| alphas.clone()), &alphas);
        if rotation == Rotation::Clockwise {
            assert!(metrics.ink.min.x < label.origin(metrics.size).x)
        }
    }
    label.text = "   ".into();
    assert_eq!(sink.measure(&label).ink.width(), 0.);
}

#[test]
fn dashes_clips_and_device_pixel_rim() {
    let sink = GpuiCanvasSink::new(2.);
    let view = rect(-10., -10., 70., 70.);
    let mut ops = vec![
        DrawOp::PushClip(rect(0., 0., 50., 50.)),
        DrawOp::PushClip(rect(-5., -5., 45., 25.)),
    ];
    for (y, dash) in [
        (5., DashPattern::Error),
        (10., DashPattern::WidthMismatch),
        (21., DashPattern::Error),
    ] {
        ops.push(DrawOp::Line {
            points: [PointF::new(0., y), PointF::new(55., y)],
            stroke: Stroke {
                dash: Some(dash),
                ..Stroke::new(2., Rgba8::WHITE)
            },
        })
    }
    let rim = ArtworkContrast::new(ThemeMode::Dark.palette(), 2., true)
        .unwrap()
        .edge;
    ops.extend([
        DrawOp::PopClip,
        DrawOp::Rect {
            rect: rect(-2., 30., 20., 10.),
            radius: 0.,
            fill: Rgba8::TRANSPARENT,
            stroke: Stroke {
                placement: Placement::Outside,
                ..rim
            },
        },
        DrawOp::PopClip,
    ]);
    let pix = export::render(&sink, view, &ops).unwrap();
    let on = |x: i32, y: i32| pix.pixel((x + 20) as u32, (y + 20) as u32).unwrap().alpha() > 0;
    for x in 0..110 {
        assert_eq!(on(x, 10), x < 80 && x % 16 < 10);
        assert_eq!(
            on(x, 20),
            x < 80 && (x % 34 < 18 || (24..28).contains(&(x % 34)))
        );
        assert!(!on(x, 42));
    }
    assert!(on(36, 68) && !on(37, 68) && !on(35, 68));
    assert!(!on(-2, 59) && on(1, 59));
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
    let mut cache = raster::RasterCache::default();
    let mut textures = Vec::new();
    let drops = raster::ImageDrops::default();
    for _ in 0..2 {
        cache.draw(&op, view, 1.5, |_, b| textures.push(b.texture(&drops)));
    }
    assert!(Arc::ptr_eq(&textures[0], &textures[1]));
    assert_eq!(
        &textures[0].as_bytes(0).unwrap()[..8],
        &[0, 255, 255, 115, 0, 255, 255, 115]
    );
}

#[test]
fn oversized_exports_and_unbalanced_clips_are_rejected() {
    let sink = GpuiCanvasSink::new(1.);
    for side in [0., -1., 8000., f32::INFINITY, f32::NAN] {
        assert!(export::render(&sink, rect(0., 0., side, side), &[]).is_err());
    }
    assert!(export::supported(32_768, 1_024));
    assert!(!export::supported(32_769, 1));
    assert!(!export::supported(32_768, 1_025));
    let area = rect(0., 0., 1., 1.);
    assert!(export::render(&sink, area, &[DrawOp::PopClip]).is_err());
    assert!(export::render(&sink, area, &[DrawOp::PushClip(area)]).is_err());
}

#[test]
fn vectors_and_grid_keep_straight_alpha_and_scene_order() {
    let sink = GpuiCanvasSink::new(1.);
    let view = rect(10., 10., 100., 80.);
    let ink = Rgba8::new(255, 0, 0, 128);
    let stroke = Stroke::new(2., Rgba8::WHITE);
    let pt = PointF::new;
    sink.emit(DrawOp::Grid(GridDots {
        viewport: view,
        first: pt(12.5, 12.5),
        spacing: 10.,
        color: Rgba8::WHITE,
    }));
    sink.emit(DrawOp::Rect {
        rect: rect(20., 20., 20., 20.),
        fill: ink,
        radius: 8.,
        stroke: Stroke::default(),
    });
    sink.emit(DrawOp::Ellipse {
        center: pt(60., 30.),
        radii: Vec2F::new(14., 6.),
        fill: ink,
        stroke,
    });
    sink.emit(DrawOp::Circle {
        center: pt(90., 30.),
        radius: 8.,
        fill: ink,
        stroke,
    });
    sink.emit(DrawOp::convex_polygon(
        vec![pt(20., 50.), pt(40., 50.), pt(30., 70.)],
        ink,
        stroke,
    ));
    sink.emit(DrawOp::Triangles {
        points: vec![pt(50., 50.), pt(70., 50.), pt(70., 70.), pt(50., 70.)],
        indices: vec![[0, 1, 2], [0, 2, 3]],
        fill: ink,
    });
    sink.emit(DrawOp::closed_line(
        vec![pt(80., 50.), pt(100., 50.), pt(100., 70.), pt(80., 70.)],
        stroke,
    ));
    let scene = sink.take();
    let pixels = export::render(&sink, view, &scene).unwrap();
    assert_eq!(pixels.pixel(20, 20).unwrap().red(), 128);
    let png = export::png(&sink, view, &scene).unwrap();
    let image = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
        .unwrap()
        .to_rgba8();
    for (x, y) in [(20, 20), (50, 20), (80, 20), (20, 46), (50, 50)] {
        assert_eq!(image.get_pixel(x, y).0, [255, 0, 0, 128]);
    }
    assert_eq!(image.get_pixel(10, 10)[3], 0);
    assert_eq!(image.get_pixel(2, 2).0, [255; 4]);
    assert_eq!(image.get_pixel(70, 50).0, [255; 4]);
    assert_eq!(image.get_pixel(12, 12)[3], 255);
}

#[test]
fn cache_evicts_least_recently_used_by_cost_and_bounds_metadata() {
    let mut cache = raster::Cache::<_, _>::default();
    let limit = raster::budget::TEXT;
    cache.insert(1, 1, limit / 2);
    cache.insert(2, 2, limit - limit / 2);
    assert_eq!(*cache.get(&1).unwrap(), 1);
    cache.insert(3, 3, 1);
    assert!(cache.get(&2).is_none());
    assert!(cache.get(&1).is_some());
    cache.insert(4, 4, limit + 1);
    assert!(cache.get(&4).is_none());
    for i in 5..2054 {
        cache.insert(i, i, 0);
    }
    assert!(cache.get(&1).is_none());
    assert!(cache.get(&2053).is_some());
}

#[test]
fn text_cache_reuses_translations_and_preserves_every_turned_pixel() {
    let mut fonts = text::TextSystem::new(Default::default());
    let mut op = TextOp::new(
        PointF::new(50., 50.),
        Align::Center,
        "简体中文 jW",
        Font::proportional(20.),
        Rgba8::new(10, 40, 90, 255),
    );
    let ink = fonts.label(&op, 1., text::RasterMode::Live).unwrap();
    let bitmap = &ink.tiles[0].1;
    let drops = raster::ImageDrops::default();
    let bgra = bitmap.texture(&drops);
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
    assert!(Arc::ptr_eq(
        &bgra,
        &fonts.label(&op, 1., text::RasterMode::Live).unwrap().tiles[0]
            .1
            .texture(&drops)
    ));
    assert!(!Arc::ptr_eq(
        &bgra,
        &fonts.label(&op, 1.5, text::RasterMode::Live).unwrap().tiles[0]
            .1
            .texture(&drops)
    ));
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
            fonts.label(&op, 1., text::RasterMode::Live).unwrap().tiles[0]
                .1
                .rgba,
            expected
        );
    }
    op.text = "简体中文".repeat(32);
    let long = fonts.label(&op, 1., text::RasterMode::Live).unwrap();
    assert!(long.tiles.len() > 1);
    assert!(long.tiles.iter().all(|(_, b)| b.rgba.height() <= 1024));
}

#[test]
fn component_selection_and_placement_ghost_use_the_live_editor_scene() {
    use logisim_core::{Kind, Point};
    use logisim_editor::{editor::Tool, input::CanvasInput};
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
    use logisim_editor::{ColorScheme, theme::ColorSlot};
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

    use logisim_core::Point;
    let wire = m
        .editor
        .session
        .circuit
        .add_wire(Point::new(-10, 0), Point::new(10, 0))
        .unwrap();
    m.editor.simulation.view.wires.insert(
        wire,
        Arc::new(logisim_editor::SignalView {
            text: "1".into(),
            binary: "1".into(),
            tone: logisim_editor::SignalTone::High,
        }),
    );
    m.preview_color(ColorSlot::SignalHigh, [255, 99, 45]);
    let high = render(&m);
    assert_eq!(high.pixel(20, 24).unwrap().red(), 255);
    assert_eq!(high.pixel(20, 24).unwrap().green(), 99);
}
