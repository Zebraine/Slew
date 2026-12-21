use rune_gpu as gpu;
// Each pipeline reuses its instance storage and binds the same frame uniform.
use bytemuck::{Pod, Zeroable};
use slew_render::gpu_batch::{GridInstance, ShapeInstance};

#[repr(C, align(16))]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct GpuShape {
    pub bounds: [f32; 4],
    pub fill: [f32; 4],
    pub stroke_color: [f32; 4],
    pub radius: f32,
    pub stroke_width: f32,
    pub stroke_offset: f32,
    pub kind: u32,
}

impl From<&ShapeInstance> for GpuShape {
    fn from(s: &ShapeInstance) -> Self {
        Self {
            bounds: s.bounds,
            fill: s.fill,
            stroke_color: s.stroke_color,
            radius: s.radius,
            stroke_width: s.stroke_width,
            stroke_offset: s.stroke_offset,
            kind: s.kind,
        }
    }
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct GpuGrid {
    pub bounds: [f32; 4],
    pub origin: [f32; 2],
    pub spacing: f32,
    pub dot_size: f32,
    pub color: [f32; 4],
}

impl From<&GridInstance> for GpuGrid {
    fn from(g: &GridInstance) -> Self {
        Self {
            bounds: g.bounds,
            origin: g.origin,
            spacing: g.spacing,
            dot_size: g.dot_size,
            color: g.color,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct Quad {
    pub dest: [f32; 4],
    pub uv: [f32; 4],
    pub exact: u32,
}

pub(super) fn texture_layout(device: &gpu::Device) -> gpu::BindGroupLayout {
    let entry = |binding, ty| gpu::BindGroupLayoutEntry {
        binding,
        visibility: gpu::ShaderStages::FRAGMENT,
        ty,
        count: None,
    };
    let sampler = gpu::BindingType::Sampler(gpu::SamplerBindingType::Filtering);
    device.create_bind_group_layout(&gpu::BindGroupLayoutDescriptor {
        label: Some("Slew bitmap"),
        entries: &[
            entry(
                0,
                gpu::BindingType::Texture {
                    sample_type: gpu::TextureSampleType::Float { filterable: true },
                    view_dimension: gpu::TextureViewDimension::D2,
                    multisampled: false,
                },
            ),
            entry(1, sampler),
            entry(2, sampler),
        ],
    })
}

pub(super) struct Layouts {
    pub frame: gpu::BindGroup,
    pub solid: gpu::PipelineLayout,
    pub textured: gpu::PipelineLayout,
}

impl Layouts {
    pub fn new(
        device: &gpu::Device,
        uniform: &gpu::Buffer,
        textures: &gpu::BindGroupLayout,
    ) -> Self {
        let layout = device.create_bind_group_layout(&gpu::BindGroupLayoutDescriptor {
            label: Some("Slew frame"),
            entries: &[gpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: gpu::ShaderStages::VERTEX_FRAGMENT,
                ty: gpu::BindingType::Buffer {
                    ty: gpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: gpu::BufferSize::new(uniform.size()),
                },
                count: None,
            }],
        });
        let frame = device.create_bind_group(&gpu::BindGroupDescriptor {
            label: Some("Slew frame"),
            layout: &layout,
            entries: &[gpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let solid = device.create_pipeline_layout(&gpu::PipelineLayoutDescriptor {
            label: Some("Slew shapes and grid"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let textured = device.create_pipeline_layout(&gpu::PipelineLayoutDescriptor {
            label: Some("Slew textured quads"),
            bind_group_layouts: &[Some(&layout), Some(textures)],
            immediate_size: 0,
        });
        Self {
            frame,
            solid,
            textured,
        }
    }
}

pub(super) struct Pipeline<T> {
    pipeline: gpu::RenderPipeline,
    instances: gpu::Buffer,
    pub staging: Vec<T>,
    uploaded: Vec<u8>,
    #[cfg(test)]
    pub writes: usize,
}

impl<T: Pod> Pipeline<T> {
    pub fn new(
        device: &gpu::Device,
        format: gpu::TextureFormat,
        shader: &gpu::ShaderModule,
        layout: &gpu::PipelineLayout,
        name: &str,
        attributes: &[gpu::VertexAttribute],
    ) -> Self {
        let pipeline = device.create_render_pipeline(&gpu::RenderPipelineDescriptor {
            label: Some(name),
            layout: Some(layout),
            vertex: gpu::VertexState {
                module: shader,
                entry_point: Some(&format!("{name}_vertex")),
                compilation_options: Default::default(),
                buffers: &[Some(gpu::VertexBufferLayout {
                    array_stride: size_of::<T>() as u64,
                    step_mode: gpu::VertexStepMode::Instance,
                    attributes,
                })],
            },
            primitive: gpu::PrimitiveState {
                topology: gpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(gpu::FragmentState {
                module: shader,
                entry_point: Some(&format!("{name}_fragment")),
                compilation_options: Default::default(),
                targets: &[Some(gpu::ColorTargetState {
                    format,
                    blend: Some(gpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: gpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            instances: instance_buffer(device, size_of::<T>() as u64),
            staging: Vec::new(),
            uploaded: Vec::new(),
            #[cfg(test)]
            writes: 0,
        }
    }

    pub fn upload(
        &mut self,
        device: &gpu::Device,
        queue: &gpu::Queue,
        data: impl Iterator<Item = T>,
    ) {
        self.staging.clear();
        self.staging.extend(data);
        self.upload_staged(device, queue);
    }

    pub fn upload_staged(&mut self, device: &gpu::Device, queue: &gpu::Queue) {
        let bytes = bytemuck::cast_slice(&self.staging);
        // Compare the actual Pod bytes, including signed zero. Each pipeline
        // owns its device buffer and never modifies it outside this method.
        if bytes.is_empty() || bytes == self.uploaded {
            return;
        }
        if bytes.len() as u64 > self.instances.size() {
            self.instances = instance_buffer(device, bytes.len().next_power_of_two() as u64);
        }
        queue.write_buffer(&self.instances, 0, bytes);
        self.uploaded.clear();
        self.uploaded.extend_from_slice(bytes);
        #[cfg(test)]
        {
            self.writes += 1;
        }
    }

    pub fn bind(&self, pass: &mut gpu::RenderPass<'_>) {
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, self.instances.slice(..));
    }
}

fn instance_buffer(device: &gpu::Device, size: u64) -> gpu::Buffer {
    device.create_buffer(&gpu::BufferDescriptor {
        label: Some("Slew instances"),
        size,
        usage: gpu::BufferUsages::VERTEX | gpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}
