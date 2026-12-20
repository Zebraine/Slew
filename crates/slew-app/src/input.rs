//! Native input to logical editor transitions, in delivery order.
mod hover;
mod ime;
pub use hover::{CursorKind, HoverState};
pub use ime::{Composition, accepts_text_input, caret_bounds};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerButton {
    Left,
    Right,
    Middle,
    Other,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyModifiers {
    pub control: bool,
    pub shift: bool,
    pub alt: bool,
    pub platform: bool,
    pub function: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScrollDelta {
    Pixels(f32),
    Lines(f32),
}

use crate::WorkspaceState;
use slew_editor::{
    Camera, KeyEvent, KeyId, Modifiers, PointF, RectF,
    drawing::Viewport,
    geometry::ZoomEvent,
    input::CanvasInput,
    shortcuts::{self, Chord},
};
use slew_preferences::shortcuts::canonical_key;

pub fn modifiers(m: KeyModifiers, mac: bool) -> Modifiers {
    Modifiers {
        command: if mac { m.platform } else { m.control },
        ctrl: m.control,
        shift: m.shift,
        alt: m.alt,
    }
}

pub fn control_key(key: &str) -> &str {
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
pub fn key_event(
    key: &str,
    m: KeyModifiers,
    mac: bool,
    pressed: bool,
    repeat: bool,
) -> Option<KeyEvent> {
    if pressed && (m.function || (!mac && m.platform)) {
        return None;
    }
    let name = match control_key(key) {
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

pub fn chord(key: &str, m: KeyModifiers, mac: bool) -> Option<Chord> {
    let e = key_event(key, m, mac, true, false)?;
    Some(shortcuts::chord(e.key, e.modifiers, mac))
}

pub fn scroll(delta: ScrollDelta) -> ZoomEvent {
    match delta {
        ScrollDelta::Pixels(p) => ZoomEvent::Points(p),
        ScrollDelta::Lines(p) => ZoomEvent::Lines(p),
    }
}

#[derive(Default)]
pub struct Pointer {
    pub at: Option<PointF>,
    pub mods: Modifiers,
    pub space: bool,
    press: Option<(PointerButton, PointF)>,
    dragging: bool,
    pan: bool,
}

/// Operations that require a shell effect before normal key dispatch.
#[derive(Debug, PartialEq, Eq)]
pub enum KeyAction {
    Ignore,
    Pan,
    ResetCamera,
    Paste,
    Dispatch,
}

pub fn captures_plugin_text(m: &WorkspaceState) -> bool {
    m.editor
        .simulation
        .plugin_keyboard
        .as_ref()
        .is_some_and(|f| f.target.binding.text)
}
impl Composition {
    pub fn handles_key_down(
        &self,
        m: &WorkspaceState,
        key: &str,
        modifiers: KeyModifiers,
        prefer_text: bool,
    ) -> bool {
        let plugin = captures_plugin_text(m);
        let release = plugin && modifiers.shift && control_key(key) == "escape";
        release || ((!prefer_text || plugin) && self.marked_text_range().is_none())
    }
}
impl Pointer {
    pub fn key<const ART: bool>(
        &mut self,
        m: &WorkspaceState,
        event: KeyEvent,
        focused: bool,
    ) -> KeyAction {
        if m.disabled() || !focused || m.editor.session.context.appearance_mode != ART {
            return KeyAction::Ignore;
        }
        self.mods = event.modifiers;
        let sim = &m.editor.simulation;
        let name = event.key.name();
        if !sim.typing() && name == "Space" && (!event.pressed || self.mods == Modifiers::default())
        {
            self.space = event.pressed;
            return KeyAction::Pan;
        }
        if event.pressed && self.mods.command && !self.mods.shift && !self.mods.alt {
            if !sim.typing() && name == "0" {
                return KeyAction::ResetCamera;
            }
            if sim.keyboard_focus.is_some() && name == "V" {
                return KeyAction::Paste;
            }
        }
        KeyAction::Dispatch
    }

    pub fn zoom(&mut self, viewport: &mut Viewport, at: PointF, event: ZoomEvent, invert: bool) {
        self.at = Some(at);
        viewport
            .camera
            .scroll(event, at - viewport.rect.min, invert)
    }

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
            down: matches!(self.press, Some((PointerButton::Left, _))),
            panning: self.space || self.pan,
            ..Default::default()
        }
    }

    pub fn press(
        &mut self,
        button: PointerButton,
        at: PointF,
        camera: Camera,
        rect: RectF,
    ) -> CanvasInput {
        self.press = Some((button, at));
        self.at = Some(at);
        self.pan = button == PointerButton::Middle || (button == PointerButton::Left && self.space);
        CanvasInput {
            pressed: button == PointerButton::Left,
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
                if button == PointerButton::Left {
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
        button: PointerButton,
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
        sample.secondary_clicked = click && button == PointerButton::Right;
        sample.down = false;
        self.press = None;
        self.dragging = false;
        self.pan = false;
        Some(sample)
    }
}

#[cfg(test)]
mod tests;
