//! Native, display-free rendering and synchronized straight-RGBA readback.
use crate::{FrameStats, TextureCacheStats, WgpuRenderer};
use image::RgbaImage;
use slew_render::{cpu, gpu_batch::GpuFrame};
use std::sync::mpsc;
use wgpu::{Device, Queue, TextureFormat};

pub struct OffscreenContext {
    pub adapter_info: wgpu::AdapterInfo,
    device: Device,
    queue: Queue,
    renderer: WgpuRenderer,
    target: Option<Target>,
}

struct Target {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    buffer: wgpu::Buffer,
    pitch: u32,
}

impl Target {
    fn new(device: &Device, width: u32, height: u32, format: TextureFormat) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Slew offscreen target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&Default::default());
        let pitch = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Slew pixel readback"),
            size: u64::from(pitch) * u64::from(height),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            texture,
            view,
            buffer,
            pitch,
        }
    }

    fn read(&self, device: &Device, queue: &Queue) -> Result<RgbaImage, String> {
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            self.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    bytes_per_row: Some(self.pitch),
                    ..Default::default()
                },
            },
            self.texture.size(),
        );
        queue.submit([encoder.finish()]);
        let (tx, rx) = mpsc::channel();
        self.buffer
            .map_async(wgpu::MapMode::Read, .., move |result| {
                let _ = tx.send(result);
            });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| e.to_string())?;
        rx.recv()
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        let mut image = RgbaImage::new(self.texture.width(), self.texture.height());
        {
            let data = self
                .buffer
                .get_mapped_range(..)
                .map_err(|e| e.to_string())?;
            let width = self.texture.width() as usize * 4;
            for (dst, src) in image
                .chunks_exact_mut(width)
                .zip(data.chunks_exact(self.pitch as usize))
            {
                dst.copy_from_slice(&src[..width]);
            }
        }
        self.buffer.unmap();
        Ok(image)
    }
}

impl OffscreenContext {
    pub fn try_new() -> Result<Self, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::PRIMARY,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
            .map_err(|e| format!("No primary wgpu adapter for offscreen rendering: {e}"))?;
        let adapter_info = adapter.get_info();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .map_err(|e| format!("Cannot open wgpu device {}: {e}", adapter_info.name))?;
        let renderer = WgpuRenderer::new(&device, TextureFormat::Rgba8Unorm);
        Ok(Self {
            adapter_info,
            device,
            queue,
            renderer,
            target: None,
        })
    }

    pub fn clear_textures(&mut self) {
        self.renderer.clear_textures();
    }

    pub fn last_frame_stats(&self) -> FrameStats {
        self.renderer.last_frame_stats()
    }

    pub fn cache_stats(&self) -> TextureCacheStats {
        self.renderer.cache_stats()
    }

    fn draw(&mut self, frame: &GpuFrame) -> Result<(), String> {
        let (w, h) = (frame.width, frame.height);
        let limit = self.device.limits().max_texture_dimension_2d;
        if !cpu::supported(w, h) || w.max(h) > limit {
            return Err(format!(
                "Unsupported offscreen size {w} x {h} (device limit {limit} per side)"
            ));
        }
        if frame.textures.iter().any(|q| {
            let (w, h) = q.bitmap.rgba.dimensions();
            w.min(h) == 0 || w.max(h) > limit
        }) {
            return Err(format!(
                "Invalid bitmap size (device limit {limit} per side)"
            ));
        }
        if self
            .target
            .as_ref()
            .is_some_and(|t| t.texture.width() != w || t.texture.height() != h)
        {
            self.target = None;
        }
        let target = self
            .target
            .get_or_insert_with(|| Target::new(&self.device, w, h, TextureFormat::Rgba8Unorm));
        self.renderer
            .render_to_view(&self.device, &self.queue, &target.view, frame);
        Ok(())
    }

    /// Complete a frame without transferring the result to the CPU.
    pub fn render_and_wait(&mut self, frame: &GpuFrame) -> Result<(), String> {
        self.draw(frame)?;
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Copy the most recent frame and undo premultiplication as in tiny-skia PNG export.
    pub fn read_rgba(&self) -> Result<RgbaImage, String> {
        let target = self.target.as_ref().ok_or("No frame rendered")?;
        let mut image = target.read(&self.device, &self.queue)?;
        for pixel in image.pixels_mut() {
            let alpha = pixel[3];
            if alpha != 255 && alpha != 0 {
                let a = f64::from(alpha) / 255.;
                for channel in &mut pixel.0[..3] {
                    *channel = (f64::from(*channel) / a + 0.5) as u8;
                }
            }
        }
        Ok(image)
    }

    pub fn render_rgba(&mut self, frame: &GpuFrame) -> Result<RgbaImage, String> {
        self.draw(frame)?;
        self.read_rgba()
    }
}

#[cfg(test)]
mod tests;
