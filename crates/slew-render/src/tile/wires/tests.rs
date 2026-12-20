use super::*;
use slew_editor::scene::Stroke;

fn horizontal(y: f32, color: Rgba8) -> DrawOp {
    DrawOp::Line {
        points: [PointF::new(1e5, y), PointF::new(-1e5, y)],
        stroke: Stroke::new(1., color),
    }
}

#[test]
fn fractional_clipping_and_crossings_use_straight_rgba_in_order() {
    let mut wires = Wires::default();
    let upload = |pixels: &[[u8; 4]], w: u32, h: u32| {
        assert_eq!(pixels.len(), (w * h) as usize);
        pixels.to_vec()
    };
    let mut run = vec![horizontal(-1000., Rgba8::WHITE); 128];
    run.push(horizontal(1., Rgba8::from_rgb(255, 0, 0)));
    run.push(DrawOp::Line {
        points: [PointF::new(1., -1e5), PointF::new(1., 1e5)],
        stroke: Stroke::new(1., Rgba8::new(0, 0, 255, 128)),
    });
    let clip = RectF::from_min_max(PointF::new(-0.25, 0.), PointF::new(2., 2.));
    let (r, image) = wires.layer(&run, clip, 2., false, upload).unwrap();
    assert_eq!(r.min, PointF::new(-0.5, 0.));
    assert_eq!(r.max, clip.max);
    let pixel = |x: usize, y: usize| image[5 * y + x];
    assert_eq!(pixel(0, 1), [255, 0, 0, 128]);
    assert_eq!(pixel(1, 2), [255, 0, 0, 255]);
    assert_eq!(pixel(2, 0), [0, 0, 255, 128]);
    assert_eq!(pixel(3, 1), [127, 0, 128, 255]);
    assert_eq!(pixel(4, 3), [0; 4]);
    let original = image.clone();
    wires.finish();
    let (_, scaled) = wires.layer(&run, clip, 1.25, true, upload).unwrap();
    assert_ne!(&original, scaled);
    wires.finish();
    let huge = RectF::from_min_size(PointF::ZERO, Vec2F::splat(3000.));
    assert!(wires.layer(&run, huge, 1., false, upload).is_none());
    wires.finish();
    assert!(wires.layers.is_empty());
}

#[test]
fn motion_and_area_gate_uploads_before_cache_lookup() {
    let mut wires = Wires::default();
    let mut run = vec![horizontal(0.5, Rgba8::WHITE); 128];
    run[127] = horizontal(255.5, Rgba8::WHITE);
    let clip = |w| RectF::from_min_size(PointF::ZERO, Vec2F::new(w, 256.));
    let upload = |_: &[[u8; 4]], w, h| (w, h);
    assert!(
        wires
            .layer(&run[..127], clip(1.), 1., false, upload)
            .is_none()
    );
    assert!(wires.layer(&run, clip(257.), 1., false, upload).is_none());
    assert_eq!(
        wires.layer(&run, clip(256.), 1., false, upload).unwrap().1,
        &(256, 256)
    );
    wires.finish();
    assert!(wires.layer(&run, clip(256.), 1., true, upload).is_none());
    assert!(wires.layer(&run, clip(161.), 1., true, upload).is_none());
    assert!(wires.layer(&run, clip(160.), 1., true, upload).is_some());
    wires.finish();
    assert!(
        wires
            .layer(&run, clip(160.), 1., false, |_, _, _| unreachable!())
            .is_some()
    );
}
