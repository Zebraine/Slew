//! Standalone rendering of Slew canvas batches into borrowed wgpu targets.
#![forbid(unsafe_code)]

mod atlas;
mod cache;
pub mod offscreen;
mod pipeline;

use bytemuck::{Pod, Zeroable};
use pipeline::{GpuGrid, GpuShape, Pipeline, Quad};
pub use slew_render::gpu_batch::{FrameStats, RenderTarget, TextureCacheStats};
use slew_render::gpu_batch::{GpuFrame, PreparedDraw, plan_frame};

pub use cache::TextureCache;
pub use offscreen::OffscreenContext;

#[repr(C, align(16))]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniform {
    viewport: [f32; 2],
    scale: f32,
    is_srgb: u32,
    origin: [f32; 2],
    target_size: [f32; 2],
}

/// Keep one renderer per canvas, device and target format. Submit the host's
/// command buffer before preparing another frame on the same renderer.
pub struct WgpuRenderer {
    shapes: Pipeline<GpuShape>,
    grids: Pipeline<GpuGrid>,
    quads: Pipeline<Quad>,
    uniform: wgpu::Buffer,
    is_srgb: bool,
    frame: wgpu::BindGroup,
    cache: TextureCache,
    textures: Vec<wgpu::BindGroup>,
    resolved: Vec<(usize, Quad)>,
    draws: Vec<PreparedDraw>,
    stats: FrameStats,
}

impl WgpuRenderer {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        Self::with_cache(device, format, TextureCache::new(device))
    }

    /// The cache and all canvases sharing it must use the same device.
    pub fn with_cache(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        cache: TextureCache,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Slew canvas"),
            source: wgpu::ShaderSource::Wgsl(slew_render::gpu_batch::CANVAS_WGSL.into()),
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Slew viewport"),
            size: size_of::<Uniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layouts = pipeline::Layouts::new(device, &uniform, &cache.layout(device));
        let shapes = Pipeline::new(
            device,
            format,
            &shader,
            &layouts.solid,
            "shape",
            &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x3, 4 => Uint32],
        );
        let grids = Pipeline::new(
            device,
            format,
            &shader,
            &layouts.solid,
            "grid",
            &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4],
        );
        let quads = Pipeline::new(
            device,
            format,
            &shader,
            &layouts.textured,
            "quad",
            &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Uint32],
        );
        Self {
            shapes,
            grids,
            quads,
            uniform,
            is_srgb: format.has_srgb_suffix(),
            frame: layouts.frame,
            cache,
            textures: Vec::new(),
            resolved: Vec::new(),
            draws: Vec::new(),
            stats: FrameStats::default(),
        }
    }

    /// Drop this frame and all shared cache entries. Sibling canvases retain
    /// their own prepared frames until they are cleared or prepared again.
    pub fn clear_textures(&mut self) {
        self.cache.clear();
        self.textures.clear();
        self.resolved.clear();
        self.draws.clear();
        self.stats = FrameStats::default();
    }

    pub fn last_frame_stats(&self) -> FrameStats {
        self.stats
    }

    pub fn cache_stats(&self) -> TextureCacheStats {
        self.cache.stats()
    }

    /// Upload instances and retain just the bindings required to replay this frame.
    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, frame: &GpuFrame) {
        self.prepare_in_target(
            device,
            queue,
            frame,
            RenderTarget::full(frame.width, frame.height),
        );
    }

    /// Prepare a canvas inside a larger attachment, in physical target pixels.
    pub fn prepare_in_target(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &GpuFrame,
        target: RenderTarget,
    ) {
        self.cache
            .resolve(queue, frame, &mut self.textures, &mut self.resolved);
        let uniforms = Uniform {
            viewport: [frame.width as f32, frame.height as f32],
            scale: frame.scale,
            is_srgb: self.is_srgb.into(),
            origin: target.origin,
            target_size: target.size.map(|v| v as f32),
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniforms));
        self.shapes
            .upload(device, queue, frame.shapes.iter().map(GpuShape::from));
        self.grids
            .upload(device, queue, frame.grids.iter().map(GpuGrid::from));
        self.stats = plan_frame(
            frame,
            target,
            &self.resolved,
            &mut self.draws,
            &mut self.quads.staging,
        );
        self.quads.upload_staged(device, queue);
    }

    /// Replay into a single-sampled host render pass covering the frame.
    pub fn render<'pass>(&'pass self, pass: &mut wgpu::RenderPass<'pass>) {
        self.render_in_target(pass, None);
    }

    /// Replay using a full-attachment viewport. Supply the host's previous
    /// scissor to restore it before subsequent draws in the same pass.
    pub fn render_in_target<'pass>(
        &'pass self,
        pass: &mut wgpu::RenderPass<'pass>,
        restore_scissor: Option<[u32; 4]>,
    ) {
        pass.set_bind_group(0, &self.frame, &[]);
        let mut drawing_textures = false;
        let mut bound = None;
        for draw in &self.draws {
            match draw {
                PreparedDraw::Clip([x, y, w, h]) => pass.set_scissor_rect(*x, *y, *w, *h),
                PreparedDraw::Shapes(range) => {
                    drawing_textures = false;
                    self.shapes.bind(pass);
                    pass.draw(0..4, range.clone());
                }
                PreparedDraw::Grid(i) => {
                    drawing_textures = false;
                    self.grids.bind(pass);
                    pass.draw(0..4, *i..*i + 1);
                }
                PreparedDraw::Textures { group, instances } => {
                    if !drawing_textures {
                        self.quads.bind(pass);
                        drawing_textures = true;
                    }
                    if bound != Some(*group) {
                        pass.set_bind_group(1, &self.textures[*group], &[]);
                        bound = Some(*group);
                    }
                    pass.draw(0..4, instances.clone());
                }
            }
        }
        if let Some([x, y, width, height]) = restore_scissor {
            pass.set_scissor_rect(x, y, width, height);
        }
    }

    /// Prepare, clear to transparent, render and submit without waiting.
    pub fn render_to_view(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &wgpu::TextureView,
        frame: &GpuFrame,
    ) {
        self.prepare(device, queue, frame);
        self.submit(device, queue, view);
    }

    fn submit(&self, device: &wgpu::Device, queue: &wgpu::Queue, view: &wgpu::TextureView) {
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Slew canvas"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            self.render(&mut pass);
        }
        queue.submit([encoder.finish()]);
    }
}

#[cfg(test)]
mod support;
#[cfg(test)]
mod tests;
