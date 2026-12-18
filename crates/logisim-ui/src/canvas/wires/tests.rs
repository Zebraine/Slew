use super::*;
use gpui::TestAppContext;
use logisim_editor::{Camera, ThemeMode};
use std::rc::Rc;

fn horizontal(y: f32, color: Rgba8) -> DrawOp {
    DrawOp::Line {
        points: [PointF::new(1e5, y), PointF::new(-1e5, y)],
        stroke: Stroke::new(1., color),
    }
}

#[test]
fn raster_matches_fractional_quad_coverage_for_both_axes() {
    for (a, b) in [
        ((2.125, 1.625), (2.75, 14.25)),
        ((0.5, 3.25), (15.25, 6.625)),
    ] {
        let r = RectF::from_min_max(PointF::new(a.0, a.1), PointF::new(b.0, b.1));
        let mut pixels = [[0; 4]; 256];
        raster(&mut pixels, 16, r, Rgba8::WHITE);
        let mut expected = [0; 256];
        coverage(r, 1., 0., |span, alpha| {
            for y in span.top() as usize..span.bottom() as usize {
                for x in span.left() as usize..span.right() as usize {
                    expected[y * 16 + x] = Rgba8::WHITE.opacity(alpha).a;
                }
            }
        });
        assert_eq!(pixels.map(|p| p[3]), expected);
    }
}

#[test]
fn fractional_clipping_and_crossings_use_straight_bgra_in_order() {
    let mut wires = Wires::default();
    let drops = ImageDrops::default();
    let mut run = vec![horizontal(-1000., Rgba8::WHITE); 128];
    run.push(horizontal(1., Rgba8::from_rgb(255, 0, 0)));
    run.push(DrawOp::Line {
        points: [PointF::new(1., -1e5), PointF::new(1., 1e5)],
        stroke: Stroke::new(1., Rgba8::new(0, 0, 255, 128)),
    });
    let clip = RectF::from_min_max(PointF::new(-0.25, 0.), PointF::new(2., 2.));
    let (r, image) = wires.layer(&run, clip, 2., false, &drops).unwrap();
    assert_eq!(r.min, PointF::new(-0.5, 0.));
    assert_eq!(r.max, clip.max);
    let pixel = |x: usize, y: usize| {
        let i = 4 * (5 * y + x);
        &image.as_bytes(0).unwrap()[i..i + 4]
    };
    assert_eq!(pixel(0, 1), [0, 0, 255, 128]);
    assert_eq!(pixel(1, 2), [0, 0, 255, 255]);
    assert_eq!(pixel(2, 0), [255, 0, 0, 128]);
    assert_eq!(pixel(3, 1), [128, 0, 127, 255]);
    assert_eq!(pixel(4, 3), [0; 4]);
    wires.finish();
    let (_, scaled) = wires.layer(&run, clip, 1.25, true, &drops).unwrap();
    assert_ne!(image.id, scaled.id);
    wires.finish();
    let huge = RectF::from_min_size(PointF::ZERO, Vec2F::splat(3000.));
    assert!(wires.layer(&run, huge, 1., false, &drops).is_none());
    wires.finish();
    assert!(wires.layers.is_empty());
}

#[test]
fn live_replay_batches_later_runs_and_releases_obsolete_textures() {
    let mut app = TestAppContext::single();
    let ui = app.add_empty_window();
    let sink = Rc::new(GpuiCanvasSink::new(1.));
    let rect = RectF::from_min_size(PointF::ZERO, Vec2F::splat(64.));
    let editor: Editor = Editor::default();
    let draw = |ui: &mut gpui::VisualTestContext, zoom, offset, generation, theme, color| {
        let settings = Settings {
            theme,
            ..Default::default()
        };
        sink.enable_retention(true);
        sink.prepare_bodies(
            &editor,
            &settings,
            Viewport {
                rect,
                camera: Camera {
                    zoom,
                    offset: Vec2F::splat(offset),
                },
            },
        );
        sink.geometry(generation);
        let mut ops = vec![
            horizontal(2., Rgba8::WHITE),
            DrawOp::PushClip(rect.shrink(4.)),
        ];
        ops.extend(vec![horizontal(10., color); 128]);
        ops.push(DrawOp::PopClip);
        ops.extend(vec![horizontal(30., Rgba8::WHITE); 128]);
        let live = sink.clone();
        ui.draw(point(px(0.), px(0.)), size(px(64.), px(64.)), |_, _| {
            gpui::canvas(
                |_, _, _| (),
                move |_, _, w, _| live.paint(w, rect, &ops).unwrap(),
            )
        });
        sink.wires
            .borrow()
            .layers
            .iter()
            .map(|l| (l.texture.image.id, l.clip))
            .collect::<Vec<_>>()
    };
    let light = ThemeMode::Light;
    let dark = ThemeMode::Dark;
    let a = draw(ui, 0.2, 0., 1, light, Rgba8::WHITE);
    assert_eq!(a.len(), 2);
    assert_eq!(a[0].1, rect.shrink(4.));
    assert_eq!(a[1].1, rect);
    sink.moving(true);
    assert_eq!(a, draw(ui, 0.2, 0., 1, light, Rgba8::WHITE));
    sink.moving(false);
    let red = Rgba8::from_rgb(255, 0, 0);
    let b = draw(ui, 0.2, 0., 1, light, red);
    assert_ne!(a[0], b[0]);
    assert_eq!(a[1], b[1]);
    let c = draw(ui, 0.2, 1., 1, light, red);
    assert_ne!(b, c);
    let d = draw(ui, 0.25, 1., 1, light, red);
    assert_ne!(c, d);
    let e = draw(ui, 0.25, 1., 2, light, red);
    assert_ne!(d, e);
    assert_ne!(e, draw(ui, 0.25, 1., 2, dark, red));
    assert_eq!(ui.update(|w, _| sink.clear_circuit_caches(w)), 2);
    assert_eq!(draw(ui, 0.2, 0., 1, light, red).len(), 2);
    assert_eq!(ui.update(|w, _| sink.clear_project_caches(w)), 2);
    assert_eq!(ui.update(|w, _| sink.clear_project_caches(w)), 0);
    assert!(draw(ui, 0.75, 0., 1, light, red).is_empty());
    assert_eq!(draw(ui, 0.2, 0., 1, light, red).len(), 2);
    let drops = sink.drops.clone();
    drop(sink);
    assert_eq!(ui.update(|w, _| drops.flush(w)), 2);
}
