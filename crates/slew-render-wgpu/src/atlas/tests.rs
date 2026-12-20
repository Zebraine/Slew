use super::*;
use slew_render::gpu_batch::Shelf;

#[test]
fn shelves_preserve_space_on_failure_and_remap_subrectangles() {
    let mut shelf = Shelf::default();
    let a = shelf.reserve(10, 3, 2).unwrap();
    assert_eq!(a.remap_uv(10, [1., 0.5, 0., 1.]), [0.4, 0.2, 0.1, 0.3]);
    assert!(shelf.reserve(10, 4, 5).is_none());
    let b = shelf.reserve(10, 3, 1).unwrap();
    assert_eq!((b.x, b.y), (6, 1));
    let c = shelf.reserve(10, 8, 4).unwrap();
    assert_eq!((c.x, c.y), (1, 5));
    assert!(shelf.reserve(10, 1, 1).is_none());
}

#[test]
fn premultiplication_and_clamped_padding_include_all_corners() {
    let image = RgbaImage::from_raw(
        2,
        2,
        vec![
            255, 0, 0, 255, 0, 255, 0, 128, 255, 128, 64, 0, 50, 127, 255, 129,
        ],
    )
    .unwrap();
    let a = [255, 0, 0, 255];
    let b = [0, 128, 0, 128];
    let c = [0; 4];
    let d = [25, 64, 129, 129];
    assert_eq!(premultiplied_pixels(&image, false), [a, b, c, d].concat());
    assert_eq!(
        premultiplied_pixels(&image, true),
        [a, a, b, b, a, a, b, b, c, c, d, d, c, c, d, d].concat()
    );
}
