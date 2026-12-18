use super::*;
use logisim_core::{Component, Kind, Point};
use logisim_editor::{Camera, Font, scene::Align};
use std::{rc::Rc, sync::Arc};

fn viewport(zoom: f32) -> Viewport {
    Viewport {
        rect: RectF::from_min_size(PointF::ZERO, Vec2F::new(1400., 1100.)),
        camera: Camera {
            zoom,
            offset: Vec2F::ZERO,
        },
    }
}

#[test]
fn live_text_floor_keeps_boundary_pixels_and_never_filters_png() {
    let mut app = gpui::TestAppContext::single();
    let ui = app.add_empty_window();
    let sink = Rc::new(GpuiCanvasSink::new(1.));
    let editor: Editor = Editor::default();
    let label = |text: &str, size, y| {
        DrawOp::Text(TextOp::new(
            PointF::new(8., y),
            Align::LeftTop,
            text,
            Font::monospace(size),
            Rgba8::WHITE,
        ))
    };
    let rect = RectF::from_min_size(PointF::ZERO, Vec2F::splat(64.));
    let small = label("BUS", 2.9, 8.);
    let png = || crate::export::png(&sink, rect, std::slice::from_ref(&small)).unwrap();
    let before = png();
    assert!(
        image::load_from_memory(&before)
            .unwrap()
            .to_rgba8()
            .pixels()
            .any(|p| p[3] > 0)
    );
    for (zoom, expected) in [(0.2, 1), (0.75, 2)] {
        sink.enable_retention(true);
        sink.prepare_bodies(&editor, &Settings::default(), viewport(zoom));
        let live = sink.clone();
        let scene = [small.clone(), label("CLK", 3., 24.)];
        ui.draw(point(px(0.), px(0.)), size(px(64.), px(64.)), |_, _| {
            gpui::canvas(
                |_, _, _| (),
                move |_, _, w, _| live.paint(w, rect, &scene).unwrap(),
            )
        });
        assert_eq!(png(), before);
        // The labels use distinct text since both map to the same raster level.
        assert_eq!(ui.update(|w, _| sink.clear_circuit_caches(w)), expected);
    }
}

#[test]
fn compact_contacts_and_heading_size_are_live_only() {
    let mut editor: Editor = Editor::default();
    let c = &mut editor.session.circuit;
    let mut heading = Component::new(Kind::Text, Point::new(100, 100));
    heading.label = "Control".into();
    heading.font.size = 19;
    c.add_component(heading);
    c.add_component(Component::new(Kind::Constant, Point::new(100, 200)));
    c.add_wire(Point::new(100, 200), Point::new(300, 200))
        .unwrap();
    for (retain, zoom) in [(true, 0.2), (false, 0.2), (false, 0.75)] {
        let sink = GpuiCanvasSink::new(1.);
        sink.enable_retention(retain);
        sink.circuit(&editor, &Settings::default(), viewport(zoom), None);
        let ops = sink.take();
        let heading = ops
            .iter()
            .find_map(|op| match op {
                DrawOp::Text(t) if t.text == "Control" => Some(t),
                _ => None,
            })
            .unwrap();
        assert_eq!(heading.font.size, if retain { 7. } else { 19. * zoom });
        let contacts = ops
            .iter()
            .filter(|op| matches!(op, DrawOp::Circle { .. }))
            .count();
        if retain {
            assert_eq!(contacts, 0);
            for side in [3., 4.] {
                assert!(ops.iter().any(
                    |op| matches!(op, DrawOp::Rect{rect,..} if rect.size()==Vec2F::splat(side))
                ));
            }
        } else {
            assert_eq!(contacts, 2);
        }
    }
}

#[test]
fn small_tiles_fit_and_refresh_when_labels_cross_the_floor_inside_a_bucket() {
    let mut editor: Editor = Editor::default();
    for i in 0..650 {
        let point = Point::new(100 + (i % 26) * 100, 80 + i / 26 * 80);
        editor
            .session
            .circuit
            .add_component(Component::new(Kind::Constant, point));
    }
    let sink = GpuiCanvasSink::new(1.);
    let draw = |zoom| {
        sink.enable_retention(true);
        sink.circuit(&editor, &Settings::default(), viewport(zoom), None);
        sink.recycle(sink.take());
        let b = sink.retained.borrow();
        assert_eq!(b.order.len(), 650);
        b.order
            .iter()
            .map(|stamp| stamp.image.clone())
            .collect::<Vec<_>>()
    };
    let mut prev = None;
    for zoom in [0.2, 0.24, 0.25, 0.47] {
        let cold = draw(zoom);
        let warm = draw(zoom);
        assert!(cold.iter().zip(warm).all(|(a, b)| Arc::ptr_eq(a, &b)));
        if zoom == 0.2 {
            let round_trip = draw(zoom.next_up());
            assert!(cold.iter().zip(round_trip).all(|(a, b)| Arc::ptr_eq(a, &b)));
        } else if zoom == 0.24 {
            prev = Some(cold[0].clone());
        } else if zoom == 0.25 {
            assert_ne!(prev.as_ref().unwrap().as_bytes(0), cold[0].as_bytes(0));
        }
    }
}
