use super::pipeline::{self, Quad};
use rune_gpu as gpu;
use slew_render::gpu_batch::{
    ATLAS_MAX_SIDE, AtlasRect, DEFAULT_ATLAS_SIDE, MAX_ATLAS_PAGES, Shelf, TextureCacheStats,
    atlas_eligible, exact_sampling, premultiplied_pixels,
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

/// Clone to share bitmap uploads across canvases on one device and thread.
#[derive(Clone)]
pub struct TextureCache(Rc<RefCell<Cache>>);

// Each map retains a Weak for as long as it uses an allocation as a key.
// This prevents address reuse without keeping the image pixels alive.
type BitmapId = *const Bitmap;

struct Cache {
    device: gpu::Device,
    layout: gpu::BindGroupLayout,
    nearest: gpu::Sampler,
    linear: gpu::Sampler,
    side: u32,
    max_pages: usize,
    first_side: u32,
    occupied: usize,
    until_prune: u8,
    pages: Vec<Page>,
    slots: HashMap<BitmapId, (Weak<Bitmap>, Slot)>,
    dedicated: HashMap<BitmapId, Dedicated>,
    token: Rc<()>,
    generation: u64,
    resets: u64,
}

struct Binding {
    texture: gpu::Texture,
    group: gpu::BindGroup,
    /// Unique group key within this preparation attempt. Assigned on first use.
    frame_index: Option<usize>,
}

impl Binding {
    fn index(&mut self, groups: &mut Vec<gpu::BindGroup>) -> usize {
        *self.frame_index.get_or_insert_with(|| {
            groups.push(self.group.clone());
            groups.len() - 1
        })
    }
}

struct Page {
    side: u32,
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
    rect: AtlasRect,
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
    pub fn new(device: &gpu::Device) -> Self {
        Self(Rc::new(RefCell::new(Cache {
            device: device.clone(),
            layout: pipeline::texture_layout(device),
            nearest: device.create_sampler(&gpu::SamplerDescriptor::default()),
            linear: device.create_sampler(&gpu::SamplerDescriptor {
                mag_filter: gpu::FilterMode::Linear,
                min_filter: gpu::FilterMode::Linear,
                ..Default::default()
            }),
            side: DEFAULT_ATLAS_SIDE.min(device.limits().max_texture_dimension_2d),
            max_pages: MAX_ATLAS_PAGES,
            first_side: 0,
            occupied: 0,
            until_prune: 120,
            pages: Vec::new(),
            slots: HashMap::new(),
            dedicated: HashMap::new(),
            token: Rc::new(()),
            generation: 0,
            resets: 0,
        })))
    }

    #[cfg(test)]
    pub(super) fn small(device: &gpu::Device, side: u32, max_pages: usize) -> Self {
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
            atlas_entries: cache.occupied,
            dedicated_textures: cache.dedicated.len(),
            atlas_bytes: cache
                .pages
                .iter()
                .map(|p| u64::from(p.side).pow(2) * 4)
                .sum(),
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

    #[cfg(test)]
    pub(super) fn owners(&self) -> usize {
        self.0.borrow().slots.len()
    }

    pub(super) fn layout(&self, device: &gpu::Device) -> gpu::BindGroupLayout {
        let cache = self.0.borrow();
        assert_eq!(
            &cache.device, device,
            "texture cache belongs to another device"
        );
        cache.layout.clone()
    }

    pub(super) fn resolve(
        &self,
        queue: &gpu::Queue,
        frame: &GpuFrame,
        groups: &mut Vec<gpu::BindGroup>,
        resolved: &mut Vec<(usize, Quad)>,
    ) {
        let mut cache = self.0.borrow_mut();
        // Weak keys prevent address reuse but keep dead allocation headers alive.
        // Prune off the hot path. Pixels remain occupied until a whole-page reset.
        cache.until_prune -= 1;
        if cache.until_prune == 0 {
            cache
                .slots
                .retain(|_, (owner, _)| owner.strong_count() != 0);
            cache.until_prune = 120;
        }
        // Leave headroom for labels which appear after the first snapshot.
        // Dense frames start with a larger shelf to preserve draw coalescing.
        cache.first_side = if frame.textures.len() <= 128 {
            512
        } else {
            1024
        };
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
                        let uv = slot.rect.remap_uv(cache.pages[slot.page].side, q.uv);
                        (&mut cache.pages[slot.page].binding, uv)
                    }
                    Location::Dedicated(id) => {
                        (&mut cache.dedicated.get_mut(&id).unwrap().binding, q.uv)
                    }
                };
                let exact = exact_sampling(q.dest, frame.scale, q.bitmap.rgba.dimensions());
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
        self.occupied = 0;
    }

    fn locate(&mut self, queue: &gpu::Queue, q: &TexturedQuad, spill: bool) -> Option<Location> {
        let bitmap = &q.bitmap;
        let (w, h) = bitmap.rgba.dimensions();
        let pack = atlas_eligible(w, h, q.uv, ATLAS_MAX_SIDE);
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
            upload(
                queue,
                &self.pages[slot.page].binding.texture,
                Some(slot.rect),
                &bitmap.rgba,
            );
            self.occupied += 1;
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
            if let Some(rect) = atlas.shelf.reserve(atlas.side, width, height) {
                return Some(Slot { page, rect });
            }
        }
        if self.pages.len() == self.max_pages {
            return None;
        }
        let mut shelf = Shelf::default();
        // Live labels can just overflow the initial page. Add a medium
        // page before growing to full size, without relocating any live UVs.
        let side = self.side.min(match self.pages.len() {
            0 => self.first_side,
            1 => 1024,
            _ => self.side,
        });
        let rect = shelf.reserve(side, width, height)?;
        let page = self.pages.len();
        self.pages.push(Page {
            shelf,
            side,
            binding: self.binding(side, side),
        });
        Some(Slot { page, rect })
    }

    fn dedicate(&mut self, queue: &gpu::Queue, bitmap: &Rc<Bitmap>) -> Location {
        let id = Rc::as_ptr(bitmap);
        if !self.dedicated.contains_key(&id) {
            let binding = self.binding(bitmap.rgba.width(), bitmap.rgba.height());
            upload(queue, &binding.texture, None, &bitmap.rgba);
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
        let texture = device.create_texture(&gpu::TextureDescriptor {
            label: Some("Slew bitmap"),
            size: gpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: gpu::TextureDimension::D2,
            format: gpu::TextureFormat::Rgba8Unorm,
            usage: gpu::TextureUsages::TEXTURE_BINDING | gpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let group = device.create_bind_group(&gpu::BindGroupDescriptor {
            label: Some("Slew bitmap"),
            layout: &self.layout,
            entries: &[
                gpu::BindGroupEntry {
                    binding: 0,
                    resource: gpu::BindingResource::TextureView(&view),
                },
                gpu::BindGroupEntry {
                    binding: 1,
                    resource: gpu::BindingResource::Sampler(&self.nearest),
                },
                gpu::BindGroupEntry {
                    binding: 2,
                    resource: gpu::BindingResource::Sampler(&self.linear),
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

fn upload(
    queue: &gpu::Queue,
    texture: &gpu::Texture,
    rect: Option<AtlasRect>,
    image: &image::RgbaImage,
) {
    let mut copy = texture.as_image_copy();
    let [width, height] = if let Some(r) = rect {
        let [x, y] = r.upload_origin();
        copy.origin = gpu::Origin3d { x, y, z: 0 };
        r.upload_size()
    } else {
        [image.width(), image.height()]
    };
    queue.write_texture(
        copy,
        &premultiplied_pixels(image, rect.is_some()),
        gpu::TexelCopyBufferLayout {
            bytes_per_row: Some(width * 4),
            ..Default::default()
        },
        gpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}
