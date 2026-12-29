//! Replay Slew batches into the live Rune effect pass.
use rune_gpu as gpu;

mod cache;
mod pipeline;
mod srgb;

use bytemuck::{Pod, Zeroable};
pub use cache::TextureCache;
use pipeline::{GpuGrid, GpuShape, Pipeline, Quad};
use slew_render::gpu_batch::{CANVAS_WGSL, GpuFrame, PreparedDraw, RenderTarget, plan_frame};
pub use slew_render::gpu_batch::{FrameStats, TextureCacheStats};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniform {
    viewport: [f32; 2],
    scale: f32,
    is_srgb: u32,
    origin: [f32; 2],
    target: [f32; 2],
}

const _: () = assert!(
    size_of::<Uniform>() == 32
        && std::mem::offset_of!(Uniform, origin) == 16
        && std::mem::offset_of!(Uniform, target) == 24
);

/// Keep one renderer per canvas, device and target format. Submit the host's
/// command buffer before preparing another frame on the same renderer.
pub struct Canvas {
    shapes: Pipeline<GpuShape>,
    grids: Pipeline<GpuGrid>,
    quads: Pipeline<Quad>,
    uniform: gpu::Buffer,
    resolve: Option<srgb::Resolve>,
    frame: gpu::BindGroup,
    cache: TextureCache,
    textures: Vec<gpu::BindGroup>,
    resolved: Vec<(usize, Quad)>,
    binding_epoch: Option<u64>,
    #[cfg(test)]
    pub rebinds: usize,
    draws: Vec<PreparedDraw>,
    stats: FrameStats,
}

impl Canvas {
    pub fn new(device: &gpu::Device, format: gpu::TextureFormat) -> Self {
        Self::with_cache(device, format, TextureCache::new(device))
    }

    pub fn sibling(&self, device: &gpu::Device, format: gpu::TextureFormat) -> Self {
        Self::with_cache(device, format, self.cache.clone())
    }
    /// The cache and all canvases sharing it must use the same device.
    pub fn with_cache(
        device: &gpu::Device,
        format: gpu::TextureFormat,
        cache: TextureCache,
    ) -> Self {
        rune::gpu::register_wgsl_compiler();
        let shader = device.create_shader_module(gpu::ShaderModuleDescriptor {
            label: Some("Slew canvas"),
            source: gpu::ShaderSource::Wgsl(CANVAS_WGSL.into()),
        });
        let uniform = device.create_buffer(&gpu::BufferDescriptor {
            label: Some("Slew viewport"),
            size: size_of::<Uniform>() as u64,
            usage: gpu::BufferUsages::UNIFORM | gpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layouts = pipeline::Layouts::new(device, &uniform, &cache.layout(device));
        let resolve = format
            .is_srgb()
            .then(|| srgb::Resolve::new(device, format, &shader, &cache));
        let format = if resolve.is_some() {
            gpu::TextureFormat::Rgba8Unorm
        } else {
            format
        };
        let shapes = Pipeline::new(
            device,
            format,
            &shader,
            &layouts.solid,
            "shape",
            &gpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x3, 4 => Uint32],
        );
        let grids = Pipeline::new(
            device,
            format,
            &shader,
            &layouts.solid,
            "grid",
            &gpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4],
        );
        let quads = Pipeline::new(
            device,
            format,
            &shader,
            &layouts.textured,
            "quad",
            &gpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Uint32],
        );
        Self {
            shapes,
            grids,
            quads,
            uniform,
            resolve,
            frame: layouts.frame,
            cache,
            textures: Vec::new(),
            resolved: Vec::new(),
            binding_epoch: None,
            #[cfg(test)]
            rebinds: 0,
            draws: Vec::new(),
            stats: FrameStats::default(),
        }
    }

    /// Drop this frame and all shared cache entries. Sibling canvases retain
    /// their own prepared frames until they are cleared or prepared again.
    pub fn clear_textures(&mut self) {
        self.cache.clear();
        if let Some(resolve) = &mut self.resolve {
            resolve.clear();
        }
        self.binding_epoch = None;
        self.textures.clear();
        self.resolved.clear();
        self.draws.clear();
        self.stats = FrameStats::default();
    }

    pub fn last_frame_stats(&self) -> FrameStats {
        self.stats
    }

    // Count exactly what render() submits, excluding culled instances.
    pub fn instances(&self) -> usize {
        self.draws
            .iter()
            .map(|draw| match draw {
                PreparedDraw::Clip(_) => 0,
                PreparedDraw::Grid(_) => 1,
                PreparedDraw::Shapes(range)
                | PreparedDraw::Textures {
                    instances: range, ..
                } => range.len(),
            })
            .sum()
    }

    pub fn cache_stats(&self) -> TextureCacheStats {
        self.cache.stats()
    }

    pub fn bindings_current(&self) -> bool {
        self.binding_epoch == Some(self.cache.binding_epoch())
    }

    #[cfg(test)]
    pub fn binding_epochs(&self) -> (Option<u64>, u64) {
        (self.binding_epoch, self.cache.binding_epoch())
    }

    /// The stationary recorder emits each texture exactly once, in order.
    /// With no culled quads and unchanged bindings the replay plan and
    /// staging offsets stay valid. Re-resolve on a repack or binding change.
    pub fn prepare_tick(
        &mut self,
        device: &gpu::Device,
        queue: &gpu::Queue,
        frame: &GpuFrame,
        target: RenderTarget,
        changed: &[usize],
    ) {
        if !self.bindings_current()
            || self.quads.staging.len() != frame.textures.len()
            || !self.cache.patch(queue, frame, changed, &mut self.resolved)
        {
            self.prepare(device, queue, frame, target);
            return;
        }
        self.shapes
            .upload(device, queue, frame.shapes.iter().map(GpuShape::from));
        if !changed.is_empty() {
            for &i in changed {
                self.quads.staging[i] = self.resolved[i].1;
            }
            self.quads.upload_staged(device, queue);
        }
        self.compose(device, queue);
    }

    /// Upload instances and retain just the bindings required to replay this frame.
    pub fn prepare(
        &mut self,
        device: &gpu::Device,
        queue: &gpu::Queue,
        frame: &GpuFrame,
        target: RenderTarget,
    ) {
        self.cache
            .resolve(queue, frame, &mut self.textures, &mut self.resolved);
        #[cfg(test)]
        {
            self.rebinds += 1;
        }
        self.binding_epoch = Some(self.cache.binding_epoch());
        let target = if let Some(resolve) = &mut self.resolve {
            resolve.prepare(device, queue, &self.cache, target)
        } else {
            target
        };
        let uniforms = Uniform {
            viewport: [frame.viewport.width(), frame.viewport.height()],
            scale: frame.scale,
            origin: target.origin,
            target: target.size.map(|n| n as f32),
            is_srgb: 0,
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
        self.compose(device, queue);
    }

    fn compose(&self, device: &gpu::Device, queue: &gpu::Queue) {
        if let Some(resolve) = &self.resolve {
            resolve.compose(device, queue, |pass| self.draw(pass));
        }
    }

    pub fn render(&self, pass: &mut gpu::RenderPass<'_>, [sx, sy, sw, sh]: [u32; 4]) {
        if let Some(resolve) = &self.resolve {
            resolve.render(pass);
        } else {
            self.draw(pass);
        }
        pass.set_scissor_rect(sx, sy, sw, sh);
    }

    fn draw(&self, pass: &mut gpu::RenderPass<'_>) {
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
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::readback;
