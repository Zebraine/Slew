use super::*;
use crate::TextureCache;
use slew_render::gpu_batch::{GridInstance, ShapeInstance, ShapeKind};

#[test]
fn shared_cache_across_formats_and_clear_with_live_bitmaps() -> Result<(), String> {
    with_gpu(|gpu| {
        let cache = TextureCache::new(&gpu.device);
        gpu.renderer =
            WgpuRenderer::with_cache(&gpu.device, TextureFormat::Rgba8Unorm, cache.clone());
        let format = TextureFormat::Rgba8UnormSrgb;
        let mut sibling = WgpuRenderer::with_cache(&gpu.device, format, cache.clone());
        let target = Target::new(&gpu.device, 16, 4, format);
        let frame = frame(vec![
            quad(&bitmap(256, 256, RED), 0., 16.),
            quad(&bitmap(257, 1, BLUE), 4., 16.),
            quad(&bitmap(1, 1, GREEN), 8., 12.),
        ]);
        let before = gpu.render_rgba(&frame)?;
        let used = cache.stats();
        assert_eq!(
            (
                used.atlas_pages,
                used.atlas_entries,
                used.dedicated_textures
            ),
            (1, 2, 1)
        );
        assert_eq!(used.atlas_bytes, 2048 * 2048 * 4);
        assert_eq!(used.dedicated_bytes, 257 * 4);
        for (x, color) in [(0, RED), (4, BLUE), (8, GREEN), (12, BLUE)] {
            assert_eq!(before[(x, 2)], color);
        }
        sibling.render_to_view(&gpu.device, &gpu.queue, &target.view, &frame);
        assert_eq!(target.read(&gpu.device, &gpu.queue)?, before);
        assert_eq!(sibling.cache_stats(), used);

        // Displace attachments with an unrelated cache, then return to the shared one.
        let mut other = WgpuRenderer::new(&gpu.device, format);
        other.render_to_view(&gpu.device, &gpu.queue, &target.view, &frame);
        assert_eq!(other.cache_stats(), used);
        assert_eq!(gpu.render_rgba(&frame)?, before);
        assert_eq!(gpu.cache_stats(), used);

        gpu.clear_textures();
        assert_eq!(gpu.last_frame_stats(), FrameStats::default());
        assert!(gpu.renderer.textures.is_empty() && gpu.renderer.draws.is_empty());
        assert_eq!(
            cache.stats(),
            TextureCacheStats {
                generation: used.generation + 1,
                ..Default::default()
            }
        );
        assert_eq!(gpu.render_rgba(&frame)?, before);
        sibling.render_to_view(&gpu.device, &gpu.queue, &target.view, &frame);
        assert_eq!(target.read(&gpu.device, &gpu.queue)?, before);
        assert_eq!(
            cache.stats(),
            TextureCacheStats {
                generation: used.generation + 1,
                ..used
            }
        );
        Ok(())
    })
}

#[test]
fn prepare_sweeps_dead_dedicated_uploads() -> Result<(), String> {
    with_gpu(|gpu| {
        let tall = bitmap(1, 257, WHITE);
        gpu.render_and_wait(&frame(vec![quad(&tall, 0., 16.)]))?;
        let empty = frame(vec![]);
        gpu.render_and_wait(&empty)?;
        assert_eq!(gpu.cache_stats().dedicated_bytes, 257 * 4);
        drop(tall);
        gpu.renderer.prepare(&gpu.device, &gpu.queue, &empty);
        assert_eq!(gpu.cache_stats(), TextureCacheStats::default());
        Ok(())
    })
}

