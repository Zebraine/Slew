use super::*;
use slew_editor::{Font, FontFamily, ThemeMode, Vec2F, drawing::ArtworkContrast, scene::*};

fn rect(x: f32, y: f32, w: f32, h: f32) -> RectF {
    RectF::from_min_size(PointF::new(x, y), Vec2F::new(w, h))
}

#[test]
fn fractional_canvas_fills_rounded_pixels_without_expanding_artwork() {
    let sink = SceneSink::new(1.5);
    let view = rect(-2., 3., 5., 7.);
    let fill = |rect| DrawOp::Rect {
        rect,
        radius: 0.,
        fill: Rgba8::new(12, 34, 56, 255),
        stroke: Stroke::default(),
    };
    let canvas = render(&sink, view, &[fill(view)]).unwrap();
    assert_eq!((canvas.width(), canvas.height()), (8, 11));
    assert!(
        canvas
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [12, 34, 56, 255])
    );
    let artwork = render(&sink, view, &[fill(rect(-2., 3., 3., 3.))]).unwrap();
    assert!(matches!(artwork.pixel(4, 2).unwrap().alpha(), 1..=254));
    assert_eq!(artwork.pixel(7, 10).unwrap().alpha(), 0);
}

#[test]
fn signed_rotated_ink_matches_exact_export_extents() {
    let sink = SceneSink::new(1.5);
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
    for rotation in [
        Rotation::Zero,
        Rotation::Clockwise,
        Rotation::Half,
        Rotation::CounterClockwise,
    ] {
        label.rotation = rotation;
        let metrics = sink.measure(&label);
        let out = render(&sink, view, &[DrawOp::Text(label.clone())]).unwrap();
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
        let exact = sink.label(&label, RasterMode::Exact).unwrap();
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
    let sink = SceneSink::new(2.);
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
    let pix = render(&sink, view, &ops).unwrap();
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
fn oversized_exports_and_unbalanced_clips_are_rejected() {
    let sink = SceneSink::new(1.);
    for side in [0., -1., 8000., f32::INFINITY, f32::NAN] {
        assert!(render(&sink, rect(0., 0., side, side), &[]).is_err());
    }
    assert!(supported(32_768, 1_024));
    assert!(!supported(32_769, 1));
    assert!(!supported(32_768, 1_025));
    let area = rect(0., 0., 1., 1.);
    assert!(render(&sink, area, &[DrawOp::PopClip]).is_err());
    assert!(render(&sink, area, &[DrawOp::PushClip(area)]).is_err());
}

#[test]
fn vectors_and_grid_keep_straight_alpha_and_scene_order() {
    let sink = SceneSink::new(1.);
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
    let pixels = render(&sink, view, &scene).unwrap();
    assert_eq!(pixels.pixel(20, 20).unwrap().red(), 128);
    let png = png(&sink, view, &scene).unwrap();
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
