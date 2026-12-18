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
fn retained_bodies_stay_before_live_ports_and_keep_their_level_on_settle() {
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
        (stamps[0].image.clone(), stamps[0].rect)
    };
    let mut settings = Settings::default();
    let (a, native) = draw(&editor, settings, 0., 1.);
    assert!(Arc::ptr_eq(&a, &draw(&editor, settings, 1.25, 1.).0));
    sink.moving(true);
    let (b, fractional) = draw(&editor, settings, 1.75, 0.9);
    assert!(Arc::ptr_eq(&a, &b));
    assert!((fractional.size() - native.size() * 0.9).length() < 0.0001);
    let expected = native.min.to_vec() * 0.9 + Vec2F::X * 1.75;
    assert!((fractional.min.to_vec() - expected).length() < 0.0001);
    let (c, scaled) = draw(&editor, settings, 1.75, 1.09);
    assert!(!Arc::ptr_eq(&b, &c));
    let (upper, rect) = draw(&editor, settings, 1.75, 1.25);
    assert!(Arc::ptr_eq(&c, &upper));
    assert!((scaled.size() - rect.size() * (1.09 / 1.25)).length() < 0.0001);
    let dims = c.size(0);
    assert_eq!(
        rect.size(),
        Vec2F::new(dims.width.0 as f32, dims.height.0 as f32)
    );
    let (moving, before) = draw(&editor, settings, 1.75, 1.37);
    let bounds = sink.cache.borrow().visual_bounds().to_vec();
    assert!(bounds.iter().all(Option::is_some));
    sink.moving(false);
    assert_eq!(sink.cache.borrow().visual_bounds(), bounds);
    let (still, after) = draw(&editor, settings, 1.75, 1.37);
    assert!(Arc::ptr_eq(&moving, &still));
    assert_eq!(before, after);
    assert!(Arc::ptr_eq(&a, &draw(&editor, settings, 1.75, 0.9).0));
    settings.theme = logisim_editor::ThemeMode::Dark;
    let d = draw(&editor, settings, 1.75, 0.9).0;
    assert!(!Arc::ptr_eq(&a, &d));
    settings.colors_mut().text = Some([225, 120, 90]);
    let custom = draw(&editor, settings, 1.75, 0.9).0;
    assert!(!Arc::ptr_eq(&custom, &d));
    settings.custom_colors.light.text = Some([122; 3]);
    assert!(Arc::ptr_eq(&custom, &draw(&editor, settings, 1.75, 0.9).0));
    sink.set_scale(1.25);
    let e = draw(&editor, settings, 1.75, 0.9).0;
    assert!(!Arc::ptr_eq(&custom, &e));
    editor.session.circuit.components[0].label = "other".into();
    assert!(!Arc::ptr_eq(&e, &draw(&editor, settings, 1.75, 0.9).0));
}

#[test]
fn oversized_body_keeps_the_original_live_ops() {
    use logisim_core::{Component, Kind, Point};
    let mut editor: Editor = Editor::default();
    let mut label = Component::new(Kind::Text, Point::new(50, 50));
    label.label = "Wide".repeat(40);
    editor.session.circuit.add_component(label);
    let sink = GpuiCanvasSink::new(1.);
    sink.enable_retention(true);
    let view = Viewport {
        rect: RectF::from_min_size(PointF::ZERO, Vec2F::new(640., 480.)),
        camera: logisim_editor::Camera {
            zoom: 1.09,
            ..Default::default()
        },
    };
    sink.circuit(&editor, &Settings::default(), view, None);
    assert!(sink.retained.borrow().order.is_empty());
    assert!(sink.take().iter().any(|op| matches!(op, DrawOp::Text(_))));
}

#[test]
fn fractional_png_uses_exact_pixels_at_the_same_anchor_as_moving_text() {
    use logisim_editor::{Font, scene::Align};
    let sink = GpuiCanvasSink::new(1.25);
    let label = TextOp::new(
        PointF::new(144.25, 48.5),
        Align::RightCenter,
        "中文 Zoom",
        Font::proportional(17.3),
        Rgba8::WHITE,
    );
    let area = RectF::from_min_size(PointF::ZERO, Vec2F::new(160., 80.));
    let raster = |mode| {
        sink.text
            .borrow_mut()
            .label(&label, sink.scale(), mode)
            .unwrap()
    };
    sink.moving(true);
    let live = raster(RasterMode::Live);
    let metrics = sink.measure(&label);
    sink.moving(false);
    assert_eq!(sink.measure(&label), metrics);
    assert!(std::rc::Rc::ptr_eq(&live, &raster(RasterMode::Live)));
    let bytes = crate::export::png(&sink, area, &[DrawOp::Text(label.clone())]).unwrap();
    let png = image::load_from_memory(&bytes).unwrap().into_rgba8();
    let exact = raster(RasterMode::Exact);
    assert_eq!(exact.metrics(&label), metrics);
    assert!(!std::rc::Rc::ptr_eq(&live, &exact));
    let (offset, bitmap) = &exact.tiles[0];
    let origin = label.origin(metrics.size).to_vec() * sink.scale();
    let left = (origin.x + offset.x).round() as u32;
    let top = (origin.y + offset.y).round() as u32;
    let (w, h) = bitmap.rgba.dimensions();
    assert!(bitmap.rgba.pixels().any(|p| p[3] > 240));
    assert_eq!(
        image::imageops::crop_imm(&png, left, top, w, h).to_image(),
        bitmap.rgba
    );
}
