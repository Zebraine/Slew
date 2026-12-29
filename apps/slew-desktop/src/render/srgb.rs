//! An sRGB attachment blends in linear light. Composite the document in
//! premultiplied sRGBA bytes first, then transfer the finished slot once.
//! Ordinary Unorm workbench targets do not allocate or submit this pass.
use super::*;

struct Surface {
    size: [u32; 2],
    view: gpu::TextureView,
    binding: gpu::BindGroup,
}

pub(super) struct Resolve {
    surface: Option<Surface>,
    uniform: gpu::Buffer,
    frame: gpu::BindGroup,
    quad: Pipeline<Quad>,
}

impl Resolve {
    pub fn new(
        device: &gpu::Device,
        format: gpu::TextureFormat,
        shader: &gpu::ShaderModule,
        cache: &TextureCache,
    ) -> Self {
        let uniform = device.create_buffer(&gpu::BufferDescriptor {
            label: Some("Slew sRGB output"),
            size: size_of::<Uniform>() as u64,
            usage: gpu::BufferUsages::UNIFORM | gpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layouts = pipeline::Layouts::new(device, &uniform, &cache.layout(device));
        let quad = Pipeline::new(
            device,
            format,
            shader,
            &layouts.textured,
            "quad",
            &gpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Uint32],
        );
        Self {
            surface: None,
            uniform,
            frame: layouts.frame,
            quad,
        }
    }

    pub fn clear(&mut self) {
        self.surface = None;
    }

    pub fn prepare(
        &mut self,
        device: &gpu::Device,
        queue: &gpu::Queue,
        cache: &TextureCache,
        target: RenderTarget,
    ) -> RenderTarget {
        let [x, y, w, h] = target.slot;
        let size = [
            w.min(target.size[0].saturating_sub(x)).max(1),
            h.min(target.size[1].saturating_sub(y)).max(1),
        ];
        if self.surface.as_ref().is_none_or(|s| s.size != size) {
            let texture = device.create_texture(&gpu::TextureDescriptor {
                label: Some("Slew sRGBA composition"),
                size: gpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: gpu::TextureDimension::D2,
                format: gpu::TextureFormat::Rgba8Unorm,
                usage: gpu::TextureUsages::TEXTURE_BINDING | gpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            let binding = cache.bind_view(&view);
            self.surface = Some(Surface {
                size,
                view,
                binding,
            });
        }
        let [width, height] = size.map(|v| v as f32);
        let uniform = Uniform {
            viewport: [width, height],
            scale: 1.,
            is_srgb: 1,
            origin: [x as f32, y as f32],
            target: target.size.map(|n| n as f32),
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        self.quad.upload(
            device,
            queue,
            std::iter::once(Quad {
                dest: [0., 0., width, height],
                uv: [0., 0., 1., 1.],
                exact: 1,
            }),
        );
        let scissor = target.scissor.map(|[a, b, c, d]| {
            let left = a.max(x);
            let top = b.max(y);
            [
                left - x,
                top - y,
                a.saturating_add(c).saturating_sub(left),
                b.saturating_add(d).saturating_sub(top),
            ]
        });
        RenderTarget::embedded(
            [target.origin[0] - x as f32, target.origin[1] - y as f32],
            size,
            [0, 0, w, h],
            scissor,
        )
    }

    pub fn compose(
        &self,
        device: &gpu::Device,
        queue: &gpu::Queue,
        draw: impl FnOnce(&mut gpu::RenderPass<'_>),
    ) {
        let Some(surface) = &self.surface else { return };
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&gpu::RenderPassDescriptor {
                color_attachments: &[Some(gpu::RenderPassColorAttachment {
                    view: &surface.view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: gpu::Operations {
                        load: gpu::LoadOp::Clear(gpu::Color::TRANSPARENT),
                        store: gpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            draw(&mut pass);
        }
        queue.submit([encoder.finish()]);
    }

    pub fn render(&self, pass: &mut gpu::RenderPass<'_>) {
        if let Some(surface) = &self.surface {
            pass.set_bind_group(0, &self.frame, &[]);
            pass.set_bind_group(1, &surface.binding, &[]);
            self.quad.bind(pass);
            pass.draw(0..4, 0..1);
        }
    }
}
