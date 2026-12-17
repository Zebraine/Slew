//! Native input to logical editor transitions, in delivery order.
use gpui::{Keystroke, MouseButton, Pixels, Point, ScrollDelta};
use logisim_editor::{
    Camera, KeyEvent, KeyId, Modifiers, PointF, RectF,
    geometry::ZoomEvent,
    input::{CanvasInput, EditKey},
    shortcuts::{self, Chord},
};
use logisim_preferences::shortcuts::canonical_key;

pub fn modifiers(m: gpui::Modifiers, mac: bool) -> Modifiers {
    Modifiers {
        command: if mac { m.platform } else { m.control },
        ctrl: m.control,
        shift: m.shift,
        alt: m.alt,
    }
}

pub(crate) fn control_key(key: &str) -> &str {
    match key {
        "return" | "kp_enter" => "enter",
        "esc" => "escape",
        "arrowup" => "up",
        "arrowdown" => "down",
        "arrowleft" => "left",
        "arrowright" => "right",
        other => other,
    }
}
pub fn key_event(stroke: &Keystroke, mac: bool, pressed: bool, repeat: bool) -> Option<KeyEvent> {
    let m = stroke.modifiers;
    if pressed && (m.function || (!mac && m.platform)) {
        return None;
    }
    let name = match control_key(&stroke.key) {
        "iso_left_tab" => "Tab",
        "page_up" => "PageUp",
        "page_down" => "PageDown",
        other => other,
    };
    Some(KeyEvent {
        key: KeyId::Named(canonical_key(name)?),
        modifiers: modifiers(m, mac),
        pressed,
        repeat,
    })
}

pub fn chord(stroke: &Keystroke, mac: bool) -> Option<Chord> {
    let e = key_event(stroke, mac, true, false)?;
    Some(shortcuts::chord(e.key, e.modifiers, mac))
}

pub(crate) fn edit_key(key: KeyId) -> Option<EditKey> {
    Some(match key.name() {
        "Escape" => EditKey::Escape,
        "Backspace" => EditKey::Backspace,
        "Delete" => EditKey::Delete,
        "Enter" => EditKey::Enter,
        "Up" => EditKey::Up,
        "Left" => EditKey::Left,
        "Right" => EditKey::Right,
        "Down" => EditKey::Down,
        "0" => EditKey::Zero,
        "1" => EditKey::One,
        _ => return None,
    })
}

pub(crate) fn logical(p: Point<Pixels>) -> PointF {
    PointF::new(p.x.into(), p.y.into())
}

pub(crate) fn scroll(delta: ScrollDelta) -> ZoomEvent {
    match delta {
        ScrollDelta::Pixels(p) => ZoomEvent::Points(p.y.into()),
        ScrollDelta::Lines(p) => ZoomEvent::Lines(p.y),
    }
}

#[derive(Default)]
pub(crate) struct Pointer {
    pub at: Option<PointF>,
    pub mods: Modifiers,
    pub space: bool,
    press: Option<(MouseButton, PointF)>,
    dragging: bool,
    pan: bool,
}

impl Pointer {
    pub fn captured(&self) -> bool {
        self.press.is_some()
    }

    pub fn sample(&self, camera: Camera, rect: RectF) -> CanvasInput {
        CanvasInput {
            camera,
            rect,
            pointer: self.at,
            modifiers: self.mods,
            hovered: self.at.is_some_and(|p| rect.contains(p)),
            down: matches!(self.press, Some((MouseButton::Left, _))),
            panning: self.space || self.pan,
            ..Default::default()
        }
    }

    pub fn press(
        &mut self,
        button: MouseButton,
        at: PointF,
        camera: Camera,
        rect: RectF,
    ) -> CanvasInput {
        self.press = Some((button, at));
        self.at = Some(at);
        self.pan = button == MouseButton::Middle || (button == MouseButton::Left && self.space);
        CanvasInput {
            pressed: button == MouseButton::Left,
            ..self.sample(camera, rect)
        }
    }

    pub fn motion(&mut self, at: PointF, camera: &mut Camera, rect: RectF) -> CanvasInput {
        let last = self.at.replace(at).unwrap_or(at);
        let mut start = None;
        if let Some((button, origin)) = self.press {
            self.pan |= self.space;
            if self.pan {
                camera.pan(at - last);
            } else if !self.dragging && at.distance(origin) >= 4. {
                self.dragging = true;
                if button == MouseButton::Left {
                    start = Some(origin)
                }
            }
        }
        let sample = self.sample(*camera, rect);
        CanvasInput {
            drag_origin: start,
            dragging: self.dragging && sample.down && !self.pan,
            ..sample
        }
    }

    pub fn release(
        &mut self,
        button: MouseButton,
        clicks: usize,
        at: PointF,
        camera: &mut Camera,
        rect: RectF,
    ) -> Option<CanvasInput> {
        if self.press?.0 != button {
            return None;
        }
        let mut sample = self.motion(at, camera, rect);
        let click = sample.hovered && !sample.panning && !self.dragging;
        sample.drag_stopped = sample.dragging;
        sample.clicked = click && sample.down;
        sample.double_clicked = sample.clicked && clicks == 2;
        sample.secondary_clicked = click && button == MouseButton::Right;
        sample.down = false;
        self.press = None;
        self.dragging = false;
        self.pan = false;
        Some(sample)
    }
}

#[cfg(test)]
mod tests;
