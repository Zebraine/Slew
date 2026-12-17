use crate::CanvasModel;
use logisim_core::{Geometry, Id, Point};
use logisim_editor::{
    appearance::{AppearanceEditor, Target},
    drawing::{HoverFeedback, feedback},
    editor::{HoverHit, HoverIndex},
    i18n::tr,
    input::CanvasInput,
    tf,
};

#[derive(Default, PartialEq, Eq)]
pub(super) struct Hover {
    pub tooltip: Option<String>,
    pub cursor: Option<gpui::CursorStyle>,
    hit: HoverHit,
    port: Option<Id>,
    hand: bool,
    overlay: HoverFeedback,
    wire: Option<(Point, Point, bool)>,
    artwork: Option<Geometry>,
}

impl Hover {
    pub fn at<const ART: bool>(
        m: &CanvasModel,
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
            use gpui::CursorStyle::*;
            use logisim_editor::appearance::Tool;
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
