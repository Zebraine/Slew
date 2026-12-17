use super::*;
use logisim_editor::scene::DashPattern;

#[test]
fn solid_quads_preserve_butt_caps_area_and_fractional_stroke_coverage() {
    let a = PointF::new(4.5, 6.25);
    let b = PointF::new(14.5, 6.25);
    let c = PointF::new(14.5, 19.25);
    let stroke = Stroke::new(1.8, Rgba8::WHITE);
    let horizontal = paint::segment([b, a], stroke).unwrap();
    let vertical = paint::segment([b, c], stroke).unwrap();
    assert_eq!((horizontal.left(), horizontal.right()), (a.x, b.x));
    assert_eq!((vertical.top(), vertical.bottom()), (b.y, c.y));
    assert!(paint::segment([a, c], stroke).is_none());
    assert!(
        paint::segment(
            [a, b],
            Stroke {
                dash: Some(DashPattern::Error),
                ..stroke
            }
        )
        .is_none()
    );
    for scale in [1., 1.25, 1.5, 2.] {
        let area = |r, border| {
            let mut sum = 0.;
            coverage(r, scale, border, |rect, alpha| {
                for edge in [rect.left(), rect.top(), rect.right(), rect.bottom()] {
                    assert!((edge * scale - (edge * scale).round()).abs() < 1e-5);
                }
                assert!(alpha > 0. && alpha <= 1.);
                sum += rect.width() * rect.height() * alpha;
            });
            sum
        };
        assert!((area(horizontal, 0.) - 18.).abs() < 1e-4);
        assert!((area(vertical, 0.) - 23.4).abs() < 1e-4);
        assert!((area(RectF::from_points(a, c), 1.5) - 60.).abs() < 1e-4);
        assert!((area(RectF::from_center_size(a, Vec2F::splat(1.)), 0.) - 1.).abs() < 1e-4);
    }
}

#[test]
fn grid_tiles_match_fractional_coverage_across_tile_and_row_boundaries() {
    for (phase, dpi, step) in [
        (0., 1., 10.),
        (0.5, 1.5, 10.),
        (0.25, 1.25, 10.),
        (0.125, 2., 9.37),
    ] {
        let d = GridDots {
            first: PointF::new(phase, phase),
            viewport: RectF::from_min_size(PointF::ZERO, Vec2F::new(600., 300.)),
            spacing: step,
            color: Rgba8::WHITE,
        };
        let (images, cost) = sprites::grid(d, dpi, false);
        assert!(cost <= 8 * 1024 * 1024 && images.len() < d.centers().count());
        let width = (600. * dpi) as usize;
        let mut actual = vec![0u8; width * (300. * dpi) as usize];
        let mut expected = actual.clone();
        let paint = |buffer: &mut [u8], x: i32, y: i32, alpha: u8| {
            if x >= 0 && y >= 0 && x < width as i32 && (y as usize) < buffer.len() / width {
                buffer[y as usize * width + x as usize] = alpha;
            }
        };
        for image in images {
            let px = |v: f32| (v * dpi).round() as i32;
            for y in px(image.visible.top())..px(image.visible.bottom()) {
                for x in px(image.visible.left())..px(image.visible.right()) {
                    let a = image.bitmap.rgba.get_pixel(
                        (x - px(image.origin.x)) as u32,
                        (y - px(image.origin.y)) as u32,
                    )[3];
                    paint(&mut actual, x, y, a);
                }
            }
        }
        for center in d.centers() {
            let x = (center.x - 0.5) * dpi;
            let y = (center.y - 0.5) * dpi;
            for i in x.floor() as i32..(x + dpi).ceil() as i32 {
                for j in y.floor() as i32..(y + dpi).ceil() as i32 {
                    let span = |a: f32, b: f32| (b + 1.).min(a + dpi) - b.max(a);
                    paint(
                        &mut expected,
                        i,
                        j,
                        (255. * span(x, i as f32) * span(y, j as f32)).round() as u8,
                    );
                }
            }
        }
        assert!(actual.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 1));
    }
}

#[test]
fn retained_bodies_stay_before_live_ports_and_refine_after_camera_motion() {
    use logisim_core::{Component, Kind, Point};
    use std::sync::Arc;
    let mut editor: Editor = Editor::default();
    for x in [100, 140] {
        let mut tunnel = Component::new(Kind::Tunnel, Point::new(x, 100));
        tunnel.label = "BUS".into();
        editor.session.circuit.add_component(tunnel);
    }
    let sink = GpuiCanvasSink::new(1.);
    let draw = |editor: &Editor, settings: Settings, dx, zoom| {
        let viewport = Viewport {
            rect: RectF::from_min_size(PointF::ZERO, Vec2F::new(640., 480.)),
            camera: logisim_editor::Camera {
                offset: Vec2F::new(dx, 0.),
                zoom,
            },
        };
        sink.enable_retention(true);
        sink.circuit(editor, &settings, viewport, None);
        let ops = sink.take();
        let stamps = &sink.retained.borrow().order;
        assert_eq!(stamps.len(), 2);
        assert!(stamps[0].index < stamps[1].index);
        for stamp in stamps {
            assert!(matches!(ops[stamp.index], DrawOp::Circle { .. }));
        }
        stamps[0].image.clone()
    };
    let mut settings = Settings::default();
    let a = draw(&editor, settings, 0., 1.);
    assert!(Arc::ptr_eq(&a, &draw(&editor, settings, 1., 1.)));
    let b = draw(&editor, settings, 1.25, 1.);
    assert!(!Arc::ptr_eq(&a, &b));
    sink.moving(true);
    assert!(Arc::ptr_eq(&b, &draw(&editor, settings, 1.75, 0.9)));
    sink.moving(false);
    let c = draw(&editor, settings, 1.75, 0.9);
    assert!(!Arc::ptr_eq(&b, &c));
    settings.theme = logisim_editor::ThemeMode::Dark;
    let d = draw(&editor, settings, 1.75, 0.9);
    assert!(!Arc::ptr_eq(&c, &d));
    settings.colors_mut().text = Some([225, 120, 90]);
    let custom = draw(&editor, settings, 1.75, 0.9);
    assert!(!Arc::ptr_eq(&custom, &d));
    settings.custom_colors.light.text = Some([122; 3]);
    assert!(Arc::ptr_eq(&custom, &draw(&editor, settings, 1.75, 0.9)));
    sink.set_scale(1.25);
    let e = draw(&editor, settings, 1.75, 0.9);
    assert!(!Arc::ptr_eq(&custom, &e));
    editor.session.circuit.components[0].label = "other".into();
    assert!(!Arc::ptr_eq(&e, &draw(&editor, settings, 1.75, 0.9)));
}
