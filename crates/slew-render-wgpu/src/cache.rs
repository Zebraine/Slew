use crate::{
    atlas::{self, Rect, Shelf},
    pipeline::{self, Quad},
};
use slew_render::{
    gpu_batch::{GpuFrame, TexturedQuad},
    raster::Bitmap,
};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::{Rc, Weak},
};

const MAX_ATLAS_PAGES: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextureCacheStats {
    pub atlas_pages: usize,
    /// Occupied slots, including space from evicted bitmaps until the next repack.
    pub atlas_entries: usize,
    pub dedicated_textures: usize,
    pub atlas_bytes: u64,
    pub dedicated_bytes: u64,
    /// Incremented by both explicit clears and automatic repacks.
    pub generation: u64,
    /// Cumulative automatic repacks only.
    pub atlas_resets: u64,
}

/// Clone to share bitmap uploads across canvases on one device and thread.
#[derive(Clone)]
pub struct TextureCache(Rc<RefCell<Cache>>);

// Each map retains a Weak for as long as it uses an allocation as a key.
// This prevents address reuse without keeping the image pixels alive.
type BitmapId = *const Bitmap;

struct Cache {
    device: wgpu::Device,
    layout: wgpu::BindGroupLayout,
    nearest: wgpu::Sampler,
    linear: wgpu::Sampler,
    side: u32,
    max_pages: usize,
    pages: Vec<Page>,
    slots: HashMap<BitmapId, (Weak<Bitmap>, Slot)>,
    dedicated: HashMap<BitmapId, Dedicated>,
    token: Rc<()>,
    generation: u64,
    resets: u64,
}

struct Binding {
    texture: wgpu::Texture,
    group: wgpu::BindGroup,
    /// Unique group key within this preparation attempt. Assigned on first use.
    frame_index: Option<usize>,
}

impl Binding {
    fn index(&mut self, groups: &mut Vec<wgpu::BindGroup>) -> usize {
        *self.frame_index.get_or_insert_with(|| {
            groups.push(self.group.clone());
            groups.len() - 1
        })
    }
}

struct Page {
    shelf: Shelf,
    binding: Binding,
}

struct Dedicated {
    owner: Weak<Bitmap>,
    binding: Binding,
}

#[derive(Clone, Copy)]
struct Slot {
    page: usize,
    rect: Rect,
}

#[derive(Clone, Copy)]
enum Location {
    Atlas(Slot),
    Dedicated(BitmapId),
}

struct Attachment {
    token: Weak<()>,
    location: Location,
}

impl TextureCache {
    pub fn new(device: &wgpu::Device) -> Self {
        Self(Rc::new(RefCell::new(Cache {
            device: device.clone(),
            layout: pipeline::texture_layout(device),
            nearest: device.create_sampler(&wgpu::SamplerDescriptor::default()),
            linear: device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            side: 2048.min(device.limits().max_texture_dimension_2d),
            max_pages: MAX_ATLAS_PAGES,
            pages: Vec::new(),
            slots: HashMap::new(),
            dedicated: HashMap::new(),
            token: Rc::new(()),
            generation: 0,
            resets: 0,
        })))
    }

    #[cfg(test)]
    pub(super) fn small(device: &wgpu::Device, side: u32, max_pages: usize) -> Self {
        let cache = Self::new(device);
        cache.0.borrow_mut().side = side;
        cache.0.borrow_mut().max_pages = max_pages;
        cache
    }

    /// Release all cache-owned textures. Already prepared frames retain their
    /// bindings until their renderer is cleared, dropped or prepared again.
    pub fn clear(&self) {
        let mut cache = self.0.borrow_mut();
        cache.reset_atlas();
        cache.dedicated.clear();
    }

    pub fn stats(&self) -> TextureCacheStats {
        let cache = self.0.borrow();
        TextureCacheStats {
            atlas_pages: cache.pages.len(),
            atlas_entries: cache.slots.len(),
            dedicated_textures: cache.dedicated.len(),
            atlas_bytes: cache.pages.len() as u64 * u64::from(cache.side).pow(2) * 4,
            dedicated_bytes: cache
                .dedicated
                .values()
                .map(|d| {
                    let t = &d.binding.texture;
                    u64::from(t.width()) * u64::from(t.height()) * 4
                })
                .sum(),
            generation: cache.generation,
            atlas_resets: cache.resets,
        }
    }

    pub(super) fn layout(&self, device: &wgpu::Device) -> wgpu::BindGroupLayout {
        let cache = self.0.borrow();
        assert_eq!(
            &cache.device, device,
            "texture cache belongs to another device"
        );
        cache.layout.clone()
    }

