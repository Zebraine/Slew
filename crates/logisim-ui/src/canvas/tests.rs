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
