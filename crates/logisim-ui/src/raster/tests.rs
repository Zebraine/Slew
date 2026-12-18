use super::*;

#[test]
fn large_plugin_frames_export_exact_pixels_and_queue_evicted_textures() {
    use logisim_editor::{Vec2F, scene::DrawOp};

    let sink = crate::GpuiCanvasSink::new(1.);
    let drops = ImageDrops::default();
    let mut cache = RasterCache::default();
    let mut uploaded = 0;
    for (width, height) in [(160, 120), (640, 350)] {
        let view =
            RectF::from_min_size(PointF::new(0., 0.), Vec2F::new(width as f32, height as f32));
        let pixels = RgbaImage::from_fn(width, height, |x, y| Rgba([x as u8, y as u8, 42, 255]));
        let mut op = ImageOp {
            component: 1,
            image: Arc::new(PluginRaster {
                revision: 0,
                width,
                height,
                bounds: [[0, 0], [width as i32, height as i32]],
                pixels: pixels.clone().into_raw(),
            }),
            corners: [
                view.left_top(),
                view.right_top(),
                view.right_bottom(),
                view.left_bottom(),
            ],
            tint: Rgba8::WHITE,
        };
        let png = crate::export::png(&sink, view, &[DrawOp::Image(op.clone())]).unwrap();
        assert_eq!(
            image::load_from_memory_with_format(&png, image::ImageFormat::Png)
                .unwrap()
                .into_rgba8(),
            pixels
        );
        for revision in 1..=8 {
            Arc::make_mut(&mut op.image).revision = revision;
            cache.draw(&op, view, 1., |_, bitmap| {
                assert_eq!(
                    bitmap.texture(&drops).as_bytes(0).unwrap().len(),
                    pixels.len()
                );
                uploaded += 1;
            });
        }
    }
    assert_eq!(uploaded, 16);
    assert!(!drops.0.borrow().is_empty());
    drop(cache);
    assert_eq!(drops.0.borrow().len(), uploaded);
}

#[test]
fn only_uploaded_images_are_queued_once_on_eviction_replacement_and_clear() {
    let drops = ImageDrops::default();
    let mut cache = Cache::<_, Bitmap, 2, 16>::default();
    let bitmap = || Bitmap::new(RgbaImage::new(1, 1));
    let first = cache.insert(1, bitmap(), 8).texture(&drops);
    cache.insert(2, bitmap(), 8);
    let other = cache.insert(3, bitmap(), 8).texture(&drops);
    assert!(Arc::ptr_eq(&drops.0.borrow()[0], &first));
    let last = cache.insert(3, bitmap(), 8).texture(&drops);
    assert!(Arc::ptr_eq(&drops.0.borrow()[1], &other));
    cache.clear();
    let queued = drops.0.take();
    assert_eq!(queued.len(), 3);
    assert!(Arc::ptr_eq(&queued[2], &last));
    let transient = cache.insert(4, bitmap(), 17).texture(&drops);
    assert!(Arc::ptr_eq(&drops.0.borrow()[0], &transient));
}

#[test]
fn lru_enforces_both_caps_and_recycles_replacements() {
    let mut c = Cache::<_, _, 2, 7>::default();
    c.insert(1, 10, 2);
    c.insert(2, 20, 2);
    assert_eq!(*c.get(&1).unwrap(), 10);
    c.insert(3, 30, 3);
    assert!(c.get(&2).is_none());
    c.insert(1, 11, 5);
    assert!(c.get(&3).is_none());
    assert_eq!(*c.get(&1).unwrap(), 11);
    assert_eq!((c.bytes, c.slots.len()), (5, 2));
    c.insert(4, 40, 9);
    assert!(c.get(&4).is_none());
}
