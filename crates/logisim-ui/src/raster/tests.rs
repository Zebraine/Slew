use super::*;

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
