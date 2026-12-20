use gpui::CursorStyle;
use slew_app::input::CursorKind;
pub(super) fn style(kind: CursorKind) -> CursorStyle {
    match kind {
        CursorKind::Default => CursorStyle::Arrow,
        CursorKind::Crosshair => CursorStyle::Crosshair,
        CursorKind::PointingHand => CursorStyle::PointingHand,
        CursorKind::Grab => CursorStyle::ClosedHand,
        CursorKind::OpenHand => CursorStyle::OpenHand,
        CursorKind::IBeam => CursorStyle::IBeam,
        CursorKind::ResizeUpLeftDownRight => CursorStyle::ResizeUpLeftDownRight,
        CursorKind::ResizeUpRightDownLeft => CursorStyle::ResizeUpRightDownLeft,
    }
}
