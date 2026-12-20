//! Each pipeline reuses its instance storage and binds the same frame uniform.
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

pub(super) fn texture_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty,
        count: None,
    };
    let sampler = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Slew bitmap"),
        entries: &[
            entry(
                0,
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
            ),
            entry(1, sampler),
            entry(2, sampler),
        ],
    })
}

pub(super) struct Layouts {
    pub frame: wgpu::BindGroup,
    pub solid: wgpu::PipelineLayout,
    pub textured: wgpu::PipelineLayout,
}

impl Layouts {
    pub fn new(
        device: &wgpu::Device,
        uniform: &wgpu::Buffer,
        textures: &wgpu::BindGroupLayout,
    ) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Slew frame"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(uniform.size()),
                },
                count: None,
            }],
        });
        let frame = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Slew frame"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let solid = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Slew shapes and grid"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let textured = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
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
    pipeline: wgpu::RenderPipeline,
    instances: wgpu::Buffer,
    pub staging: Vec<T>,
}

impl<T: Pod> Pipeline<T> {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        shader: &wgpu::ShaderModule,
        layout: &wgpu::PipelineLayout,
        name: &str,
        attributes: &[wgpu::VertexAttribute],
    ) -> Self {
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(name),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some(&format!("{name}_vertex")),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<T>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes,
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some(&format!("{name}_fragment")),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            instances: instance_buffer(device, size_of::<T>() as u64),
            staging: Vec::new(),
        }
    }

    pub fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        data: impl Iterator<Item = T>,
    ) {
        self.staging.clear();
        self.staging.extend(data);
        self.upload_staged(device, queue);
    }

    pub fn upload_staged(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let bytes = bytemuck::cast_slice(&self.staging);
        if bytes.is_empty() {
            return;
        }
        if bytes.len() as u64 > self.instances.size() {
            self.instances = instance_buffer(device, bytes.len().next_power_of_two() as u64);
        }
        queue.write_buffer(&self.instances, 0, bytes);
    }

    pub fn bind(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, self.instances.slice(..));
    }
}

fn instance_buffer(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Slew instances"),
        size,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}
