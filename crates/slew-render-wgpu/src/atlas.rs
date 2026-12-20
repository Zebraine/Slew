use image::RgbaImage;
use slew_render::gpu_batch::{AtlasRect, premultiplied_pixels};

pub(super) fn upload(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    rect: Option<AtlasRect>,
    image: &RgbaImage,
) {
    let mut copy = texture.as_image_copy();
    let [width, height] = if let Some(rect) = rect {
        let [x, y] = rect.upload_origin();
        copy.origin = wgpu::Origin3d { x, y, z: 0 };
        rect.upload_size()
    } else {
        [image.width(), image.height()]
    };
    queue.write_texture(
        copy,
        &premultiplied_pixels(image, rect.is_some()),
        wgpu::TexelCopyBufferLayout {
            bytes_per_row: Some(width * 4),
            ..Default::default()
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}

#[cfg(test)]
mod tests;
