use super::*;

#[test]
fn bounds_center_missing_or_unreachable_positions_and_keep_valid_positions() {
    let monitor = Bounds::new(Point::default(), size(px(1024.), px(768.)));
    let centered = WindowState {
        width: 20.,
        height: -2.,
        x: Some(10000.),
        y: Some(-100.),
        ..Default::default()
    }
    .bounded(Some(monitor));
    assert_eq!(centered.size(), minimum());
    assert_eq!(centered.position(), Some(point(px(152.), px(144.))));
    assert_eq!(
        WindowState::default().bounded(Some(monitor)).size(),
        monitor.size
    );
    let visible = WindowState {
        x: Some(56.),
        y: Some(28.),
        ..centered
    };
    assert_eq!(visible.bounded(Some(monitor)), visible);
    assert!(WindowState::default().bounded(None).position().is_none());
}

#[test]
fn maximized_keeps_normal_rectangle_and_positionless_backend_captures_size() {
    let mut normal = WindowState::default();

    let normal_bounds = Bounds::new(point(px(40.), px(70.)), size(px(1050.), px(650.)));
    normal.observe(WindowBounds::Windowed(normal_bounds), true);
    let original = normal;
    assert_eq!(normal.size(), normal_bounds.size);
    assert_eq!(normal.position(), Some(normal_bounds.origin));
    normal.observe(WindowBounds::Maximized(Bounds::default()), true);
    assert_eq!(
        normal,
        WindowState {
            maximized: true,
            ..original
        }
    );
    normal.observe(WindowBounds::Fullscreen(Bounds::default()), false);
    assert!(normal.maximized);
    normal.observe(
        WindowBounds::Windowed(Bounds::new(Point::default(), minimum())),
        false,
    );
    assert_eq!(normal.size(), minimum());
    assert_eq!(normal.position(), None);
}
