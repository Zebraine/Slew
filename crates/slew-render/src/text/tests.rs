use super::*;
use slew_editor::{Font, PointF, Rgba8, scene::Align};

#[test]
fn circuit_switch_keeps_only_the_digit_template_and_font_inventory() {
    let mut text = TextSystem::new(Fonts::default());
    let label = TextOp::new(
        PointF::ZERO,
        Align::Center,
        "123",
        Font::monospace(12.),
        Rgba8::WHITE,
    );
    let ink = text.label(&label, 1., RasterMode::Live).unwrap();
    let layout = text.layout(&label);
    assert!(text.glyphs.bytes > 0);
    assert!(text.digits.get().is_some());
    text.clear_circuit_caches();
    assert_eq!(Rc::strong_count(&ink), 1);
    assert_eq!(Rc::strong_count(&layout), 1);
    assert_eq!(text.glyphs.bytes, 0);
    assert!(text.glyphs.swash.image_cache.is_empty());
    assert!(text.digits.get().is_some());
    text.clear_project_caches();
    assert!(text.digits.get().is_none());
}

#[test]
fn digit_strip_preserves_advanced_shaping_metrics_and_pixels() {
    let fonts = Fonts::default();
    let mut fast = TextSystem::new(fonts.clone());
    let mut full = TextSystem::new(fonts);
    assert!(full.digits.set(None).is_ok());
    for size in [9., 12., 16.5] {
        let op = TextOp::new(
            PointF::ZERO,
            Align::Center,
            "09AFafEX-5.0",
            Font::monospace(size),
            Rgba8::WHITE,
        );
        let ink = fast.label(&op, 1., RasterMode::Live).unwrap();
        assert!(fast.digits.get().is_some_and(Option::is_some));
        let reference = full.label(&op, 1., RasterMode::Live).unwrap();
        assert_eq!(ink.metrics(&op), reference.metrics(&op));
        assert_eq!(ink.tiles[0].1.rgba, reference.tiles[0].1.rgba);
        assert!(Rc::ptr_eq(
            &ink,
            &fast.label(&op, 1., RasterMode::Live).unwrap()
        ));
    }
}
#[test]
fn sinks_share_one_inventory_with_independent_fallback_warnings() {
    let fonts = Fonts::default();
    let mut sinks = std::array::from_fn::<_, 3, _>(|_| TextSystem::new(fonts.clone()));
    assert_eq!(Arc::strong_count(&fonts.system), 4);
    let label = TextOp::new(
        PointF::new(0., 0.),
        Align::Center,
        "中 Serif",
        Font {
            family: FontFamily::Serif,
            size: 20.,
            italic: false,
            bold: false,
        },
        Rgba8::new(0, 0, 0, 255),
    );
    let ink = sinks[0].label(&label, 1., RasterMode::Live).unwrap();
    assert!(!ink.tiles.is_empty());
    for sink in &mut sinks[1..] {
        assert_eq!(
            sink.label(&label, 1., RasterMode::Live)
                .unwrap()
                .geometry
                .ink,
            ink.geometry.ink
        );
    }
    let mut missing = TextSystem::new(Fonts {
        serif: false,
        ..fonts.clone()
    });
    let mut other = TextSystem::new(Fonts {
        serif: false,
        ..fonts
    });
    assert!(!missing.warned && !other.warned);
    let fallback = missing.label(&label, 1., RasterMode::Live).unwrap();
    assert!(missing.warned && !other.warned);
    let mut sans = label;
    sans.font.family = FontFamily::Proportional;
    assert_eq!(
        other
            .label(&sans, 1., RasterMode::Live)
            .unwrap()
            .geometry
            .ink,
        fallback.geometry.ink
    );
}

