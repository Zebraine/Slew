use super::*;
use image::{Rgba, RgbaImage};
use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer};
use slew_editor::RectF;
use slew_editor::{PointF, Vec2F};
use slew_render::gpu_batch::DrawBatch;
use slew_render::{
    SceneSink,
    gpu_batch::{GpuBatcher, TexturedQuad},
    raster::Bitmap,
    text::RasterMode,
};
use std::rc::Rc;

#[test]
fn translate_all_backends() {
    let src = CANVAS_WGSL;
    for name in [
        "shape_vertex",
        "shape_fragment",
        "grid_vertex",
        "grid_fragment",
        "quad_vertex",
        "quad_fragment",
    ] {
        let entry_point = Some(name.to_string());
        assert!(
            !rune_wgsl::compile_to_spv(
                src,
                &rune_wgsl::SpvOptions {
                    entry_point: entry_point.clone(),
                    ..Default::default()
                }
            )
            .unwrap()
            .is_empty()
        );
        assert!(
            !rune_wgsl::compile_to_msl(
                src,
                &rune_wgsl::MslOptions {
                    entry_point: entry_point.clone(),
                    ..Default::default()
                }
            )
            .unwrap()
            .source
            .is_empty()
        );
        assert!(
            !rune_wgsl::compile_to_hlsl(
                src,
                &rune_wgsl::HlslOptions {
                    entry_point,
                    ..Default::default()
                }
            )
            .unwrap()
            .source
            .is_empty()
        );
    }
}

