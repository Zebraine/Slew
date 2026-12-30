use slew_editor::drawing::CanvasCursor;
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum CursorKind {
    #[default]
    Default,
    Crosshair,
    PointingHand,
    Grab,
    OpenHand,
    IBeam,
    ResizeUpLeftDownRight,
    ResizeUpRightDownLeft,
}
impl From<CanvasCursor> for CursorKind {
    fn from(c: CanvasCursor) -> Self {
        match c {
            CanvasCursor::Crosshair => Self::Crosshair,
            CanvasCursor::PointingHand => Self::PointingHand,
            CanvasCursor::Grab => Self::OpenHand,
            CanvasCursor::ResizeNwse => Self::ResizeUpLeftDownRight,
            CanvasCursor::ResizeNesw => Self::ResizeUpRightDownLeft,
        }
    }
}
use crate::WorkspaceState;
use slew_core::{Geometry, Id, Point};
use slew_editor::{
    appearance::{AppearanceEditor, Target},
    drawing::{HoverFeedback, feedback},
    editor::{HoverHit, HoverIndex},
    i18n::tr,
    input::CanvasInput,
    tf,
};

#[derive(Default, PartialEq, Eq)]
pub struct HoverState {
    pub tooltip: Option<String>,
    pub cursor: Option<CursorKind>,
    hit: HoverHit,
    port: Option<Id>,
    hand: bool,
    overlay: HoverFeedback,
    wire: Option<(Point, Point, bool)>,
    artwork: Option<Geometry>,
}

impl HoverState {
    pub fn at<const ART: bool>(
        m: &WorkspaceState,
        index: &mut HoverIndex,
        input: &CanvasInput,
    ) -> Self {
        let mut state = Self::default();
        let Some(at) = input.pointer.filter(|_| input.hovered) else {
            return state;
        };
        let world = input.world(at);
        state.hand = input.panning;
        if ART {
            state.artwork = m.appearance.drawing(Some(world));
            use CursorKind::*;
            use slew_editor::appearance::Tool;
            let preview = m.appearance.preview(&m.editor);
            let tolerance = 4. / input.camera.zoom;
            let hit = AppearanceEditor::hit(&preview, world, tolerance);
            state.cursor = match m.appearance.tool {
                Tool::Text => Some(IBeam),
                Tool::Select => match m.appearance.handle(&preview, world, tolerance) {
                    Some((Target::Shape(id), idx)) => {
                        let shape = preview
                            .shapes
                            .iter()
                            .find(|s| s.id == id)
                            .expect("handle belongs to preview");
                        Some(match shape.geometry {
                            Geometry::Poly { .. } | Geometry::Curve { .. } => PointingHand,
                            _ if idx % 2 == 0 => ResizeUpLeftDownRight,
                            _ => ResizeUpRightDownLeft,
                        })
                    }
                    _ => match hit {
                        Some(Target::Port(_) | Target::Anchor) => Some(OpenHand),
                        Some(Target::Shape(_)) => Some(PointingHand),
                        _ => None,
                    },
                },
                _ => Some(Crosshair),
            };
            if let Some(Target::Port(id)) = hit
                && let Some(pin) = m.editor.session.circuit.component(id)
            {
                state.port = Some(id);
                state.tooltip = Some(tf!(
                    "{} · {} · {} bit(s) · Pin ({}, {})",
                    pin.label,
                    tr(if pin.output { "Output" } else { "Input" }),
                    pin.bits,
                    pin.position.x,
                    pin.position.y
                ));
            }
        } else {
            state.hit = index.pick(&m.editor, world, input.tolerance());
            state.overlay = feedback(&m.editor, input, state.hit);
            state.cursor = state.overlay.cursor.map(Into::into);
            state.wire = m.editor.preview_wire(input);
            if let Some(hover) = m.editor.hover_value(state.hit, &m.libraries) {
                let mut lines = hover.label.into_iter().collect::<Vec<_>>();
                if let Some(s) = hover.signal {
                    lines.push(format!("{} · {}", s.text, tf!("{} bit", s.binary.len())));
                    if s.binary != s.text {
                        lines.push(format!("0b{}", s.binary))
                    }
                }
                state.tooltip = Some(lines.join("\n"));
            }
        }
        state
    }
}

impl HoverState {
    pub fn cursor_for(
        &self,
        input: &CanvasInput,
        captured: bool,
        painted: Option<CanvasCursor>,
    ) -> Option<CursorKind> {
        if input.panning && captured {
            Some(CursorKind::Grab)
        } else if input.panning && input.hovered {
            Some(CursorKind::OpenHand)
        } else {
            self.cursor.or_else(|| painted.map(Into::into))
        }
    }
}
