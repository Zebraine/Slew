use super::*;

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
        let (images, cost) = grid(d, dpi, false);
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
