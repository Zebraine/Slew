//! Standalone rendering of Slew canvas batches into borrowed wgpu targets.
#![forbid(unsafe_code)]

pub mod offscreen;
mod pipeline;

use bytemuck::{Pod, Zeroable};
use pipeline::{GpuGrid, GpuShape, Pipeline, Quad};
use slew_editor::RectF;
use slew_render::{
    gpu_batch::{DrawBatch, GpuFrame},
    raster::Bitmap,
};
use std::{cell::RefCell, rc::Rc};

pub use offscreen::OffscreenContext;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniform {
    viewport: [f32; 2],
    scale: f32,
    is_srgb: u32,
}

struct Upload {
    generation: Rc<()>,
    group: wgpu::BindGroup,
}

/// Keep one renderer per canvas, device and target format. Submit the host's
/// command buffer before preparing another frame on the same renderer.
pub struct WgpuRenderer {
    shapes: Pipeline<GpuShape>,
    grids: Pipeline<GpuGrid>,
    quads: Pipeline<Quad>,
    uniform: wgpu::Buffer,
    is_srgb: bool,
    generation: Rc<()>,
    layout: wgpu::BindGroupLayout,
    nearest: wgpu::Sampler,
    linear: wgpu::Sampler,
    textures: Vec<wgpu::BindGroup>,
    clips: Vec<Option<[u32; 4]>>,
    draws: Vec<DrawBatch>,
}

impl WgpuRenderer {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("canvas.wgsl"));
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Slew viewport"),
            size: size_of::<Uniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shapes = Pipeline::new(
            device,
            format,
            &shader,
            &uniform,
            "shape",
            &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x3, 4 => Uint32],
        );
        let grids = Pipeline::new(
            device,
            format,
            &shader,
            &uniform,
            "grid",
            &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4],
        );
        let quads = Pipeline::new(
            device,
            format,
            &shader,
            &uniform,
            "quad",
            &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Uint32],
        );
        let layout = quads.pipeline.get_bind_group_layout(1);
        Self {
            shapes,
            grids,
            quads,
            uniform,
            is_srgb: format.has_srgb_suffix(),
            generation: Rc::new(()),
            layout,
            nearest: device.create_sampler(&wgpu::SamplerDescriptor::default()),
            linear: device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            textures: Vec::new(),
            clips: Vec::new(),
            draws: Vec::new(),
        }
    }

    fn texture(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bitmap: &Bitmap,
    ) -> wgpu::BindGroup {
        // Keep at most one GPU copy per bitmap outside prepared frames. Each
        // renderer has a distinct generation, even after device recreation.
        let slot = bitmap.attachment(RefCell::<Option<Upload>>::default);
        let mut slot = slot.borrow_mut();
        if let Some(upload) = slot.as_ref()
            && Rc::ptr_eq(&upload.generation, &self.generation)
        {
            return upload.group.clone();
        }
        let (width, height) = bitmap.rgba.dimensions();
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Slew bitmap"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        queue.write_texture(
            texture.as_image_copy(),
            bitmap.rgba.as_raw(),
            wgpu::TexelCopyBufferLayout {
                bytes_per_row: Some(width * 4),
                ..Default::default()
            },
            texture.size(),
        );
        let view = texture.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Slew bitmap"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.nearest),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.linear),
                },
            ],
        });
        *slot = Some(Upload {
            generation: self.generation.clone(),
            group: group.clone(),
        });
        group
    }

    /// Upload instances and retain just the bindings required to replay this frame.
    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, frame: &GpuFrame) {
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
        self.quads.upload(
            device,
            queue,
            frame.textures.iter().map(|q| {
                let [x, y, right, bottom] = q.dest;
                let (w, h) = q.bitmap.rgba.dimensions();
                // Allow floating-point roundoff at fractional display scales.
                let exact = ((right - x) * frame.scale - w as f32).abs() < 0.01
                    && ((bottom - y) * frame.scale - h as f32).abs() < 0.01;
                Quad {
                    dest: q.dest,
                    uv: q.uv,
                    exact: exact.into(),
                }
            }),
        );
        self.textures.clear();
        for q in &frame.textures {
            self.textures.push(self.texture(device, queue, &q.bitmap));
        }
        self.clips.clear();
        self.clips.extend(
            frame
                .clips
                .iter()
                .map(|&r| scissor(r, frame.viewport, frame.scale, frame.width, frame.height)),
        );
        self.draws.clone_from(&frame.draws);
    }

    /// Replay into a single-sampled host render pass covering the frame.
    pub fn render<'pass>(&'pass self, pass: &mut wgpu::RenderPass<'pass>) {
        let mut visible = true;
        let mut drawing_textures = false;
        for draw in &self.draws {
            match draw {
                DrawBatch::Clip(i) => {
                    let clip = self.clips[*i as usize];
                    visible = clip.is_some();
                    if let Some([x, y, w, h]) = clip {
                        pass.set_scissor_rect(x, y, w, h);
                    }
                }
                _ if !visible => continue,
                DrawBatch::Shapes(range) => {
                    drawing_textures = false;
                    self.shapes.bind(pass);
                    pass.draw(0..4, range.clone());
                }
                DrawBatch::Grid(i) => {
                    drawing_textures = false;
                    self.grids.bind(pass);
                    pass.draw(0..4, *i..*i + 1);
                }
                DrawBatch::Texture(i) => {
                    if !drawing_textures {
                        self.quads.bind(pass);
                        drawing_textures = true;
                    }
                    pass.set_bind_group(1, &self.textures[*i as usize], &[]);
                    pass.draw(0..4, *i..*i + 1);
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