#[test]
fn zoom_scales_layout_and_glyph_origins_across_raster_levels() {
    let mut system = TextSystem::new(Fonts::default());
    for (text, font, turn, align) in [
        (
            "Zoom",
            Font::proportional(12.),
            Rotation::Zero,
            Align::Center,
        ),
        (
            "简体中文 jW\nƒj",
            Font {
                family: FontFamily::Serif,
                size: 12.,
                italic: true,
                bold: true,
            },
            Rotation::Clockwise,
            Align::RightCenter,
        ),
        (
            "09AF-5.0",
            Font::monospace(12.),
            Rotation::Half,
            Align::Center,
        ),
        (
            "中 Serif",
            Font::proportional(12.),
            Rotation::CounterClockwise,
            Align::RightCenter,
        ),
    ] {
        let mut op = TextOp::new(
            PointF::new(7.75, -3.125),
            align,
            text,
            font.clone(),
            Rgba8::WHITE,
        );
        op.rotation = turn;
        op.bold_offset = 0.5;
        let base = system.measure(&op, 1.);
        let layout = system.layout(&op);
        for zoom in [0.53, 0.97, 1., 1.0001, 1.09, 1.37, 2.15] {
            op.font.size = font.size * zoom;
            op.bold_offset = 0.5 * zoom;
            let ink = system.label(&op, 1., RasterMode::Live).unwrap();
            assert!(Rc::ptr_eq(&layout, &system.layout(&op)));
            let metrics = ink.metrics(&op);
            assert_eq!(metrics, system.measure(&op, 1.5));
            assert!((metrics.size - base.size * zoom).length() < 0.0001);
            for (actual, initial) in [
                (metrics.ink.min, base.ink.min),
                (metrics.ink.max, base.ink.max),
            ] {
                assert!((actual - op.anchor - (initial - op.anchor) * zoom).length() < 0.0001);
            }
            let ratio = op.font.size / ink.em;
            assert!(ratio <= 1.);
            let (dest, bitmap) = ink.destinations(&op, 1.).next().unwrap();
            let origin = op.origin(metrics.size);
            assert!((dest.min - origin - ink.tiles[0].0 * ratio).length() < 0.0001);
            assert!((dest.width() - bitmap.rgba.width() as f32 * ratio).abs() < 0.0001);
            // Each glyph is binned independently to the nearest quarter pixel.
            // The rounding error must never accumulate along a line.
            for g in &layout.glyphs {
                let (key, x, y) = g.physical(ink.em);
                let placed = Vec2F::new(
                    x as f32 + key.x_bin.as_float(),
                    y as f32 - key.y_bin.as_float(),
                );
                let delta = (placed * ratio - g.pos * op.font.size).abs();
                assert!(delta.x <= 0.126 && delta.y <= 0.126);
            }
        }
    }
}

#[test]
fn live_tiles_share_the_smallest_upper_level_across_device_scales() {
    let mut system = TextSystem::new(Fonts::default());
    let mut op = TextOp::new(
        PointF::ZERO,
        Align::Center,
        "Zoom 缩放",
        Font::proportional(11.9),
        Rgba8::WHITE,
    );
    let tile = system.label(&op, 1., RasterMode::Live).unwrap();
    assert_eq!(tile.em, 12.);
    op.font.size = 8.;
    let native = system.label(&op, 1.5, RasterMode::Exact).unwrap();
    assert!(Rc::ptr_eq(&tile, &native));
    let next = system.label(&op, 1.501, RasterMode::Live).unwrap();
    assert_eq!(next.em, 12.5);
    assert_eq!(next.metrics(&op), tile.metrics(&op));
}

