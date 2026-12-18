use super::*;
use logisim_editor::{Font, PointF, Rgba8, scene::Align};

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
    assert_eq!(Rc::strong_count(&fonts.system), 4);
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
        let mut op = TextOp::new(PointF::new(7.75, -3.125), align, text, font, Rgba8::WHITE);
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
