//! The image workspace replays the export camera at display density. The
//! surrounding matte belongs to the UI. Only the GPU draws the checkerboard.
use super::*;
use slew_app::dialogs::ExportPreview;
use slew_render::{
    SceneSink,
    export::{BackgroundMode, ExportError},
    gpu_batch::GpuBatcher,
    text::Fonts,
};

const BACKDROP: &str = r#"
@vertex
fn backdrop_vertex(@builtin(vertex_index) i: u32, @location(0) dest: vec4f,
                   @location(1) uv: vec4f, @location(2) checker: u32) -> Quad {
    return Quad(position(mix(dest.xy, dest.zw, corner(i))), uv.xy, checker);
}

@fragment
fn backdrop_fragment(q: Quad) -> @location(0) vec4f {
    let offset = q.pos.xy - frame.origin;
    var color = vec3f(0.45, 0.47, 0.51);
    if all(offset >= vec2f(0)) && all(offset < frame.viewport) {
        if q.exact == 0u { return vec4f(0); }
        let tile = vec2u(offset / 9.0);
        color = vec3f(select(0.89, 0.78, ((tile.x + tile.y) & 1u) == 1u));
    }
    return vec4f(select(color, srgb_to_linear(color), frame.is_srgb != 0u), 1.0);
}
"#;

pub struct Preview {
    canvas: Canvas,
    sink: SceneSink,
    batcher: GpuBatcher,
    batch: GpuFrame,
    uniform: gpu::Buffer,
    frame: gpu::BindGroup,
    backdrop: Pipeline<Quad>,
    srgb: bool,
}

impl Preview {
    pub fn new(device: &gpu::Device, format: gpu::TextureFormat, fonts: Fonts) -> Self {
        // An independent atlas lets closing the dialog release every preview
        // resource without invalidating the stationary workbench frame.
        let canvas = Canvas::new(device, format);
        let uniform = Uniform::buffer(device);
        let layouts = pipeline::Layouts::new(device, &uniform, &canvas.cache.layout(device));
        let shader = device.create_shader_module(gpu::ShaderModuleDescriptor {
            label: Some("Image frame"),
            source: gpu::ShaderSource::Wgsl(format!("{CANVAS_WGSL}\n{BACKDROP}").into()),
        });
        let backdrop = Pipeline::new(
            device,
            format,
            &shader,
            &layouts.solid,
            "backdrop",
            &gpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Uint32],
        );
        Self {
            canvas,
            sink: SceneSink::for_screenshot(1., fonts),
            batcher: GpuBatcher::new(),
            batch: GpuFrame::default(),
            uniform,
            frame: layouts.frame,
            backdrop,
            srgb: format.is_srgb(),
        }
    }

    pub fn draw(
        &mut self,
        device: &gpu::Device,
        queue: &gpu::Queue,
        pass: &mut gpu::RenderPass<'_>,
        target: RenderTarget,
        draft: &ExportPreview,
        scale: f32,
    ) -> Result<(), ExportError> {
        let (Some(frame), Some(rect), Some(scissor)) =
            (draft.frame(), draft.bounds(), target.scissor)
        else {
            return Ok(());
        };
        let density = rect.width() * scale / frame.logical()[0] as f32;
        if !density.is_finite() || density <= 0. {
            return Ok(());
        }
        self.sink.set_scale(density);
        let ops = draft.scene().record_into(&self.sink, frame, draft.policy)?;
        let result = self.batcher.record_live_into(
            &self.sink,
            frame.viewport().rect,
            &ops,
            &[],
            false,
            &mut self.batch,
        );
        self.sink.recycle(ops);
        // Live replay retains all drawable ink even when a label exceeded a
        // budget. Present this frame before surfacing the error to the host.
        if density < 1. {
            for grid in &mut self.batch.grids {
                grid.dot_size = 0.; // one snapped device pixel
                // Avoid merging dots into a solid fill in very narrow slots.
                // Thin in powers of two, still anchored to the world origin.
                if grid.spacing * density < 2. {
                    while grid.spacing * density < 2. {
                        grid.spacing *= 2.;
                    }
                    let offset = frame.viewport().camera.offset;
                    grid.origin = [offset.x, offset.y].map(|a| a.rem_euclid(grid.spacing));
                }
            }
        }
        let [w, h] = [rect.width(), rect.height()].map(|v| (v * scale).round().max(1.));
        let origin = [
            (target.origin[0] + rect.min.x * scale).round(),
            (target.origin[1] + rect.min.y * scale).round(),
        ];
        let uniform = Uniform {
            viewport: [w, h],
            scale: 1.,
            is_srgb: self.srgb.into(),
            origin,
            target: target.size.map(|n| n as f32),
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        self.backdrop.upload(
            device,
            queue,
            std::iter::once(Quad {
                dest: [-1., -1., w + 1., h + 1.],
                uv: [0.; 4],
                exact: u32::from(draft.policy.background == BackgroundMode::Transparent),
            }),
        );
        pass.set_scissor_rect(scissor[0], scissor[1], scissor[2], scissor[3]);
        pass.set_bind_group(0, &self.frame, &[]);
        self.backdrop.bind(pass);
        pass.draw(0..4, 0..1);

        let slot = [origin[0] as u32, origin[1] as u32, w as u32, h as u32];
        self.canvas.prepare(
            device,
            queue,
            &self.batch,
            RenderTarget::embedded(origin, target.size, slot, Some(scissor)),
        );
        self.canvas.render(pass, scissor);
        result.map_err(ExportError::render)
    }
}
