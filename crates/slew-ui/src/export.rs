//! CPU export of a display list recorded by the desktop canvas.
use crate::GpuiCanvasSink;
use slew_editor::{RectF, scene::DrawOp};
use slew_render::cpu;
pub use slew_render::cpu::MAX_PIXELS;
pub(crate) use slew_render::cpu::{dimensions, supported};

pub fn render(
    sink: &GpuiCanvasSink,
    viewport: RectF,
    scene: &[DrawOp],
) -> Result<tiny_skia::Pixmap, String> {
    cpu::render(&sink.scene, viewport, scene)
}

pub fn png(sink: &GpuiCanvasSink, viewport: RectF, scene: &[DrawOp]) -> Result<Vec<u8>, String> {
    cpu::png(&sink.scene, viewport, scene)
}
