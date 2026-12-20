use super::*;
use slew_render::raster::Cache;

#[test]
fn only_uploaded_images_are_queued_once_on_eviction_replacement_and_clear() {
    let drops = ImageDrops::default();
    let mut cache = Cache::<_, Bitmap, 2, 16>::default();
    let bitmap = || Bitmap::new(RgbaImage::new(1, 1));
    let first = bitmap_texture(&cache.insert(1, bitmap(), 8), &drops);
    cache.insert(2, bitmap(), 8);
    let other = bitmap_texture(&cache.insert(3, bitmap(), 8), &drops);
    assert!(Arc::ptr_eq(&drops.0.borrow()[0], &first));
    let last = bitmap_texture(&cache.insert(3, bitmap(), 8), &drops);
    assert!(Arc::ptr_eq(&drops.0.borrow()[1], &other));
    cache.clear();
    let queued = drops.0.take();
    assert_eq!(queued.len(), 3);
    assert!(Arc::ptr_eq(&queued[2], &last));
    let transient = bitmap_texture(&cache.insert(4, bitmap(), 17), &drops);
    assert!(Arc::ptr_eq(&drops.0.borrow()[0], &transient));
}
