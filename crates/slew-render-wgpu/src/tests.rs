use super::*;
use slew_editor::{PointF, RectF, Vec2F};
use slew_render::gpu_batch::scissor_in_target;
use std::mem::offset_of;

#[test]
fn upload_records_match_batch_layout() {
    fn layout<T: Pod + Zeroable>() -> (usize, usize) {
        (size_of::<T>(), align_of::<T>())
    }
    assert_eq!(layout::<Uniform>(), (32, 16));
    assert_eq!(offset_of!(Uniform, viewport), 0);
    assert_eq!(offset_of!(Uniform, scale), 8);
    assert_eq!(offset_of!(Uniform, is_srgb), 12);
    assert_eq!(offset_of!(Uniform, origin), 16);
    assert_eq!(offset_of!(Uniform, target_size), 24);
    assert_eq!(layout::<GpuShape>(), (64, 16));
    assert_eq!(offset_of!(GpuShape, bounds), 0);
    assert_eq!(offset_of!(GpuShape, fill), 16);
    assert_eq!(offset_of!(GpuShape, stroke_color), 32);
    assert_eq!(offset_of!(GpuShape, radius), 48);
    assert_eq!(offset_of!(GpuShape, stroke_width), 52);
    assert_eq!(offset_of!(GpuShape, stroke_offset), 56);
    assert_eq!(offset_of!(GpuShape, kind), 60);
    assert_eq!(layout::<GpuGrid>(), (48, 16));
    assert_eq!(offset_of!(GpuGrid, bounds), 0);
    assert_eq!(offset_of!(GpuGrid, origin), 16);
    assert_eq!(offset_of!(GpuGrid, spacing), 24);
    assert_eq!(offset_of!(GpuGrid, dot_size), 28);
    assert_eq!(offset_of!(GpuGrid, color), 32);
}

#[test]
fn scissor_uses_frame_origin_and_dpi() {
    let view = RectF::from_min_size(PointF::new(-40., -20.), Vec2F::new(40.1, 20.1));
    let scissor = |clip, viewport, scale, w, h| {
        scissor_in_target(clip, viewport, scale, (w, h), RenderTarget::full(w, h))
    };
    let apply = |x, y, w, h| {
        scissor(
            RectF::from_min_size(PointF::new(x, y), Vec2F::new(w, h)),
            view,
            1.5,
            61,
            31,
        )
    };
    assert_eq!(scissor(view, view, 1.5, 61, 31), Some([0, 0, 61, 31]));
    assert_eq!(apply(-38., -17., 18., 10.), Some([3, 5, 27, 15]));
    assert_eq!(apply(-80., -40., 60., 30.), Some([0, 0, 30, 15]));
    assert_eq!(apply(-20., -10., 50., 50.), Some([30, 15, 31, 16]));
    assert_eq!(apply(-1., -10., 0., 5.), None);
    assert_eq!(apply(1., 1., 10., 10.), None);
    assert_eq!(apply(-100., -90., 5., 4.), None);
    assert_eq!(apply(-30., -10., 0.1, 5.), None);
    assert_eq!(scissor(RectF::EMPTY, view, 1.5, 61, 31), None);
}

#[test]
fn clipped_strokes_and_transparent_readback() -> Result<(), String> {
    use slew_editor::{
        Rgba8,
        scene::{DrawOp, Stroke},
    };
    use slew_render::{SceneSink, gpu_batch::GpuBatcher, text::RasterMode};
    let mut gpu = match OffscreenContext::try_new() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("Skipping GPU geometry check: {e}");
            return Ok(());
        }
    };
    let viewport = RectF::from_min_size(PointF::new(-8., -6.), Vec2F::new(32., 24.));
    let pt = |x, y| viewport.min + Vec2F::new(x, y);
    let stroke = Stroke::new(4., Rgba8::new(255, 0, 0, 128));
    let ops = [
        DrawOp::PushClip(RectF::from_min_max(pt(5., 1.), pt(12., 10.))),
        DrawOp::Line {
            points: [pt(0., 5.), pt(20., 5.)],
            stroke,
        },
        DrawOp::PopClip,
        DrawOp::PushClip(RectF::from_min_max(pt(1., 1.), pt(1.1, 10.))),
        DrawOp::Rect {
            rect: viewport,
            radius: 0.,
            fill: Rgba8::WHITE,
            stroke: Stroke::default(),
        },
        DrawOp::PopClip,
        DrawOp::Line {
            points: [pt(8., 12.), pt(16., 20.)],
            stroke,
        },
    ];
    let frame =
        GpuBatcher::new().record(&SceneSink::new(1.5), viewport, &ops, RasterMode::Exact)?;
    let pixels = gpu.render_rgba(&frame)?;
    assert_eq!(pixels.dimensions(), (48, 36));
    for (x, y) in [(8, 7), (17, 7), (12, 18), (23, 29)] {
        assert_eq!(pixels[(x, y)].0, [255, 0, 0, 128]);
    }
    for (x, y) in [(7, 7), (18, 7), (11, 17), (24, 30), (1, 1)] {
        assert_eq!(pixels[(x, y)].0, [0; 4]);
    }
    Ok(())
}

#[test]
fn native_scene_parity() -> support::Result<()> {
    let mut gpu = match OffscreenContext::try_new() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("Skipping native GPU parity: {e}");
            return Ok(());
        }
    };
    println!(
        "GPU {} {:?}",
        gpu.adapter_info.name, gpu.adapter_info.backend
    );
    for case in support::CASES {
        let fixture = case.load()?;
        let m = support::parity(&mut gpu, &fixture)?;
        // Allow shader rounding differences and tiny-skia edge quantization.
        let (exact, within_four, max, mean) = match case {
            support::Case::Counter => (98., 99., 48, 0.18),
            support::Case::Pipeline => (95., 99.5, 112, 0.08),
            support::Case::Lumen => (98., 99., 144, 0.18),
            support::Case::Symbol => (99., 99.8, 64, 0.02),
        };
        assert!(
            m.exact >= exact && m.within_four >= within_four && m.max <= max && m.mean <= mean,
            "{} pixel mismatch {m:?}",
            case.name()
        );
    }
    Ok(())
}

mod live;
