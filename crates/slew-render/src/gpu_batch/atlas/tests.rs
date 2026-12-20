use super::*;

#[test]
fn allocation_keeps_a_border_and_commits_only_successful_rows() {
    let mut shelf = Shelf::default();
    let a = shelf.reserve(16, 6, 6).unwrap();
    assert_eq!(a.upload_origin(), [0, 0]);
    assert_eq!(a.upload_size(), [8, 8]);
    assert!(shelf.reserve(16, 7, 7).is_none());
    let b = shelf.reserve(16, 6, 1).unwrap();
    assert_eq!(b.upload_origin(), [8, 0]);
    let c = shelf.reserve(16, 8, 4).unwrap();
    assert_eq!(c.upload_origin(), [0, 8]);
    assert_eq!(c.upload_size(), [10, 6]);
    assert_eq!(
        c.remap_uv(16, [0.25, 1., 0.75, 0.]),
        [3. / 16., 13. / 16., 7. / 16., 9. / 16.]
    );
}

#[test]
fn border_clamps_every_edge_and_corner_after_premultiplication() {
    let src = RgbaImage::from_fn(3, 2, |x, y| {
        image::Rgba([x as u8 * 100, y as u8 * 80, 255, 128])
    });
    let plain = premultiplied_pixels(&src, false);
    assert_eq!(plain.len(), 3 * 2 * 4);
    let padded = RgbaImage::from_raw(5, 4, premultiplied_pixels(&src, true)).unwrap();
    for (x, y, pixel) in padded.enumerate_pixels() {
        let u = x.clamp(1, 3) - 1;
        let v = y.clamp(1, 2) - 1;
        let expected = [u as u8 * 50, v as u8 * 40, 128, 128];
        assert_eq!(pixel.0, expected);
        let i = ((v * 3 + u) * 4) as usize;
        assert_eq!(plain[i..i + 4], expected);
    }
}

#[test]
fn eligibility_requires_valid_sizes_and_normalized_uvs() {
    let uv = [1., 0.5, 0., 1.];
    assert!(atlas_eligible(1, 256, uv, ATLAS_MAX_SIDE));
    for (w, h) in [(0, 1), (1, 0), (9, 1), (1, 9)] {
        assert!(!atlas_eligible(w, h, uv, 8));
    }
    for value in [-0.01, 1.01, f32::INFINITY, f32::NAN] {
        assert!(!atlas_eligible(1, 1, [1., 0., value, 1.], 8));
    }
    let mut shelf = Shelf::default();
    assert_eq!(shelf.reserve(8, u32::MAX, 1), None);
    assert_eq!(shelf.reserve(8, 1, u32::MAX), None);
    assert_eq!(shelf.reserve(8, 6, 6).unwrap().upload_size(), [8, 8]);
}

#[test]
fn exact_sampling_uses_a_physical_pixel_tolerance_on_both_axes() {
    let check = |x, y| exact_sampling([-1., 2., x, y], 2., (4, 6));
    assert!(check(1., 5.));
    assert!(check(1.004, 4.996));
    assert!(!check(1.006, 5.));
    assert!(!check(1., 4.994));
}
