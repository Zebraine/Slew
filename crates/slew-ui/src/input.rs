//! Native events to the shared canvas protocol.
use gpui::{Keystroke, MouseButton, Pixels, Point, ScrollDelta};
use slew_app::input::{self, KeyModifiers, PointerButton};
pub(crate) use slew_app::input::{Pointer, control_key};
use slew_editor::{KeyEvent, Modifiers, PointF, geometry::ZoomEvent, shortcuts::Chord};

pub(crate) fn button(b: MouseButton) -> PointerButton {
    match b {
        MouseButton::Left => PointerButton::Left,
        MouseButton::Right => PointerButton::Right,
        MouseButton::Middle => PointerButton::Middle,
        _ => PointerButton::Other,
    }
}

pub(crate) fn keys(m: gpui::Modifiers) -> KeyModifiers {
    KeyModifiers {
        control: m.control,
        shift: m.shift,
        alt: m.alt,
        platform: m.platform,
        function: m.function,
    }
}
pub fn modifiers(m: gpui::Modifiers, mac: bool) -> Modifiers {
    input::modifiers(keys(m), mac)
}
pub fn key_event(stroke: &Keystroke, mac: bool, pressed: bool, repeat: bool) -> Option<KeyEvent> {
    input::key_event(&stroke.key, keys(stroke.modifiers), mac, pressed, repeat)
}
pub fn chord(stroke: &Keystroke, mac: bool) -> Option<Chord> {
    input::chord(&stroke.key, keys(stroke.modifiers), mac)
}
pub(crate) fn logical(p: Point<Pixels>) -> PointF {
    PointF::new(p.x.into(), p.y.into())
}

pub(crate) fn scroll(delta: ScrollDelta) -> ZoomEvent {
    input::scroll(match delta {
        ScrollDelta::Pixels(p) => input::ScrollDelta::Pixels(p.y.into()),
        ScrollDelta::Lines(p) => input::ScrollDelta::Lines(p.y),
    })
}

#[cfg(test)]
mod tests;
