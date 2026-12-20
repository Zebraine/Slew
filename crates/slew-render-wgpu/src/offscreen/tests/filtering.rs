use super::*;
use slew_editor::{
    Font,
    scene::{Align, TextOp},
};

#[test]
fn fractional_edges_are_clamped_and_outside_uvs_use_dedicated_storage() -> Result<(), String> {
    with_gpu(|gpu| {
        let red = bitmap(2, 2, RED);
        let green = bitmap(2, 2, GREEN);
        let mut f = frame(vec![quad(&red, 0., 8.), quad(&green, 8., 16.)]);
        f.textures[0].dest = [0.4, 0.4, 7.6, 3.6];
        f.textures[1].dest = [8.4, 0.4, 15.6, 3.6];
        let pixels = gpu.render_rgba(&f)?;
        assert_eq!(gpu.cache_stats().atlas_entries, 2);
        assert_eq!(gpu.last_frame_stats().texture_draws, 1);
        for (x, _, color) in pixels.enumerate_pixels() {
            assert_eq!(*color, if x < 8 { RED } else { GREEN });
        }
        let mut outside = quad(&red, 4., 12.);
        outside.uv = [-1., 0., 3., 1.];
        f.textures.push(outside);
        f.draws.push(DrawBatch::Texture(2));
        f.draws.push(DrawBatch::Texture(0));
        for _ in 0..2 {
            let pixels = gpu.render_rgba(&f)?;
            for (x, _, color) in pixels.enumerate_pixels() {
                assert_eq!(*color, if x < 12 { RED } else { GREEN });
            }
            assert_eq!(gpu.cache_stats().atlas_entries, 2);
            assert_eq!(gpu.cache_stats().dedicated_bytes, 16);
            assert_eq!(gpu.last_frame_stats().texture_draws, 3);
        }
        // Resolve a non-finite UV without relying on driver-specific sampling.
        f.textures[1].uv[3] = f32::NAN;
        gpu.renderer.prepare(&gpu.device, &gpu.queue, &f);
        assert_eq!(gpu.cache_stats().dedicated_textures, 2);
        Ok(())
    })
}

const BG: u8 = 48;

// Independent bilinear coverage at a pixel center. White premultiplied
// texels have R = G = B = A, even along the transparent outline.
fn coverage(q: &TexturedQuad, x: u32, y: u32) -> f32 {
    let [left, top, right, bottom] = q.dest;
    let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
    if !(left..right).contains(&x) || !(top..bottom).contains(&y) {
        return 0.;
    }
    let image = &q.bitmap.rgba;
    let (w, h) = image.dimensions();
    let u = (x - left) * w as f32 / (right - left) - 0.5;
    let v = (y - top) * h as f32 / (bottom - top) - 0.5;
    let alpha = |x: f32, y: f32| {
        let pixel = image[((x as u32).min(w - 1), (y as u32).min(h - 1))];
        f32::from(pixel[3]) / 255.
    };
    let row = |y| {
        let t = u - u.floor();
        (1. - t) * alpha(u, y) + t * alpha(u + 1., y)
    };
    let t = v - v.floor();
    (1. - t) * row(v) + t * row(v + 1.)
}

#[test]
fn scaled_live_glyph_blends_by_coverage_in_both_target_formats() -> Result<(), String> {
    with_gpu(|gpu| {
        let rect = RectF::from_min_size(PointF::ZERO, Vec2F::new(96., 48.));
        let ops = [
            DrawOp::Rect {
                rect,
                radius: 0.,
                fill: Rgba8::new(BG, BG, BG, 255),
                stroke: Stroke::default(),
            },
            DrawOp::Text(TextOp::new(
                PointF::new(10.25, 8.25),
                Align::LeftTop,
                "Ag",
                Font::monospace(22.),
                Rgba8::new(255, 255, 255, 160),
            )),
        ];
        let mut f = GpuBatcher::new().record(&SceneSink::new(1.), rect, &ops, RasterMode::Live)?;
        assert_eq!(f.textures.len(), 1);
        // Force the same Live glyph through both upload paths without
        // changing coverage by a measurable fraction of a texel.
        for u in [0., -f32::EPSILON] {
            f.textures[0].uv[0] = u;
            check_glyph(gpu, &f)?;
        }
        assert_eq!(gpu.cache_stats().dedicated_textures, 1);
        Ok(())
    })
}

fn check_glyph(gpu: &mut OffscreenContext, f: &GpuFrame) -> Result<(), String> {
    let q = &f.textures[0];
    assert!((q.dest[2] - q.dest[0] - q.bitmap.rgba.width() as f32).abs() > 0.01);
    let unorm = gpu.render_rgba(f)?;
    let format = TextureFormat::Rgba8UnormSrgb;
    let target = Target::new(&gpu.device, f.width, f.height, format);
    WgpuRenderer::new(&gpu.device, format).render_to_view(&gpu.device, &gpu.queue, &target.view, f);
    let srgb = target.read(&gpu.device, &gpu.queue)?;
    let bg = f32::from(BG) / 255.;
    let linear_bg = ((bg + 0.055) / 1.055).powf(2.4);
    let mut edges = 0;
    for (x, y, pixel) in unorm.enumerate_pixels() {
        let a = coverage(q, x, y);
        if (0.01..0.5).contains(&a) {
            edges += 1;
        }
        let encoded = a + (1. - a) * bg;
        let linear = a + (1. - a) * linear_bg;
        let converted = 1.055 * linear.powf(1. / 2.4) - 0.055;
        for (actual, expected, tolerance) in [(pixel, encoded, 2), (&srgb[(x, y)], converted, 3)] {
            let expected = (expected * 255.).round() as u8;
            assert_eq!(actual[3], 255);
            for &channel in &actual.0[..3] {
                assert!(
                    channel >= BG && channel.abs_diff(expected) <= tolerance,
                    "at {x},{y} alpha {a} expected {expected}, got {actual:?}"
                );
            }
        }
    }
    assert!(edges > 30, "expected partially covered glyph edges");
    Ok(())
}
