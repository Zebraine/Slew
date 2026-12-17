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
