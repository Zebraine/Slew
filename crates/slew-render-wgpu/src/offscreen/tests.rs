use super::*;
use image::Rgba;
use slew_editor::{
    PointF, RectF, Rgba8, Vec2F,
    scene::{DrawOp, Stroke},
};
use slew_render::{
    SceneSink,
    gpu_batch::{DrawBatch, GpuBatcher, TexturedQuad},
    raster::Bitmap,
    text::RasterMode,
};
use std::rc::Rc;

#[test]
fn srgb_blending_and_bitmap_reuse_across_renderers() -> Result<(), String> {
    let mut gpu = match OffscreenContext::try_new() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("Skipping GPU color check: {e}");
            return Ok(());
        }
    };
    let rect = RectF::from_min_size(PointF::ZERO, Vec2F::new(17., 4.));
    let solid = |rect, fill| DrawOp::Rect {
        rect,
        radius: 0.,
        fill,
        stroke: Stroke::default(),
    };
    let patch = RectF::from_min_size(PointF::ZERO, Vec2F::splat(1.));
    let ops = [
        solid(rect, Rgba8::new(64, 128, 192, 255)),
        solid(patch, Rgba8::new(255, 255, 255, 128)),
    ];
    let mut frame = GpuBatcher::new().record(&SceneSink::new(1.), rect, &ops, RasterMode::Exact)?;
    let bitmap = Rc::new(Bitmap::new(
        RgbaImage::from_raw(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255]).unwrap(),
    ));
    for dest in [[2., 1., 4., 2.], [4., 1., 14., 3.]] {
        frame
            .draws
            .push(DrawBatch::Texture(frame.textures.len() as u32));
        frame.textures.push(TexturedQuad {
            dest,
            uv: [0., 0., 1., 1.],
            bitmap: bitmap.clone(),
        });
    }
    let before = gpu.render_rgba(&frame)?;
    assert_eq!(before[(0, 0)], Rgba([160, 192, 224, 255]));
    assert_eq!(before[(2, 1)], Rgba([255, 0, 0, 255]));
    assert_eq!(before[(3, 1)], Rgba([0, 0, 255, 255]));
    assert!(before[(8, 2)][0].abs_diff(153) <= 1 && before[(8, 2)][2].abs_diff(102) <= 1);

    let format = TextureFormat::Rgba8UnormSrgb;
    let srgb = Target::new(&gpu.device, 17, 4, format);
    let mut renderer = WgpuRenderer::new(&gpu.device, format);
    renderer.render_to_view(&gpu.device, &gpu.queue, &srgb.view, &frame);
    let pixels = srgb.read(&gpu.device, &gpu.queue)?;
    // The white patch blends over the background in linear light on sRGB.
    let mut expected_pixels = before.clone();
    expected_pixels[(0, 0)] = Rgba([192, 205, 226, 255]);
    for (expected, actual) in expected_pixels.iter().zip(pixels.iter()) {
        assert!(
            expected.abs_diff(*actual) <= 2,
            "expected {expected}, got {actual}"
        );
    }
    assert_eq!(before, gpu.render_rgba(&frame)?);
    Ok(())
}

mod cache;
mod filtering;

fn with_gpu(check: impl FnOnce(&mut OffscreenContext) -> Result<(), String>) -> Result<(), String> {
    match OffscreenContext::try_new() {
        Ok(mut gpu) => check(&mut gpu),
        Err(e) => {
            eprintln!("Skipping GPU texture check: {e}");
            Ok(())
        }
    }
}

const RED: Rgba<u8> = Rgba([255, 0, 0, 255]);
const GREEN: Rgba<u8> = Rgba([0, 255, 0, 255]);
const BLUE: Rgba<u8> = Rgba([0, 0, 255, 255]);
const WHITE: Rgba<u8> = Rgba([255; 4]);

fn bitmap(width: u32, height: u32, color: Rgba<u8>) -> Rc<Bitmap> {
    Rc::new(Bitmap::new(RgbaImage::from_pixel(width, height, color)))
}

fn quad(bitmap: &Rc<Bitmap>, left: f32, right: f32) -> TexturedQuad {
    TexturedQuad {
        dest: [left, 0., right, 4.],
        uv: [0., 0., 1., 1.],
        bitmap: bitmap.clone(),
    }
}

fn frame(textures: Vec<TexturedQuad>) -> GpuFrame {
    let viewport = RectF::from_min_size(PointF::ZERO, Vec2F::new(16., 4.));
    GpuFrame {
        viewport,
        width: 16,
        height: 4,
        scale: 1.,
        clips: vec![viewport],
        shapes: vec![],
        grids: vec![],
        draws: (0..textures.len() as u32).map(DrawBatch::Texture).collect(),
        textures,
    }
}
