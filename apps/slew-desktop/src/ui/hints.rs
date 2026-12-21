use super::*;
use rune::{Align, Side};
use slew_editor::{
    appearance::{AppearanceEditor, Target},
    editor::HoverIndex,
    plugins,
};
use std::time::Duration;

#[derive(Clone)]
pub enum Hint {
    Text(String),
    Status,
    Telemetry,
    Performance,
}
impl Hint {
    pub fn attach(self, element: El, key: impl Into<String>) -> El {
        let key = key.into();
        element
            .key(key.clone())
            .hover_delays(Duration::from_millis(280), Duration::ZERO)
            .on_hover_change(move |s: &mut State, inside, _| {
                if inside {
                    s.chrome_tip = Some((key.clone(), self.clone()));
                } else if s.chrome_tip.as_ref().is_some_and(|(id, _)| id == &key) {
                    s.chrome_tip = None;
                }
            })
    }
    fn text(&self, s: &State) -> String {
        let view = &s.m.editor.simulation.view;
        match self {
            Self::Text(v) => v.clone(),
            Self::Status => format!(
                "{}\n{} {}\n{}",
                toolbar::status_hint(view),
                view.ticks,
                tr("Ticks"),
                toolbar::telemetry_hint(view)
            ),
            Self::Telemetry => toolbar::telemetry_hint(view),
            Self::Performance if s.performance_key_available() => {
                format!("{}  ·  F12", tr("Performance Overlay"))
            }
            Self::Performance => tr("Performance Overlay").into(),
        }
    }
}

pub(super) fn tooltip(s: &State, t: Theme, w: f32, h: f32) -> Option<El> {
    if s.pointer.captured() {
        return None;
    }
    let tip = col()
        .key("tip")
        .inert()
        .wheel_passes_below()
        .max_w(390_f32.min(w - 16.))
        .max_h(h - 16.)
        .padding(9.)
        .radius(6.)
        .border(1., t.card_border)
        .fill(t.card)
        .shadow(5., 14., t.shadow);
    let (panel, content) = if let Some((anchor, hint)) = &s.chrome_tip {
        (
            tip.anchored_fit(anchor, Side::Bottom, Align::Start, 6.),
            hint.text(s),
        )
    } else {
        let p = s.pointer.at?;
        let at = [p.x + s.slot[0], p.y + s.slot[1], 0., 0.];
        (
            tip.anchored_rect_fit(at, Side::Bottom, Align::Start, 14.),
            s.hover.tooltip.clone()?,
        )
    };
    Some(
        panel.child(
            label(t, content)
                .key("tipText")
                .max_w(372_f32.min(w - 34.))
                .wrap()
                .min_h(0.)
                .shrink(),
        ),
    )
}

// Keep the shared signal and pin descriptions. Supplement targets for which
// HoverState provides only a cursor or a value without an object name.
pub fn describe(
    m: &slew_app::WorkspaceState,
    index: &mut HoverIndex,
    input: &slew_editor::input::CanvasInput,
) -> Option<String> {
    let at = input.pointer.filter(|_| input.hovered)?;
    let world = input.world(at);
    if m.editor.session.context.appearance_mode {
        let preview = m.appearance.preview(&m.editor);
        let tolerance = 4. / input.camera.zoom;
        let handle = m.appearance.handle(&preview, world, tolerance);
        let target = handle
            .map(|v| v.0)
            .or_else(|| AppearanceEditor::hit(&preview, world, tolerance))?;
        return match target {
            Target::Anchor => Some(format!(
                "{} ({}, {})",
                tr("Anchor"),
                preview.anchor.x,
                preview.anchor.y
            )),
            Target::Port(_) => None,
            Target::Shape(id) => {
                let g = &preview.shapes.iter().find(|shape| shape.id == id)?.geometry;
                let mut title = format!("{} #{id}", tr(g.name()));
                if let Some((_, i)) = handle
                    && let Some(p) = g.handles().get(i)
                {
                    title.push_str(&format!(" · ({}, {})", p.x, p.y))
                }
                Some(title)
            }
        };
    }
    let hit = index.pick(&m.editor, world, input.tolerance());
    if hit.port.is_some() {
        return None;
    }
    if let Some(id) = hit.body {
        let c = m.editor.session.circuit.component(id)?;
        let name = if let Some(plugin) = &c.plugin {
            plugins::text(plugins::metadata(&m.libraries, c), &plugin.tool.name)
        } else if let slew_core::Kind::Subcircuit(id) = c.kind {
            &m.project().circuit(id)?.name
        } else {
            tr(c.kind.name())
        };
        return Some(format!("{name} #{id} {}", c.label).trim_end().to_owned());
    }
    hit.wire.map(|wire| format!("{} #{}", tr("Wire"), wire.id))
}
