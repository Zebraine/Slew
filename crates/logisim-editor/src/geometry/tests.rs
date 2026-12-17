use super::*;

fn assert_near(a: Vec2F, b: Vec2F) {
    assert!((a - b).length() < 0.001, "{a:?} != {b:?}");
}

#[test]
fn zoom_keeps_world_point_under_pointer_even_at_limits() {
    let mut camera = Camera::default();
    camera.pan(Vec2F::new(-320.0, 85.0));
    let pointer = Vec2F::new(381.0, 212.0);
    let world = camera.world_at(pointer);
    for target in [1.1, 2.0, 100.0, 0.001, 1.0] {
        camera.zoom_at(target, pointer);
        assert_near(camera.world_at(pointer), world);
        assert!((MIN_ZOOM..=MAX_ZOOM).contains(&camera.zoom));
    }
}

#[test]
fn drag_distance_is_in_screen_points_at_every_zoom() {
    for zoom in [MIN_ZOOM, 1.0, MAX_ZOOM] {
        let mut camera = Camera {
            zoom,
            ..Camera::default()
        };
        let before = camera.offset;
        camera.pan(Vec2F::new(100.0, -50.0));
        assert_near(camera.offset - before, Vec2F::new(100.0, -50.0));
    }
}

#[test]
fn invalid_input_does_not_poison_camera() {
    let mut camera = Camera::default();
    camera.zoom_at(f32::NAN, Vec2F::ZERO);
    camera.pan(Vec2F::new(f32::INFINITY, 0.0));
    assert_eq!(camera.zoom, 1.0);
    assert!(camera.offset.is_finite());
}

#[test]
fn reverse_drag_includes_both_edges() {
    let a = PointF::new(8.5, 1.);
    let b = PointF::new(-1., 5.);
    let rect = RectF::from_points(a, b);
    assert_eq!(rect.size(), Vec2F::new(9.5, 4.));
    assert!(rect.contains(a) && rect.contains(b));
    assert!(!rect.contains(a + Vec2F::new(0.01, 0.)));
}
