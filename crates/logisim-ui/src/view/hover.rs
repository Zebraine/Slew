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
            if let Some(Target::Port(id)) = AppearanceEditor::hit(
                &m.appearance.preview(&m.editor),
                world,
                4. / input.camera.zoom,
            ) && let Some(pin) = m.editor.session.circuit.component(id)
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
                        lines.push(s.binary.clone())
                    }
                }
                state.tooltip = Some(lines.join("\n"));
            }
        }
        state
    }
}
