//! Logical input after platform key and pointer mapping.
use crate::PointF;

/// Names use the portable shortcut vocabulary (e.g. "Up", "A", "F5").
/// Keep standalone modifier keys distinct so capture can ignore them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyId {
    Named(&'static str),
    Modifier(&'static str),
}
impl KeyId {
    pub fn name(self) -> &'static str {
        match self {
            Self::Named(name) | Self::Modifier(name) => name,
        }
    }
    pub fn is_modifier(self) -> bool {
        matches!(self, Self::Modifier(_))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    /// Platform command key. On non-Mac platforms this may also be reported as Ctrl.
    pub command: bool,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: KeyId,
    pub modifiers: Modifiers,
    pub pressed: bool,
    pub repeat: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerButton {
    Primary,
    Secondary,
    Middle,
    Back,
    Forward,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerPhase {
    Press(PointerButton),
    Move,
    Release(PointerButton),
    Cancel,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointerEvent {
    pub position: PointF,
    pub phase: PointerPhase,
    pub modifiers: Modifiers,
}

/// Pointer sample and gesture transitions in logical screen coordinates.
/// Drag origin is supplied once, when the platform's drag threshold is crossed.
#[derive(Clone, Copy, Debug, Default)]
pub struct CanvasInput {
    pub camera: crate::Camera,
    pub rect: crate::RectF,
    pub pointer: Option<PointF>,
    pub modifiers: Modifiers,
    pub hovered: bool,
    pub pressed: bool,
    pub down: bool,
    pub drag_origin: Option<PointF>,
    pub dragging: bool,
    pub drag_stopped: bool,
    pub clicked: bool,
    pub double_clicked: bool,
    pub secondary_clicked: bool,
    pub panning: bool,
    pub blocked: bool,
}
impl CanvasInput {
    pub fn world(&self, point: PointF) -> crate::Vec2F {
        self.camera.world(self.rect.min, point)
    }
    pub fn screen(&self, point: logisim_core::Point) -> PointF {
        self.camera
            .screen(self.rect.min, crate::bounds::pos(point).to_vec())
    }
    pub fn tolerance(&self) -> f32 {
        7.0 / self.camera.zoom
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKey {
    Escape,
    Delete,
    Backspace,
    Enter,
    Left,
    Right,
    Up,
    Down,
    Zero,
    One,
}