    pub(super) fn resolve(
        &self,
        queue: &wgpu::Queue,
        frame: &GpuFrame,
        groups: &mut Vec<wgpu::BindGroup>,
        resolved: &mut Vec<(usize, Quad)>,
    ) {
        let mut cache = self.0.borrow_mut();
        cache.dedicated.retain(|_, d| d.owner.strong_count() != 0);
        // Never recycle a page in place. A sibling canvas may still draw it.
        // Only the second attempt can spill, so even a huge frame terminates.
        for repacked in [false, true] {
            groups.clear();
            resolved.clear();
            for page in &mut cache.pages {
                page.binding.frame_index = None;
            }
            for entry in cache.dedicated.values_mut() {
                entry.binding.frame_index = None;
            }
            let mut spill = false;
            for q in &frame.textures {
                let location = match cache.locate(queue, q, spill) {
                    Some(location) => location,
                    None if !repacked => {
                        cache.reset_atlas();
                        cache.resets += 1;
                        break;
                    }
                    None => {
                        spill = true;
                        cache.dedicate(queue, &q.bitmap)
                    }
                };
                let (binding, uv) = match location {
                    Location::Atlas(slot) => {
                        let uv = slot.rect.remap(cache.side, q.uv);
                        (&mut cache.pages[slot.page].binding, uv)
                    }
                    Location::Dedicated(id) => {
                        (&mut cache.dedicated.get_mut(&id).unwrap().binding, q.uv)
                    }
                };
                let [x, y, right, bottom] = q.dest;
                let (w, h) = q.bitmap.rgba.dimensions();
                // Test against the original texel size, independent of atlas padding.
                let exact = ((right - x) * frame.scale - w as f32).abs() < 0.01
                    && ((bottom - y) * frame.scale - h as f32).abs() < 0.01;
                resolved.push((
                    binding.index(groups),
                    Quad {
                        dest: q.dest,
                        uv,
                        exact: exact.into(),
                    },
                ));
            }
            if resolved.len() == frame.textures.len() {
                return;
            }
        }
    }
}

impl Cache {
    fn reset_atlas(&mut self) {
        self.token = Rc::new(());
        self.generation += 1;
        self.pages.clear();
        self.slots.clear();
    }

    fn locate(&mut self, queue: &wgpu::Queue, q: &TexturedQuad, spill: bool) -> Option<Location> {
        let bitmap = &q.bitmap;
        let (w, h) = bitmap.rgba.dimensions();
        let pack = (1..=256).contains(&w)
            && (1..=256).contains(&h)
            && q.uv.iter().all(|v| (0.0..=1.0).contains(v));
        let attachment = bitmap.attachment(RefCell::<Option<Attachment>>::default);
        let mut attached = attachment.borrow_mut();
        let id = Rc::as_ptr(bitmap);
        if let Some(a) = attached.as_ref()
            && a.token.ptr_eq(&Rc::downgrade(&self.token))
            && match a.location {
                Location::Atlas(_) => pack,
                Location::Dedicated(key) => !pack && key == id,
            }
        {
            return Some(a.location);
        }
        // Different caches and mixed UVs can displace the one attachment.
        // Look up the original allocation before uploading another copy.
        let location = if pack && let Some((_, slot)) = self.slots.get(&id) {
            Location::Atlas(*slot)
        } else if pack && !spill {
            let slot = self.reserve(w, h)?;
            atlas::upload(
                queue,
                &self.pages[slot.page].binding.texture,
                Some(slot.rect),
                &bitmap.rgba,
            );
            self.slots.insert(id, (Rc::downgrade(bitmap), slot));
            Location::Atlas(slot)
        } else {
            self.dedicate(queue, bitmap)
        };
        *attached = Some(Attachment {
            token: Rc::downgrade(&self.token),
            location,
        });
        Some(location)
    }

    fn reserve(&mut self, width: u32, height: u32) -> Option<Slot> {
        for (page, atlas) in self.pages.iter_mut().enumerate() {
            if let Some(rect) = atlas.shelf.reserve(self.side, width, height) {
                return Some(Slot { page, rect });
            }
        }
        if self.pages.len() == self.max_pages {
            return None;
        }
        let mut shelf = Shelf::default();
        let rect = shelf.reserve(self.side, width, height)?;
        let page = self.pages.len();
        self.pages.push(Page {
            shelf,
            binding: self.binding(self.side, self.side),
        });
        Some(Slot { page, rect })
    }

    fn dedicate(&mut self, queue: &wgpu::Queue, bitmap: &Rc<Bitmap>) -> Location {
        let id = Rc::as_ptr(bitmap);
        if !self.dedicated.contains_key(&id) {
            let binding = self.binding(bitmap.rgba.width(), bitmap.rgba.height());
            atlas::upload(queue, &binding.texture, None, &bitmap.rgba);
            self.dedicated.insert(
                id,
                Dedicated {
                    owner: Rc::downgrade(bitmap),
                    binding,
                },
            );
        }
        Location::Dedicated(id)
    }

    fn binding(&self, width: u32, height: u32) -> Binding {
        let device = &self.device;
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
        Binding {
            texture,
            group,
            frame_index: None,
        }
    }
}
