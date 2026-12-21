use super::*;

fn display(x: i32, width: u32, height: u32) -> Display {
    Display {
        id: None,
        name: None,
        position: (x, 0),
        size: (width, height),
        scale: 2.,
        primary: x == 0,
    }
}

#[test]
fn bounds_center_missing_or_unreachable_positions_and_keep_valid_positions() {
    let displays = [display(0, 2048, 1536), display(-2560, 2560, 1800)];
    let invalid = WindowState {
        width: 20.,
        height: -2.,
        x: Some(10000.),
        y: Some(-100.),
        ..Default::default()
    };
    let centered = Host::new(invalid, &displays, true);
    assert_eq!(centered.size(), MIN_WINDOW_SIZE);
    assert_eq!(
        centered.current.x.zip(centered.current.y),
        Some((152., 144.))
    );
    let visible = WindowState {
        x: Some(-1100.),
        y: Some(28.),
        ..centered.current
    };
    assert_eq!(Host::new(visible, &displays, true).current, visible);
    assert_eq!(
        Host::new(WindowState::default(), &displays, true).size(),
        (1024., 768.)
    );
    let small = Host::new(visible, &[display(0, 1200, 800)], false);
    assert_eq!(small.size(), (600., 400.));
    assert_eq!(small.minimum(), small.size());
    assert_eq!((small.current.x, small.current.y), (None, None));
    assert_eq!(
        Host::new(WindowState::default(), &[], true).current,
        WindowState::default()
    );
}

#[test]
fn maximized_keeps_normal_rectangle_and_positionless_backend_captures_size() {
    let mut host = Host::new(WindowState::default(), &[], true);
    let p = WindowPlacement {
        position: (80, 140),
        content_size: (2100, 1300),
        scale: 2.,
        ..Default::default()
    };
    host.observe(p);
    let original = host.current;
    assert_eq!(host.size(), (1050., 650.));
    assert_eq!(original.x.zip(original.y), Some((40., 70.)));
    host.observe(WindowPlacement {
        maximized: true,
        ..Default::default()
    });
    for ignored in [
        WindowPlacement {
            full_screen: true,
            ..p
        },
        WindowPlacement {
            minimized: true,
            ..p
        },
        WindowPlacement {
            content_size: (100, 0),
            ..p
        },
    ] {
        host.observe(ignored);
        assert_eq!(
            host.current,
            WindowState {
                maximized: true,
                ..original
            }
        );
    }
    host.positioned = false;
    host.observe(WindowPlacement {
        content_size: (1440, 960),
        ..p
    });
    assert_eq!(host.size(), MIN_WINDOW_SIZE);
    assert!(!host.current.maximized);
    assert_eq!((host.current.x, host.current.y), (None, None));
}

#[test]
fn repeated_reset_retains_the_first_normal_rectangle_and_maximized_flag() {
    use PreferenceRequest::{ResetLayout, UndoLayout};
    let original = WindowState {
        width: 890.,
        height: 570.,
        x: Some(32.),
        y: Some(18.),
        maximized: true,
    };
    let mut host = Host::new(original, &[], true);
    assert_eq!(
        host.update(true, &[ResetLayout, ResetLayout]),
        WindowState::default()
    );
    assert_eq!(host.update(true, &[UndoLayout]), original);
    assert!(host.previous.is_none());
}