#[test]
fn named_families_share_the_inventory_and_keep_distinct_layouts_and_ink() {
    let fonts = Fonts::default();
    let names = fonts.families();
    assert!(Arc::ptr_eq(&names, &fonts.clone().families()));
    assert!(!names.is_empty());
    assert!(
        names
            .windows(2)
            .all(|pair| pair[0].to_lowercase() < pair[1].to_lowercase())
    );
    let name = fonts
        .system
        .lock()
        .unwrap()
        .db()
        .family_name(&Family::Monospace)
        .to_owned();
    assert!(names.contains(&name));
    let mut text = TextSystem::new(fonts.clone());
    let mut op = TextOp::new(
        PointF::ZERO,
        Align::Center,
        "Wi",
        Font::proportional(14.),
        Rgba8::WHITE,
    );
    let sans = text.label(&op, 1., RasterMode::Exact).unwrap();
    let named = |family| {
        Font::artwork(
            &slew_core::ArtworkFont {
                family,
                size: 14,
                ..Default::default()
            },
            1.,
        )
    };
    op.font = named(name.clone());
    assert_eq!(op.font.family, FontFamily::Named(name.as_str().into()));
    let layout = text.layout(&op);
    assert!(
        fonts
            .system
            .lock()
            .unwrap()
            .db()
            .face(layout.glyphs[0].font)
            .unwrap()
            .families
            .iter()
            .any(|(family, _)| *family == name)
    );
    let ink = text.label(&op, 1., RasterMode::Exact).unwrap();
    assert!(!Rc::ptr_eq(&ink, &sans));
    op.font = named("Missing Family 58C331".into());
    let fallback = text.label(&op, 1., RasterMode::Exact).unwrap();
    assert_eq!(fallback.tiles[0].1.rgba, sans.tiles[0].1.rgba);
    for family in ["Missing Mono 58C331", "Monospaced"] {
        op.font = named(family.into());
        assert_eq!(text.layout(&op).glyphs[0].font, layout.glyphs[0].font);
    }
}

#[test]
fn w7_document_label_ink_matches_unscaled_component_replay() {
    use crate::SceneSink;
    use slew_core::{Component, Facing, Kind, Point};
    use slew_editor::{
        Camera, Settings,
        drawing::{self, Viewport},
        scene::DrawOp,
    };

    let sink = SceneSink::new(1.);
    let view = Viewport {
        camera: Camera {
            zoom: 1.,
            offset: Vec2F::ZERO,
        },
        rect: RectF::from_min_size(PointF::ZERO, Vec2F::splat(800.)),
    };
    let painter = sink.painter(view.rect, &Settings::default());
    let mut families = BTreeSet::new();
    for (kind, label, expected) in [
        (Kind::Pin, "IN", "label"),
        (Kind::Text, "Wide W\n小字", "text"),
        (Kind::Tunnel, "BUS 总线", "internal"),
        (Kind::PlaRom, "", "pla_internal"),
        (Kind::Button, "按钮", "internal"),
    ] {
        let mut c = Component::new(kind, Point::new(130, 250));
        c.label = label.into();
        c.label_center = true;
        c.label_facing = Facing::East;
        c.facing = Facing::North;
        c.font.bold = true;
        c.font.italic = true;
        c.bits = if kind == Kind::Pin { 8 } else { 1 };
        drawing::component(&painter, &view, &c, false, false, None, None);
        let scene = sink.take();
        let labels = drawing::document_labels(&c);
        assert_eq!(labels[0].0, expected);
        assert_eq!(labels.len(), if kind == Kind::Pin { 2 } else { 1 });
        if kind == Kind::Pin {
            assert_eq!(labels[1].0, "width_caption");
        }
        for (_, op) in labels {
            let metrics = sink.measure_with_fonts(&op, &mut families).unwrap();
            assert!(scene.contains(&DrawOp::Text(op.clone())));
            assert_eq!(
                metrics,
                sink.label(&op, RasterMode::Exact).unwrap().metrics(&op)
            );
            assert!(metrics.ink.width() > 0. && metrics.ink.height() > 0.);
        }
    }
    assert!(!families.is_empty());
}

#[test]
fn oversized_live_screenshot_labels_keep_their_layout_and_reuse_bounded_tiles() {
    let mut text = TextSystem::new(Fonts::default());
    text.scale_large_labels = true;
    let label = TextOp::new(
        PointF::ZERO,
        Align::Center,
        "W".repeat(300),
        Font::monospace(160.),
        Rgba8::WHITE,
    );
    let expected = text.measure(&label, 1.);
    let ink = text.label(&label, 8., RasterMode::Live).unwrap();
    assert_eq!(ink.metrics(&label).size, expected.size);
    assert!(!ink.tiles.is_empty());
    let next = text.label(&label, 7., RasterMode::Live).unwrap();
    assert!(Rc::ptr_eq(&ink, &next));
    let span = ink
        .destinations(&label, 8.)
        .fold(RectF::EMPTY, |r, (tile, _)| r.union(tile));
    assert!(span.width() > expected.size.x * 0.99);
}
