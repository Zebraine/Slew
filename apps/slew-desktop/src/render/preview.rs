//! A single, replaceable proof texture. No document recording, atlas entries,
//! text caches, or full-size render attachments belong to this slot.
use super::*;
use slew_app::dialogs::preview::Display;
use slew_editor::RectF;
use std::sync::{Arc, Weak};

const PROOF: &str = r#"
@vertex
fn proof_vertex(@builtin(vertex_index) i: u32, @location(0) dest: vec4f,
                @location(1) uv: vec4f, @location(2) exact: u32) -> Quad {
    let t = corner(i);
    return Quad(position(mix(dest.xy, dest.zw, t)), mix(uv.xy, uv.zw, t), exact);
}

@fragment
fn proof_fragment(q: Quad) -> @location(0) vec4f {
    let offset = q.pos.xy - frame.origin;
    var color = vec3f(0.49,0.51,0.55);
    if all(offset >= vec2f(0)) && all(offset < frame.viewport) {
        let texel = textureSampleLevel(bitmap, linear_sampler, offset / frame.viewport, 0);
        let tile = vec2u(offset / 9.0);
        let matte = select(0.89, 0.78, ((tile.x + tile.y) & 1u) == 1u);
        color = texel.rgb + vec3f(matte * (1.0 - texel.a));
    }
    return vec4f(select(color, srgb_to_linear(color), frame.is_srgb != 0u), 1.0);
}
"#;

struct Image {
    source: Weak<Display>,
    texture: gpu::Texture,
    binding: gpu::BindGroup,
}

pub struct Preview {
    image: Option<Image>,
    cache: TextureCache,
    uniform: gpu::Buffer,
    frame: gpu::BindGroup,
    quad: Pipeline<Quad>,
    srgb: bool,
}

impl Preview {
    pub fn new(device: &gpu::Device, format: gpu::TextureFormat, canvas: &Canvas) -> Self {
        let cache = canvas.cache.clone();
        let uniform = device.create_buffer(&gpu::BufferDescriptor {
            label: Some("Image preview"),
            size: size_of::<Uniform>() as u64,
            usage: gpu::BufferUsages::UNIFORM | gpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layouts = pipeline::Layouts::new(device, &uniform, &cache.layout(device));
        let shader = device.create_shader_module(gpu::ShaderModuleDescriptor {
            label: Some("Image proof"),
            source: gpu::ShaderSource::Wgsl(format!("{CANVAS_WGSL}\n{PROOF}").into()),
        });
        let quad = Pipeline::new(
            device,
            format,
            &shader,
            &layouts.textured,
            "proof",
            &gpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Uint32],
        );
        Self {
            image: None,
            cache,
            uniform,
            frame: layouts.frame,
            quad,
            srgb: format.is_srgb(),
        }
    }

    pub fn prepare(
        &mut self,
        device: &gpu::Device,
        queue: &gpu::Queue,
        target: RenderTarget,
        display: &Arc<Display>,
        rect: RectF,
        scale: f32,
    ) -> bool {
        let (width, height) = display.dimensions();
        if width.max(height) > device.limits().max_texture_dimension_2d {
            return false;
        }
        let size = gpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        if self.image.as_ref().is_none_or(|i| i.texture.size() != size) {
            let texture = device.create_texture(&gpu::TextureDescriptor {
                label: Some("Bounded CPU proof"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: gpu::TextureDimension::D2,
                format: gpu::TextureFormat::Rgba8Unorm,
                usage: gpu::TextureUsages::TEXTURE_BINDING | gpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let binding = self
                .cache
                .bind_view(&texture.create_view(&Default::default()));
            self.image = Some(Image {
                source: Weak::new(),
                texture,
                binding,
            });
        }
        let Some(image) = &mut self.image else {
            return false;
        };
        let source = Arc::downgrade(display);
        if !Weak::ptr_eq(&image.source, &source) {
            queue.write_texture(
                image.texture.as_image_copy(),
                &display.pixels,
                gpu::TexelCopyBufferLayout {
                    bytes_per_row: Some(width * 4),
                    ..Default::default()
                },
                size,
            );
            image.source = source;
        }
        let [w, h] = [rect.width(), rect.height()].map(|v| (v * scale).round().max(1.));
        let uniform = Uniform {
            viewport: [w, h],
            scale: 1.,
            is_srgb: self.srgb.into(),
            origin: [
                (target.origin[0] + rect.min.x * scale).round(),
                (target.origin[1] + rect.min.y * scale).round(),
            ],
            target: target.size.map(|n| n as f32),
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        self.quad.upload(
            device,
            queue,
            std::iter::once(Quad {
                dest: [-1., -1., w + 1., h + 1.],
                uv: [0., 0., 1., 1.],
                exact: 1,
            }),
        );
        true
    }

    pub fn render(&self, pass: &mut gpu::RenderPass<'_>, [x, y, w, h]: [u32; 4]) {
        if let Some(image) = &self.image {
            pass.set_scissor_rect(x, y, w, h);
            pass.set_bind_group(0, &self.frame, &[]);
            pass.set_bind_group(1, &image.binding, &[]);
            self.quad.bind(pass);
            pass.draw(0..4, 0..1);
        }
    }
}
