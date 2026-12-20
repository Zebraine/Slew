//! Standalone rendering of Slew canvas batches into borrowed wgpu targets.
#![forbid(unsafe_code)]

mod atlas;
mod cache;
pub mod offscreen;
mod pipeline;

use bytemuck::{Pod, Zeroable};
use pipeline::{GpuGrid, GpuShape, Pipeline, Quad};
use slew_editor::RectF;
use slew_render::gpu_batch::{DrawBatch, GpuFrame};
use std::ops::Range;

pub use cache::{TextureCache, TextureCacheStats};
pub use offscreen::OffscreenContext;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniform {
    viewport: [f32; 2],
    scale: f32,
    is_srgb: u32,
}

/// Commands submitted by one replay of the last prepared frame. Scissor
/// changes and draws under empty scissors are excluded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameStats {
    pub draws: usize,
    pub shape_draws: usize,
    pub grid_draws: usize,
    pub texture_draws: usize,
    pub texture_quads: usize,
    /// Group 1 bindings, including the first binding and subsequent changes.
    pub bind_group_switches: usize,
}

enum PreparedDraw {
    Clip([u32; 4]),
    Grid(u32),
    Shapes(Range<u32>),
    Textures { group: usize, instances: Range<u32> },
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
        let shader = device.create_shader_module(wgpu::include_wgsl!("canvas.wgsl"));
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
        self.cache
            .resolve(queue, frame, &mut self.textures, &mut self.resolved);
        let uniforms = Uniform {
            viewport: [frame.width as f32, frame.height as f32],
            scale: frame.scale,
            is_srgb: self.is_srgb.into(),
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniforms));
        self.shapes
            .upload(device, queue, frame.shapes.iter().map(GpuShape::from));
        self.grids
            .upload(device, queue, frame.grids.iter().map(GpuGrid::from));
        self.draws.clear();
        self.quads.staging.clear();
        let mut stats = FrameStats::default();
        let mut visible = true;
        let mut bound = None;
        for draw in &frame.draws {
            match draw {
                DrawBatch::Clip(i) => {
                    let clip = scissor(
                        frame.clips[*i as usize],
                        frame.viewport,
                        frame.scale,
                        frame.width,
                        frame.height,
                    );
                    visible = clip.is_some();
                    if let Some(rect) = clip {
                        self.draws.push(PreparedDraw::Clip(rect));
                    }
                }
                _ if !visible => continue,
                DrawBatch::Grid(i) => {
                    self.draws.push(PreparedDraw::Grid(*i));
                    stats.grid_draws += 1;
                }
                DrawBatch::Shapes(range) => {
                    self.draws.push(PreparedDraw::Shapes(range.clone()));
                    stats.shape_draws += 1;
                }
                DrawBatch::Texture(i) => {
                    // Source indices may repeat or arrive out of order. Only
                    // adjacent quads using the same binding can share a draw.
                    let (group, quad) = self.resolved[*i as usize];
                    let start = self.quads.staging.len() as u32;
                    self.quads.staging.push(quad);
                    if let Some(PreparedDraw::Textures {
                        group: previous,
                        instances,
                    }) = self.draws.last_mut()
                        && *previous == group
                    {
                        instances.end += 1;
                        continue;
                    }
                    self.draws.push(PreparedDraw::Textures {
                        group,
                        instances: start..start + 1,
                    });
                    stats.texture_draws += 1;
                    if bound != Some(group) {
                        stats.bind_group_switches += 1;
                        bound = Some(group);
                    }
                }
            }
        }
        self.quads.upload_staged(device, queue);
        stats.texture_quads = self.quads.staging.len();
        stats.draws = stats.shape_draws + stats.grid_draws + stats.texture_draws;
        self.stats = stats;
    }

    /// Replay into a single-sampled host render pass covering the frame.
    pub fn render<'pass>(&'pass self, pass: &mut wgpu::RenderPass<'pass>) {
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

fn scissor(clip: RectF, viewport: RectF, scale: f32, width: u32, height: u32) -> Option<[u32; 4]> {
    if !clip.is_finite() || clip.width() <= 0. || clip.height() <= 0. {
        return None;
    }
    // CPU replay masks inner clips without AA. The root clip instead covers
    // the full target, including any fractional last row or column.
    let start = (clip.min - viewport.min) * scale;
    let end = (clip.max - viewport.min) * scale;
    let edge = |v: f32, limit| (v.round() as u32).min(limit);
    let (x, y) = (edge(start.x, width), edge(start.y, height));
    let (right, bottom) = if clip == viewport {
        (width, height)
    } else {
        (edge(end.x, width), edge(end.y, height))
    };
    (x < right && y < bottom).then(|| [x, y, right - x, bottom - y])
}

#[cfg(test)]
mod support;
#[cfg(test)]
mod tests;
