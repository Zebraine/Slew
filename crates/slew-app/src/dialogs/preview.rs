use slew_editor::{
    Camera, RectF,
    drawing::Viewport,
    geometry::{MAX_ZOOM, MIN_ZOOM},
};
use slew_render::cpu as export;
use std::cell::Cell;

/// The picker retains just these settings for Back, never the live canvas caches.
#[derive(Clone)]
pub struct ExportPreview {
    pub camera: Camera,
    pub rect: Cell<RectF>,
    pub grid: bool,
    pub zoom: String,
    pub scale: String,
}

fn decimal(text: &str) -> Option<f32> {
    let text = text.trim();
    if !text.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    text.parse().ok()
}

impl ExportPreview {
    pub fn new(camera: Camera, grid: bool) -> Self {
        let mut preview = Self {
            camera,
            rect: Cell::default(),
            grid,
            zoom: String::new(),
            scale: "1".into(),
        };
        preview.update_zoom();
        preview
    }

    pub fn viewport(&self) -> Viewport {
        Viewport {
            camera: self.camera,
            rect: self.rect.get(),
        }
    }

    pub fn update_zoom(&mut self) {
        self.zoom = format!("{:.2}", self.camera.zoom * 100.)
            .trim_end_matches('0')
            .trim_end_matches('.')
            .into();
    }

    pub fn zoom_factor(&self) -> Option<f32> {
        let text = self.zoom.trim();
        let factor = decimal(text.strip_suffix('%').unwrap_or(text))? / 100.;
        (MIN_ZOOM..=MAX_ZOOM).contains(&factor).then_some(factor)
    }

    pub fn factor(&self) -> Option<f32> {
        decimal(&self.scale).filter(|s| (0.25..=8.).contains(s))
    }

    pub fn edit_zoom(&mut self, text: &str) {
        if text != self.zoom {
            self.zoom = text.into();
            if let Some(zoom) = self.zoom_factor() {
                self.camera.set_zoom(zoom, self.rect.get().size());
            }
        }
    }

    pub fn validate(&self) -> Result<f32, &'static str> {
        if self.zoom_factor().is_none() {
            return Err("Enter a view zoom from 20% to 400%.");
        }
        let scale = self
            .factor()
            .ok_or("Enter an export scale from 0.25 to 8.")?;
        let (w, h) = export::dimensions(self.rect.get(), scale);
        if !export::supported(w, h) {
            return Err(
                "Reduce the scale. Limit of 32,768 px per side and 33,554,432 pixels total.",
            );
        }
        Ok(scale)
    }
}
