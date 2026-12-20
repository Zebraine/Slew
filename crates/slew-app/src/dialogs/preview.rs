use super::{DialogState, HostDialog};
use crate::input::PointerButton;
use slew_editor::{
    Camera, PointF, RectF,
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
#[derive(Clone, Copy, PartialEq)]
pub enum Op {
    Out,
    In,
    Fit,
    Actual,
    Match,
    Grid,
    Scale(u8),
    ChoosePath,
}

impl ExportPreview {
    /// Only a validated ChoosePath operation requests a rendered frame.
    pub fn apply(&mut self, op: Op, main_camera: Camera, m: &crate::WorkspaceState) -> Option<f32> {
        let p = self;
        let size = p.rect.get().size();
        match op {
            Op::ChoosePath => return p.validate().ok(),
            Op::Scale(scale) => {
                p.scale = scale.to_string();
                return None;
            }
            Op::Grid => {
                p.grid = !p.grid;
                return None;
            }
            Op::Match => p.camera = main_camera,
            Op::Out => p.camera.set_zoom(p.camera.zoom / 1.1, size),
            Op::In => p.camera.set_zoom(p.camera.zoom * 1.1, size),
            Op::Actual => p.camera.set_zoom(1., size),
            Op::Fit => m.editor.fit(&mut p.camera, size),
        }
        p.update_zoom();
        None
    }

    pub fn scroll(
        &mut self,
        at: slew_editor::PointF,
        event: slew_editor::geometry::ZoomEvent,
        invert: bool,
    ) {
        self.camera.scroll(event, at - self.rect.get().min, invert);
        self.update_zoom();
    }
}

impl DialogState {
    pub fn preview_zoom(
        &mut self,
        at: PointF,
        event: slew_editor::geometry::ZoomEvent,
        invert: bool,
    ) -> bool {
        let Some(HostDialog::ExportPreview(p)) = &mut self.host else {
            return false;
        };
        self.pan.at = Some(at);
        p.scroll(at, event, invert);
        true
    }
    pub fn start_preview_pan(&mut self, button: PointerButton, at: PointF) -> bool {
        let Some(HostDialog::ExportPreview(p)) = &self.host else {
            return false;
        };
        if self.pan.captured() || !matches!(button, PointerButton::Left | PointerButton::Middle) {
            return false;
        }
        self.pan.space = true;
        self.pan.press(button, at, p.camera, p.rect.get());
        true
    }
    pub fn move_preview_pan(&mut self, at: PointF) -> bool {
        let Some(HostDialog::ExportPreview(p)) = &mut self.host else {
            return false;
        };
        self.pan.motion(at, &mut p.camera, p.rect.get());
        true
    }
    pub fn release_preview_pan(
        &mut self,
        button: PointerButton,
        clicks: usize,
        at: PointF,
    ) -> bool {
        let Some(HostDialog::ExportPreview(p)) = &mut self.host else {
            return false;
        };
        self.pan
            .release(button, clicks, at, &mut p.camera, p.rect.get())
            .is_some()
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_grid_and_camera_are_independent_until_capture() {
        let m = crate::WorkspaceState::default();
        let mut p = ExportPreview::new(Camera::default(), true);
        p.rect.set(RectF::from_min_size(
            Default::default(),
            slew_editor::Vec2F::splat(200.),
        ));
        let mut main = Camera::default();
        main.set_zoom(2., p.rect.get().size());
        p.apply(Op::In, main, &m);
        assert_eq!(p.zoom, "110");
        p.apply(Op::Scale(3), main, &m);
        p.apply(Op::Grid, main, &m);
        assert!(!p.grid);
        assert_eq!(p.zoom, "110");
        p.apply(Op::Match, main, &m);
        assert_eq!(p.camera.offset, main.offset);
        assert_eq!(p.camera.zoom, main.zoom);
        assert_eq!(p.zoom, "200");
        assert_eq!(p.apply(Op::ChoosePath, main, &m), Some(3.));
        p.edit_zoom("450%");
        assert_eq!(p.apply(Op::ChoosePath, main, &m), None);
        p.apply(Op::Actual, main, &m);
        assert_eq!(p.zoom, "100");
    }

    #[test]
    fn preview_drag_uses_both_pan_buttons_and_releases_capture() {
        let mut state = DialogState::default();
        let camera = Camera::default();
        let at = PointF::new(30., 30.);
        for button in [PointerButton::Left, PointerButton::Middle] {
            state.present_host(HostDialog::ExportPreview(ExportPreview::new(camera, false)));
            assert!(!state.start_preview_pan(PointerButton::Right, at));
            assert!(state.start_preview_pan(button, at));
            let end = PointF::new(92., 75.);
            assert!(state.move_preview_pan(end));
            assert!(state.release_preview_pan(button, 1, end));
            assert!(!state.pan.captured());
            let Some(HostDialog::ExportPreview(p)) = &state.host else {
                panic!()
            };
            assert_eq!(p.camera.offset, camera.offset + (end - at));
        }
    }
}
