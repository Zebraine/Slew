//! Viewport navigation, independent of circuit or simulator state.
use crate::shortcuts::ChordUi as _;

use egui::{Event, MouseWheelUnit, PointerButton, Rect, Sense, Ui, Vec2, vec2};

pub(crate) use logisim_editor::geometry::{MAX_ZOOM, MIN_ZOOM};
use logisim_editor::{Vec2F, geometry::Camera as Viewport};

fn logical(v: Vec2) -> Vec2F {
    Vec2F::new(v.x, v.y)
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Camera {
    pub zoom: f32,
    pub offset: Vec2,
}

impl From<Viewport> for Camera {
    fn from(v: Viewport) -> Self {
        Self {
            zoom: v.zoom,
            offset: vec2(v.offset.x, v.offset.y),
        }
    }
}
impl Default for Camera {
    fn default() -> Self {
        Viewport::default().into()
    }
}
impl Camera {
    fn viewport(self) -> Viewport {
        Viewport {
            zoom: self.zoom,
            offset: logical(self.offset),
        }
    }
    pub fn world_at(self, local: Vec2) -> Vec2 {
        let v = self.viewport().world_at(logical(local));
        vec2(v.x, v.y)
    }
    pub fn zoom_at(&mut self, zoom: f32, anchor: Vec2) {
        let mut v = self.viewport();
        v.zoom_at(zoom, logical(anchor));
        *self = v.into();
    }
    pub fn pan(&mut self, delta: Vec2) {
        let mut v = self.viewport();
        v.pan(logical(delta));
        *self = v.into();
    }
}

pub(crate) struct Canvas {
    pub camera: Camera,
    pub typing: bool,
    pub rect: Rect,
}

impl Default for Canvas {
    fn default() -> Self {
        Self {
            camera: Camera::default(),
            typing: false,
            rect: Rect::NOTHING,
        }
    }
}

impl Canvas {
    pub fn world(&self, screen: egui::Pos2) -> Vec2 {
        self.camera.world_at(screen - self.rect.min)
    }

    pub fn screen(&self, point: logisim_core::Point) -> egui::Pos2 {
        self.screen_vec(vec2(point.x as f32, point.y as f32))
    }

    pub fn screen_vec(&self, world: Vec2) -> egui::Pos2 {
        self.rect.min + self.camera.offset + world * self.camera.zoom
    }
    pub fn reset(&mut self) {
        self.camera = Camera::default();
    }

    pub fn set_zoom(&mut self, zoom: f32) {
        let anchor = if self.rect.is_positive() {
            self.rect.size() * 0.5
        } else {
            Vec2::ZERO
        };
        self.camera.zoom_at(zoom, anchor);
    }

    pub fn show(&mut self, ui: &mut Ui, preferences: &crate::Settings) -> egui::Response {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        self.rect = rect;
        if response.clicked() || response.is_pointer_button_down_on() {
            response.request_focus();
        }
        if ui.is_enabled()
            && !crate::shortcuts::popup_open(ui.ctx())
            && (response.has_focus()
                || (response.hovered() && !ui.ctx().egui_wants_keyboard_input()))
            && crate::shortcuts::Chord::consume(ui, egui::Modifiers::COMMAND, egui::Key::Num0)
        {
            self.reset();
        }

        let space = !self.typing && ui.input(|i| i.key_down(egui::Key::Space));
        let dragging = response.dragged_by(PointerButton::Middle)
            || (space && response.dragged_by(PointerButton::Primary));
        if ui.is_enabled() && dragging {
            self.camera.pan(ui.input(|i| i.pointer.delta()));
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if response.hovered() && space {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }

        if ui.is_enabled() && response.hovered() && !crate::shortcuts::popup_open(ui.ctx()) {
            let anchor = ui.input(|i| i.pointer.hover_pos()).unwrap_or(rect.center()) - rect.min;
            ui.input(|i| {
                for event in &i.events {
                    match event {
                        Event::MouseWheel { unit, delta, .. } => {
                            let steps = match unit {
                                MouseWheelUnit::Line => delta.y,
                                MouseWheelUnit::Point => delta.y / 40.0,
                                MouseWheelUnit::Page => delta.y * 5.0,
                            };
                            let steps = if preferences.invert_wheel_zoom {
                                -steps
                            } else {
                                steps
                            };
                            self.camera.zoom_at(
                                self.camera.zoom * 1.1_f32.powf(steps.clamp(-8.0, 8.0)),
                                anchor,
                            );
                        }
                        Event::Zoom(factor) => {
                            self.camera.zoom_at(self.camera.zoom * factor, anchor);
                        }
                        _ => {}
                    }
                }
            });
        }

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0, crate::theme::palette(painter.ctx()).canvas);
        if preferences.show_grid {
            self.paint_grid(&painter, rect);
        }

        // A subtle world-origin marker makes an otherwise empty viewport navigable.
        let origin = rect.min + self.camera.offset;
        if preferences.show_origin_marker && rect.shrink(12.0).contains(origin) {
            let stroke = egui::Stroke::new(1.0, crate::theme::palette(painter.ctx()).faint);
            painter.line_segment([origin - vec2(3.0, 0.0), origin + vec2(3.0, 0.0)], stroke);
            painter.line_segment([origin - vec2(0.0, 3.0), origin + vec2(0.0, 3.0)], stroke);
        }
        response
    }

    fn paint_grid(&self, painter: &egui::Painter, rect: Rect) {
        let mut spacing = 10.0 * self.camera.zoom;
        // Thin the grid at low zoom, keeping drawing work bounded by viewport size.
        while spacing < 7.0 {
            spacing *= 2.0;
        }
        let start = rect.min
            + vec2(
                self.camera.offset.x.rem_euclid(spacing),
                self.camera.offset.y.rem_euclid(spacing),
            );
        let columns = (rect.width() / spacing).ceil() as usize;
        let rows = (rect.height() / spacing).ceil() as usize;
        let mut mesh = egui::Mesh::default();
        let color = crate::theme::palette(painter.ctx()).grid();
        for column in 0..=columns {
            for row in 0..=rows {
                let point = start + vec2(column as f32, row as f32) * spacing;
                if rect.contains(point) {
                    mesh.add_colored_rect(Rect::from_center_size(point, Vec2::splat(1.0)), color);
                }
            }
        }
        painter.add(mesh);
    }
}

#[cfg(test)]
mod tests;
