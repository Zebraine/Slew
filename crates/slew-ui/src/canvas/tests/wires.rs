use super::*;
use gpui::TestAppContext;
use slew_editor::{Camera, ThemeMode};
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
        let mut wires = Wires::default();
        let mut run = vec![horizontal(-1., Rgba8::TRANSPARENT); 128];
        let clip = RectF::from_min_size(PointF::ZERO, Vec2F::splat(16.));
        run[0] = horizontal(16., Rgba8::TRANSPARENT);
        run.push(if r.width() < r.height() {
            DrawOp::Line {
                points: [
                    PointF::new(r.center().x, r.top()),
                    PointF::new(r.center().x, r.bottom()),
                ],
                stroke: Stroke::new(r.width(), Rgba8::WHITE),
            }
        } else {
            DrawOp::Line {
                points: [
                    PointF::new(r.left(), r.center().y),
                    PointF::new(r.right(), r.center().y),
                ],
                stroke: Stroke::new(r.height(), Rgba8::WHITE),
            }
        });
        let (_, pixels) = wires
            .layer(&run, clip, 1., false, |p, _, _| p.to_vec())
            .unwrap();
        let mut expected = [0; 256];
        coverage(r, 1., 0., |span, alpha| {
            for y in span.top() as usize..span.bottom() as usize {
                for x in span.left() as usize..span.right() as usize {
                    expected[y * 16 + x] = Rgba8::WHITE.opacity(alpha).a;
                }
            }
        });
        assert_eq!(pixels.iter().map(|p| p[3]).collect::<Vec<_>>(), expected);
    }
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
        sink.begin_geometry(generation);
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
        if zoom >= 0.75 {
            assert_eq!(ui.update(|w, _| sink.clear_circuit_caches(w)), 0);
            return Vec::new();
        }
        // Probe the two just-painted keys. A miss must not silently upload
        // another image and hide a run or clip lost by live replay.
        let scale = ui.update(|window, _| window.scale_factor());
        let mut wires = sink.wires.borrow_mut();
        let layers =
            [(10., color, rect.shrink(4.)), (30., Rgba8::WHITE, rect)].map(|(y, ink, clip)| {
                let run = vec![horizontal(y, ink); 128];
                let (_, texture) = wires
                    .layer(&run, clip, scale, false, |_, _, _| {
                        panic!("missing wire layer at y={y}, scale={scale}")
                    })
                    .unwrap();
                assert_eq!(
                    &texture.image.as_bytes(0).unwrap()[..3],
                    &[ink.b, ink.g, ink.r]
                );
                (texture.image.id, clip)
            });
        wires.finish();
        layers.to_vec()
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
