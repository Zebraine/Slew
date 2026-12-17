use super::*;
use logisim_editor::{Font, PointF, Rgba8, scene::Align};

#[test]
fn digit_strip_preserves_advanced_shaping_metrics_and_pixels() {
    let fonts = Fonts::default();
    let mut fast = TextSystem::new(fonts.clone());
    let mut full = TextSystem::new(fonts);
    for size in [9., 12., 16.5] {
        let op = TextOp::new(
            PointF::ZERO,
            Align::Center,
            "09AFafEX-5.0",
            Font::monospace(size),
            Rgba8::WHITE,
        );
        full.digits.insert(size.to_bits(), None, 0);
        let ink = fast.label(&op, 1.).unwrap();
        let reference = full.label(&op, 1.).unwrap();
        assert_eq!(ink.metrics(&op, 1.), reference.metrics(&op, 1.));
        assert_eq!(ink.tiles[0].1.rgba, reference.tiles[0].1.rgba);
        assert!(Rc::ptr_eq(&ink, &fast.label(&op, 1.).unwrap()));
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
    let ink = sinks[0].label(&label, 1.).unwrap();
    assert!(!ink.tiles.is_empty());
    for sink in &mut sinks[1..] {
        assert_eq!(sink.label(&label, 1.).unwrap().extent, ink.extent);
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
    let fallback = missing.label(&label, 1.).unwrap();
    assert!(missing.warned && !other.warned);
    let mut sans = label;
    sans.font.family = FontFamily::Proportional;
    assert_eq!(other.label(&sans, 1.).unwrap().extent, fallback.extent);
}

#[test]
fn motion_labels_do_not_displace_or_seed_exact_shapes() {
    let mut system = TextSystem::new(Fonts::default());
    let mut op = TextOp::new(
        PointF::ZERO,
        Align::Center,
        "Zoom 缩放",
        Font::proportional(11.9),
        Rgba8::WHITE,
    );
    system.moving = true;
    let transient = system.label(&op, 1.).unwrap();
    op.font.size = 12.;
    assert!(Rc::ptr_eq(&transient, &system.label(&op, 1.).unwrap()));
    system.moving = false;
    let exact = system.label(&op, 1.).unwrap();
    assert!(!Rc::ptr_eq(&transient, &exact));
    assert_eq!(transient.tiles[0].1.rgba, exact.tiles[0].1.rgba);
    system.moving = true;
    assert!(Rc::ptr_eq(&exact, &system.label(&op, 1.).unwrap()));
}
