use super::*;
use slew_editor::{Vec2F, scene::DrawOp};

fn frame(width: u32, height: u32, value: u8) -> ImageOp {
    let view = RectF::from_min_size(PointF::ZERO, Vec2F::new(width as f32, height as f32));
    ImageOp {
        component: 1,
        image: Arc::new(PluginRaster {
            revision: 0,
            width,
            height,
            bounds: [[0, 0], [width as i32, height as i32]],
            pixels: vec![value; (width * height * 4) as usize],
        }),
        corners: [
            view.left_top(),
            view.right_top(),
            view.right_bottom(),
            view.left_bottom(),
        ],
        tint: Rgba8::WHITE,
    }
}

#[test]
fn superseded_frames_release_sources_immediately_and_tiles_on_the_next_miss() {
    let mut cache = RasterCache::default();
    let view = RectF::from_min_size(PointF::ZERO, Vec2F::splat(640.));
    // Different instances can share both a component ID and a revision.
    let paused = frame(160, 120, 255);
    let stale = frame(640, 480, 0);
    let sample = |cache: &mut RasterCache, op: &ImageOp| {
        let mut result = Vec::new();
        cache.draw(op, view, 1., |_, b| result.push(b.clone()));
        assert_eq!(result.len(), 1);
        result.pop().unwrap()
    };
    let fixed = sample(&mut cache, &paused);
    let replay = sample(&mut cache, &stale);
    let mut last = std::rc::Weak::new();
    for value in 1..=64 {
        let next = frame(640, 480, value);
        let source = Arc::downgrade(&next.image);
        let tile = sample(&mut cache, &next);
        assert!(last.upgrade().is_none());
        assert_eq!(tile.rgba.get_pixel(0, 0).0, [value; 4]);
        assert!(Rc::ptr_eq(&tile, &sample(&mut cache, &next)));
        assert!(Rc::ptr_eq(&fixed, &sample(&mut cache, &paused)));
        assert!(Rc::ptr_eq(&replay, &sample(&mut cache, &stale)));
        assert_eq!(
            cache.0.usage(),
            (3, fixed.cost() + replay.cost() + tile.cost())
        );
        last = Rc::downgrade(&tile);
        drop(next);
        assert!(source.upgrade().is_none());
    }
}

#[test]
fn zoomed_frame_reuses_tiles_across_pan_and_clipping() {
    let mut cache = RasterCache::default();
    let mut op = frame(640, 480, 42);
    let view = RectF::from_min_size(PointF::ZERO, Vec2F::new(640., 480.));
    let mut tiles = Vec::new();
    cache.draw(&op, view, 2., |_, b| tiles.push(b.clone()));
    assert_eq!(tiles.len(), 2);
    assert_eq!(tiles[0].rgba.dimensions(), (1024, 960));
    assert_eq!(tiles[1].rgba.dimensions(), (256, 960));
    cache.draw(&op, view, 1., |_, b| {
        assert_eq!(b.rgba.dimensions(), (640, 480))
    });
    for corner in &mut op.corners {
        corner.x -= 512.;
    }
    let mut visible = Vec::new();
    cache.draw(&op, view, 2., |p, b| visible.push((p, b.clone())));
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].0, PointF::ZERO);
    assert!(Rc::ptr_eq(&visible[0].1, &tiles[1]));
}

#[test]
fn large_plugin_frames_export_exact_pixels_and_release_evicted_attachments() {
    let sink = crate::SceneSink::new(1.);
    let owner = Rc::new(());
    let mut cache = RasterCache::default();
    let mut uploaded = 0;
    for (width, height) in [(160, 120), (640, 350)] {
        let view =
            RectF::from_min_size(PointF::new(0., 0.), Vec2F::new(width as f32, height as f32));
        let pixels = RgbaImage::from_fn(width, height, |x, y| Rgba([x as u8, y as u8, 42, 255]));
        let mut op = frame(width, height, 0);
        Arc::get_mut(&mut op.image)
            .unwrap()
            .pixels
            .clone_from(pixels.as_raw());
        let png = crate::cpu::png(&sink, view, &[DrawOp::Image(op.clone())]).unwrap();
        assert_eq!(
            image::load_from_memory_with_format(&png, image::ImageFormat::Png)
                .unwrap()
                .into_rgba8(),
            pixels
        );
        for revision in 1..=8 {
            Arc::make_mut(&mut op.image).revision = revision;
            cache.draw(&op, view, 1., |_, bitmap| {
                assert_eq!(bitmap.rgba.as_raw().len(), pixels.len());
                assert!(bitmap.attachment.get().is_none());
                bitmap.attachment(|| owner.clone());
                assert!(Rc::ptr_eq(
                    bitmap.attachment::<Rc<()>>(|| unreachable!()),
                    &owner
                ));
                uploaded += 1;
            });
        }
    }
    assert_eq!(uploaded, 16);
    assert!(Rc::strong_count(&owner) < uploaded + 1);
    drop(cache);
    assert_eq!(Rc::strong_count(&owner), 1);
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

#[test]
fn cache_evicts_least_recently_used_by_cost_and_bounds_metadata() {
    let mut cache = Cache::<_, _>::default();
    let limit = budget::TEXT;
    cache.insert(1, 1, limit / 2);
    cache.insert(2, 2, limit - limit / 2);
    assert_eq!(*cache.get(&1).unwrap(), 1);
    cache.insert(3, 3, 1);
    assert!(cache.get(&2).is_none());
    assert!(cache.get(&1).is_some());
    cache.insert(4, 4, limit + 1);
    assert!(cache.get(&4).is_none());
    for i in 5..2054 {
        cache.insert(i, i, 0);
    }
    assert!(cache.get(&1).is_none());
    assert!(cache.get(&2053).is_some());
}