#[test]
fn atlas_clip_coalesce_share_clear() {
    let gpu = Gpu::try_with_features(Gpu::instance(), None, gpu::Features::empty()).unwrap();
    let (d, q) = (&gpu.device, &gpu.queue);
    d.on_uncaptured_error(std::sync::Arc::new(|e| panic!("GPU: {e:?}")));
    let ui = Renderer::new(d, OFFSCREEN_FORMAT);
    let off = Offscreen::new(d, 32, 12);
    let cache = TextureCache::small(d, 32, 1);
    let mut canvas = Canvas::with_cache(d, OFFSCREEN_FORMAT, cache.clone());
    let mut sibling = Canvas::with_cache(d, OFFSCREEN_FORMAT, cache);
    let rect = RectF::from_min_size(PointF::ZERO, Vec2F::new(16., 4.));
    let mut f = GpuBatcher::new()
        .record(&SceneSink::new(1.), rect, &[], RasterMode::Live)
        .unwrap();
    for (i, rgba) in [[255, 0, 0, 255], [0, 255, 0, 255]].into_iter().enumerate() {
        let x = i as f32 * 8.;
        f.textures.push(TexturedQuad {
            dest: [x, 0., x + 8., 4.],
            uv: [0., 0., 1., 1.],
            bitmap: Rc::new(Bitmap::new(RgbaImage::from_pixel(2, 2, Rgba(rgba)))),
        });
        f.draws.push(DrawBatch::Texture(i as u32));
    }
    for renderer in [&mut canvas, &mut sibling] {
        renderer.prepare(
            d,
            q,
            &f,
            RenderTarget::embedded([3., 2.], [32, 12], [3, 2, 14, 4], Some([4, 0, 28, 12])),
        );
        assert_eq!(renderer.last_frame_stats().texture_draws, 1);
        assert_eq!(renderer.cache_stats().atlas_entries, 2);
    }
    // Prepared bindings survive pruning the last bitmap owner and clearing the atlas.
    f.textures.clear();
    f.draws.clear();
    for _ in 0..120 {
        canvas.prepare(d, q, &f, RenderTarget::full(32, 12));
    }
    assert_eq!(canvas.cache.owners(), 0);
    assert_eq!(canvas.cache_stats().atlas_entries, 2);
    canvas.clear_textures();
    assert_eq!(sibling.cache_stats().atlas_pages, 0);
    for (restore, right) in [(false, 17), (true, 19)] {
        let mut enc = d.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&gpu::RenderPassDescriptor {
                color_attachments: &[Some(gpu::RenderPassColorAttachment {
                    view: &off.view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: gpu::Operations {
                        load: gpu::LoadOp::Clear(gpu::Color::TRANSPARENT),
                        store: gpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            sibling.render(&mut pass, [4, 0, 28, 12]);
            // Replaying the last quad must reach x=17,18 outside the embedded
            // slot when the surrounding Rune scissor has been restored.
            if restore {
                pass.draw(0..4, 1..2);
            }
        }
        off.copy(&mut enc);
        ui.submit(q, enc);
        let pixels = off.read(d);
        for (i, px) in pixels.as_chunks::<4>().0.iter().enumerate() {
            let (x, y) = (i % 32, i / 32);
            let expected = if !(4..right).contains(&x) || !(2..6).contains(&y) {
                [0; 4]
            } else if x < 11 {
                [255, 0, 0, 255]
            } else {
                [0, 255, 0, 255]
            };
            assert_eq!(*px, expected, "at {x},{y} restore={restore}");
        }
    }
}

#[test]
fn plugin_displays_replay_live_snapshots_without_reuploading() {
    use slew_editor::{
        Rgba8,
        scene::{DrawOp, ImageOp, PluginRaster},
    };
    use std::sync::Arc;

    let gpu = Gpu::try_with_features(Gpu::instance(), None, gpu::Features::empty()).unwrap();
    let (d, q) = (&gpu.device, &gpu.queue);
    let ui = Renderer::new(d, OFFSCREEN_FORMAT);
    let off = Offscreen::new(d, 32, 16);
    let mut canvas = Canvas::new(d, OFFSCREEN_FORMAT);
    let sink = SceneSink::new(2.);
    let view = RectF::from_min_size(PointF::ZERO, Vec2F::new(16., 8.));
    let display = |x: f32, red| {
        let rect = RectF::from_min_size(PointF::new(x, -1.), Vec2F::splat(8.));
        DrawOp::Image(ImageOp {
            component: 1,
            image: Arc::new(PluginRaster {
                revision: 1,
                width: 2,
                height: 1,
                bounds: [[0, 0], [8, 8]],
                pixels: vec![red, 0, 0, 255, 0, 255, 0, 255],
            }),
            corners: [
                rect.right_top(),
                rect.right_bottom(),
                rect.left_bottom(),
                rect.left_top(),
            ],
            tint: Rgba8::new(128, 255, 255, 255),
        })
    };
    let paused = [display(0., 255), display(8., 80)];
    let replacement = [display(0., 50), paused[1].clone()];
    let mut batcher = GpuBatcher::new();
    let mut replay = |ops: &[DrawOp], uploads| {
        let frame = batcher.record(&sink, view, ops, RasterMode::Live).unwrap();
        canvas.prepare(d, q, &frame, RenderTarget::full(32, 16));
        assert_eq!(canvas.cache_stats().atlas_entries, uploads);
        assert_eq!(canvas.cache_stats().atlas_resets, 0);
        let mut enc = d.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&gpu::RenderPassDescriptor {
                color_attachments: &[Some(gpu::RenderPassColorAttachment {
                    view: &off.view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: gpu::Operations {
                        load: gpu::LoadOp::Clear(gpu::Color::TRANSPARENT),
                        store: gpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            canvas.render(&mut pass, [0, 0, 32, 16]);
        }
        off.copy(&mut enc);
        ui.submit(q, enc);
        let pixels = off.read(d);
        let png = slew_render::cpu::png(&sink, view, ops).unwrap();
        assert_eq!(
            pixels,
            image::load_from_memory(&png)
                .unwrap()
                .into_rgba8()
                .into_raw()
        );
        pixels
    };
    let first = replay(&paused, 2);
    assert_eq!(first, replay(&paused, 2));
    assert_ne!(first, replay(&replacement, 3));
    assert_eq!(first, replay(&paused, 3));
}

#[test]
fn srgb_coverage_and_spill() {
    let gpu = Gpu::try_with_features(Gpu::instance(), None, gpu::Features::empty()).unwrap();
    let (d, q) = (&gpu.device, &gpu.queue);
    d.on_uncaptured_error(std::sync::Arc::new(|e| panic!("GPU: {e:?}")));
    let rect = RectF::from_min_size(PointF::ZERO, Vec2F::new(12., 4.));
    let mut f = GpuBatcher::new()
        .record(&SceneSink::new(1.), rect, &[], RasterMode::Live)
        .unwrap();
    // Exactly one padded 2×2 slot fits. Two separate allocations force repack then spill.
    for _ in 0..2 {
        f.textures.push(TexturedQuad {
            dest: [0., 0., 12., 4.],
            uv: [0., 0., 1., 1.],
            bitmap: Rc::new(Bitmap::new(RgbaImage::from_pixel(
                2,
                2,
                Rgba([128, 128, 128, 128]),
            ))),
        });
    }
    f.textures[0].dest[2] = 6.;
    f.textures[1].dest[0] = 6.;
    f.draws
        .extend([DrawBatch::Texture(0), DrawBatch::Texture(1)]);
    for (format, expected) in [
        (OFFSCREEN_FORMAT, 64u8),
        (gpu::TextureFormat::Rgba8UnormSrgb, 93u8),
    ] {
        let ui = Renderer::new(d, format);
        let off = Offscreen::with_format(d, 12, 4, format);
        let mut canvas = Canvas::with_cache(d, format, TextureCache::small(d, 4, 1));
        canvas.prepare(d, q, &f, RenderTarget::full(12, 4));
        assert_eq!(canvas.cache_stats().atlas_resets, 1);
        assert_eq!(canvas.cache_stats().dedicated_textures, 1);
        assert_eq!(canvas.last_frame_stats().texture_draws, 2);
        let mut enc = d.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&gpu::RenderPassDescriptor {
                color_attachments: &[Some(gpu::RenderPassColorAttachment {
                    view: &off.view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: gpu::Operations {
                        load: gpu::LoadOp::Clear(gpu::Color::BLACK),
                        store: gpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            canvas.render(&mut pass, [0, 0, 12, 4]);
        }
        off.copy(&mut enc);
        ui.submit(q, enc);
        let bytes = off.read(d);
        for p in bytes.as_chunks::<4>().0 {
            assert!(
                p[0].abs_diff(expected) <= 1 && p[0] == p[1] && p[1] == p[2] && p[3] == 255,
                "{format:?} {p:?}"
            );
        }
    }
}

#[test]
fn atlas_growth_preserves_page_local_uvs() {
    let gpu = Gpu::try_with_features(Gpu::instance(), None, gpu::Features::empty()).unwrap();
    let cache = TextureCache::new(&gpu.device);
    let mut frame = GpuFrame::default();
    let mut groups = vec![];
    let mut quads = vec![];
    for count in 1..=11 {
        // One padded square fits the first page and nine fit the next.
        frame.textures.push(TexturedQuad {
            dest: [0., 0., 256., 256.],
            uv: [0., 0., 1., 1.],
            bitmap: Rc::new(Bitmap::new(RgbaImage::new(256, 256))),
        });
        cache.resolve(&gpu.queue, &frame, &mut groups, &mut quads);
        assert_eq!(
            groups.len(),
            1 + (count > 1) as usize + (count > 10) as usize
        );
        assert_eq!(quads[0].1.uv, [1., 1., 257., 257.].map(|n| n / 512.));
    }
    assert_eq!(quads[1].1.uv, [1., 1., 257., 257.].map(|n| n / 1024.));
    assert_eq!(quads[10].1.uv, [1., 1., 257., 257.].map(|n| n / 2048.));
    assert_eq!(cache.stats().atlas_bytes, 21 * 1024 * 1024);
    assert_eq!(cache.stats().atlas_resets, 0);
}

#[test]
fn identical_instances_skip_writes_and_tick_repack_replans_bindings() {
    use slew_render::gpu_batch::{GridInstance, ShapeInstance};
    let gpu = Gpu::try_with_features(Gpu::instance(), None, gpu::Features::empty()).unwrap();
    let (d, q) = (&gpu.device, &gpu.queue);
    let mut canvas = Canvas::with_cache(d, OFFSCREEN_FORMAT, TextureCache::small(d, 4, 1));
    let rect = RectF::from_min_size(PointF::ZERO, Vec2F::splat(8.));
    let mut f = GpuBatcher::new()
        .record(&SceneSink::new(1.), rect, &[], RasterMode::Live)
        .unwrap();
    f.grids.push(GridInstance {
        bounds: [0., 0., 8., 8.],
        origin: [1., 1.],
        spacing: 4.,
        dot_size: 1.,
        color: [1.; 4],
    });
    f.shapes.push(ShapeInstance {
        bounds: [2., 2., 4., 4.],
        fill: [1.; 4],
        stroke_color: [0.; 4],
        radius: 0.,
        stroke_width: 0.,
        stroke_offset: 0.,
        kind: 0,
    });
    let bitmap = |value| {
        Rc::new(Bitmap::new(RgbaImage::from_pixel(
            2,
            2,
            Rgba([value, 0, 0, 255]),
        )))
    };
    f.textures.push(TexturedQuad {
        dest: [4., 4., 6., 6.],
        uv: [0., 0., 1., 1.],
        bitmap: bitmap(255),
    });
    f.draws.extend([
        DrawBatch::Grid(0),
        DrawBatch::Shapes(0..1),
        DrawBatch::Texture(0),
    ]);
    let target = RenderTarget::full(8, 8);
    let writes = |c: &Canvas| [c.grids.writes, c.shapes.writes, c.quads.writes];
    canvas.prepare(d, q, &f, target);
    canvas.prepare(d, q, &f, target);
    assert_eq!(writes(&canvas), [1, 1, 1]);
    f.shapes[0].fill[0] = 0.;
    canvas.prepare_tick(d, q, &f, target, &[]);
    assert_eq!(canvas.rebinds, 2);
    assert_eq!(writes(&canvas), [1, 2, 1]);
    f.textures[0].bitmap = bitmap(0);
    canvas.prepare_tick(d, q, &f, target, &[0]);
    assert_eq!(canvas.rebinds, 3);
    assert_eq!(canvas.cache_stats().atlas_resets, 1);
    assert!(canvas.bindings_current());
    // The new page reuses the same UV coordinates.
    assert_eq!(writes(&canvas), [1, 2, 1]);
    f.textures[0].dest[0] += 0.5;
    canvas.prepare_tick(d, q, &f, target, &[0]);
    assert_eq!(writes(&canvas), [1, 2, 2]);
}

pub(crate) fn readback(
    gpu: &Gpu,
    canvas: &Canvas,
    format: gpu::TextureFormat,
    [w, h]: [u32; 2],
) -> Vec<u8> {
    let d = &gpu.device;
    let renderer = Renderer::new(d, format);
    let off = Offscreen::with_format(d, w, h, format);
    let mut encoder = d.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&gpu::RenderPassDescriptor {
            color_attachments: &[Some(gpu::RenderPassColorAttachment {
                view: &off.view,
                resolve_target: None,
                depth_slice: None,
                ops: gpu::Operations {
                    load: gpu::LoadOp::Clear(gpu::Color::TRANSPARENT),
                    store: gpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        canvas.render(&mut pass, [0, 0, w, h]);
    }
    off.copy(&mut encoder);
    renderer.submit(&gpu.queue, encoder);
    off.read(d)
}

#[test]
fn document_blends_in_premultiplied_srgba_before_target_conversion() {
    use slew_editor::{
        Rgba8, SignalTone,
        drawing::wire_strokes,
        scene::{DrawOp, Stroke},
    };
    let gpu = Gpu::try_with_features(Gpu::instance(), None, gpu::Features::empty()).unwrap();
    eprintln!("adapter {:?}", gpu.device.adapter_info());
    let (d, q) = (&gpu.device, &gpu.queue);
    let view = RectF::from_min_size(PointF::ZERO, Vec2F::new(40., 20.));
    let sink = SceneSink::new(2.);
    let rect = |rect, fill| DrawOp::Rect {
        rect,
        fill,
        radius: 0.,
        stroke: Stroke::default(),
    };
    let color = Rgba8::from_rgb(12, 212, 75);
    let (stroke, halo) = wire_strokes(Some(SignalTone::High), false, color, false);
    let points = [PointF::new(1., 10.), PointF::new(39., 10.)];
    let ops = [
        rect(view, Rgba8::from_rgb(232, 227, 249)),
        rect(view.shrink(2.), Rgba8::new(24, 30, 64, 128)),
        DrawOp::Line {
            points,
            stroke: halo.unwrap(),
        },
        DrawOp::Line { points, stroke },
    ];
    let cpu = slew_render::cpu::render(&sink, view, &ops).unwrap();
    let frame = GpuBatcher::new()
        .record(&sink, view, &ops, RasterMode::Exact)
        .unwrap();
    for format in [OFFSCREEN_FORMAT, gpu::TextureFormat::Rgba8UnormSrgb] {
        let mut canvas = Canvas::new(d, format);
        canvas.prepare(d, q, &frame, RenderTarget::full(80, 40));
        let gpu = readback(&gpu, &canvas, format, [80, 40]);
        let mut max = 0;
        for y in [1, 8, 16, 20] {
            let i = (y * 80 + 40) * 4;
            let (a, b) = (&cpu.data()[i..i + 4], &gpu[i..i + 4]);
            let diff = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            eprintln!("blend {format:?} y={y} CPU={a:?} GPU={b:?} max={diff}");
            max = max.max(diff);
        }
        assert!(max <= 1);
    }
}

mod parity;

#[test]
fn fractional_clip_and_endpoint_grid_match_the_physical_scissor() {
    use slew_editor::{
        Rgba8,
        scene::{DrawOp, GridDots, Stroke},
    };
    let gpu = Gpu::try_with_features(Gpu::instance(), None, gpu::Features::empty()).unwrap();
    let (d, q) = (&gpu.device, &gpu.queue);
    let view = RectF::from_min_size(PointF::new(-2., 3.), Vec2F::new(32., 24.));
    for format in [OFFSCREEN_FORMAT, gpu::TextureFormat::Rgba8UnormSrgb] {
        let mut canvas = Canvas::new(d, format);
        for scale in [1., 1.25, 2.] {
            let sink = SceneSink::new(scale);
            let mut batcher = GpuBatcher::new();
            let ops = [
                DrawOp::Grid(GridDots {
                    viewport: view,
                    first: view.min,
                    spacing: 8.,
                    color: Rgba8::WHITE,
                }),
                DrawOp::PushClip(view.shrink(3.5 / scale)),
                DrawOp::Rect {
                    rect: view,
                    radius: 0.,
                    fill: Rgba8::from_rgb(5, 7, 9),
                    stroke: Stroke::default(),
                },
                DrawOp::PopClip,
            ];
            let cpu = slew_render::cpu::render(&sink, view, &ops).unwrap();
            let frame = batcher
                .record(&sink, view, &ops, RasterMode::Exact)
                .unwrap();
            let (w, h) = (frame.width, frame.height);
            let target = RenderTarget::embedded(
                [2., 1.],
                [w + 4, h + 2],
                [2, 1, w, h],
                Some([2, 1, w - 1, h]),
            );
            canvas.prepare(d, q, &frame, target);
            let data = readback(&gpu, &canvas, format, target.size);
            for (i, px) in data.as_chunks::<4>().0.iter().enumerate() {
                let (x, y) = (i as u32 % (w + 4), i as u32 / (w + 4));
                if !(2..w + 1).contains(&x) || !(1..h + 1).contains(&y) {
                    assert_eq!(px, &[0; 4]);
                    continue;
                }
                let idx = ((y - 1) * w + x - 2) as usize * 4;
                let expected = &cpu.data()[idx..idx + 4];
                // On a transparent sRGB attachment coverage is stored in alpha.
                assert!(
                    px[3].abs_diff(expected[3]) <= 1,
                    "{format:?} {scale} {x},{y} {px:?} vs {expected:?}"
                );
                if px[3] == 255 {
                    assert_eq!(px, expected);
                }
            }
        }
    }
}