#[test]
fn repack_preserves_prepared_sibling_and_spills_only_after_retry() -> Result<(), String> {
    with_gpu(|gpu| {
        let cache = TextureCache::small(&gpu.device, 4, 2);
        let format = TextureFormat::Rgba8Unorm;
        let mut sibling = WgpuRenderer::with_cache(&gpu.device, format, cache.clone());
        gpu.renderer = WgpuRenderer::with_cache(&gpu.device, format, cache.clone());
        let target = Target::new(&gpu.device, 16, 4, format);
        let red = bitmap(2, 2, RED);
        let green = bitmap(2, 2, GREEN);
        let blue = bitmap(2, 2, BLUE);
        let white = bitmap(2, 2, WHITE);
        let old = frame(vec![quad(&red, 0., 8.), quad(&green, 8., 16.)]);
        sibling.prepare(&gpu.device, &gpu.queue, &old);
        let full = TextureCacheStats {
            atlas_pages: 2,
            atlas_entries: 2,
            atlas_bytes: 128,
            ..Default::default()
        };
        assert_eq!(cache.stats(), full);
        // Green moves from page 1 to page 0. Its already resolved instance
        // must be rebuilt when blue triggers the reset.
        let next = frame(vec![quad(&green, 0., 8.), quad(&blue, 8., 16.)]);
        let pixels = gpu.render_rgba(&next)?;
        assert_eq!((pixels[(1, 1)], pixels[(9, 1)]), (GREEN, BLUE));
        assert_eq!(
            cache.stats(),
            TextureCacheStats {
                generation: 1,
                atlas_resets: 1,
                ..full
            }
        );

        let huge = frame(vec![
            quad(&blue, 0., 4.),
            quad(&white, 4., 8.),
            quad(&red, 8., 12.),
            quad(&green, 12., 16.),
        ]);
        let pixels = gpu.render_rgba(&huge)?;
        assert_eq!(
            cache.stats(),
            TextureCacheStats {
                generation: 2,
                atlas_resets: 2,
                dedicated_textures: 2,
                dedicated_bytes: 32,
                ..full
            }
        );
        for (x, color) in [(0, BLUE), (4, WHITE), (8, RED), (12, GREEN)] {
            assert_eq!(pixels[(x, 2)], color);
        }
        sibling.submit(&gpu.device, &gpu.queue, &target.view);
        let pixels = target.read(&gpu.device, &gpu.queue)?;
        assert_eq!((pixels[(1, 1)], pixels[(9, 1)]), (RED, GREEN));
        Ok(())
    })
}

#[test]
fn adjacent_runs_respect_order_clips_and_pipeline_changes() -> Result<(), String> {
    use DrawBatch::{Clip, Grid, Shapes, Texture};
    with_gpu(|gpu| {
        let wide = bitmap(257, 1, BLUE);
        let mut f = frame(vec![
            quad(&bitmap(1, 1, RED), 0., 16.),
            quad(&bitmap(1, 1, GREEN), 0., 16.),
            quad(&bitmap(1, 1, WHITE), 8., 16.),
            quad(&wide, 10., 14.),
            quad(&wide, 12., 16.),
        ]);
        f.shapes.push(ShapeInstance {
            bounds: [4., 0., 16., 4.],
            fill: [1., 1., 0., 1.],
            stroke_color: [0.; 4],
            radius: 0.,
            stroke_width: 0.,
            stroke_offset: 0.,
            kind: ShapeKind::Rect as u32,
        });
        f.grids.push(GridInstance {
            bounds: [0., 0., 16., 4.],
            origin: [5.5, 1.5],
            spacing: 20.,
            dot_size: 1.,
            color: [1., 0., 1., 1.],
        });
        f.clips.push(RectF::from_min_max(
            PointF::new(14., 0.),
            PointF::new(16., 4.),
        ));
        f.clips.push(RectF::EMPTY);
        f.draws = vec![
            Texture(1),
            Texture(0),
            Shapes(0..1),
            Texture(2),
            Grid(0),
            Texture(2),
            Texture(4),
            Texture(3),
            Texture(3),
            Texture(2),
            Clip(1),
            Texture(0),
            Texture(1),
            Clip(2),
            Texture(0),
            Grid(0),
            Shapes(0..1),
        ];
        // Leave part of the blue dedicated run visible through the final white quad.
        f.textures[2].dest[2] = 11.;
        let pixels = gpu.render_rgba(&f)?;
        for (x, color) in [
            (0, RED),
            (4, Rgba([255, 255, 0, 255])),
            (5, Rgba([255, 0, 255, 255])),
            (8, WHITE),
            (10, WHITE),
            (11, BLUE),
            (13, BLUE),
            (14, GREEN),
        ] {
            assert_eq!(pixels[(x, 1)], color, "x={x}");
        }
        assert_eq!(
            gpu.last_frame_stats(),
            FrameStats {
                draws: 8,
                shape_draws: 1,
                grid_draws: 1,
                texture_draws: 6,
                texture_quads: 10,
                bind_group_switches: 3,
            }
        );
        Ok(())
    })
}
