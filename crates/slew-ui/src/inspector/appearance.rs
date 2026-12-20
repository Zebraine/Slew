use super::*;
use slew_core::{Appearance, Geometry, Paint, Point, TextAnchor};
use slew_editor::appearance::{AppearanceEditor, Command as Art, Target, Tool as Draw};

impl Form {
    pub(super) fn point(&mut self, p: &mut Point, grid: bool) {
        self.rows.push(Row::Coordinates);
        let old = *p;
        for (k, v) in [("X", &mut p.x), ("Y", &mut p.y)] {
            self.number(
                k,
                v,
                -1_000_000..=1_000_000,
                false,
                if grid { 10 } else { 1 },
            );
        }
        if grid && *p != old {
            *p = Point::snapped(p.x as f32, p.y as f32)
        }
    }
    fn paint(&mut self, p: &mut Paint, text: bool) {
        if !text {
            self.rows.push(Row::Paint(true));
            let mut on = p.stroke.is_some();
            self.toggle("Outline", &mut on);
            if on {
                self.color("Outline", p.stroke.get_or_insert([0; 3]));
                self.num("Width ", &mut p.width, 1..=64);
            } else {
                p.stroke = None
            }
        }
        let k = if text { "Text color" } else { "Fill" };
        self.rows.push(Row::Paint(false));
        let mut on = p.fill.is_some();
        self.toggle(k, &mut on);
        if on {
            self.color(k, p.fill.get_or_insert([235, 242, 255]))
        } else {
            p.fill = None
        }
    }
    fn art_font(&mut self, f: &mut ArtworkFont, a: &mut TextAnchor) {
        self.font(f, 96);
        self.choice(
            tr("Horizontal"),
            a,
            [TextAnchor::Start, TextAnchor::Middle, TextAnchor::End],
            |v| {
                tr(match v {
                    TextAnchor::Start => "Left",
                    TextAnchor::Middle => "Center",
                    TextAnchor::End => "Right",
                })
                .into()
            },
        )
    }
    fn art_fields(
        &mut self,
        art: &mut AppearanceEditor,
        e: &slew_editor::Editor,
        a: &mut Appearance,
    ) {
        let target = art
            .selected
            .first()
            .copied()
            .filter(|_| art.selected.len() == 1);
        if art.tool != Draw::Select {
            self.header(tr("Drawing style"));
            self.paint(&mut art.paint, art.tool == Draw::Text);
            if art.tool == Draw::Text {
                self.art_font(&mut art.font, &mut art.text_anchor)
            }
            if art.tool == Draw::Rounded {
                self.num("Corner radius ", &mut art.radius, 1..=10000);
            }
            self.note(tr(match art.tool {
                Draw::Polyline | Draw::Polygon => {
                    "Click vertices. Double-click or Enter to finish. Escape cancels."
                }
                Draw::Curve => "Drag the two endpoints, then click the control point.",
                Draw::Text => "Click to add text, then edit its content here.",
                _ => "Drag to draw. Shift-click adds to a selection.",
            }));
        } else {
            match target {
                Some(Target::Shape(id)) => {
                    if let Some(s) = a.shapes.iter_mut().find(|s| s.id == id) {
                        self.header(tr(s.geometry.name()));
                        self.paint(&mut s.paint, matches!(s.geometry, Geometry::Text { .. }));
                        match &mut s.geometry {
                            Geometry::Text {
                                at,
                                text,
                                font,
                                anchor,
                            } => {
                                self.text("Text", text, 4096, false);
                                self.art_font(font, anchor);
                                self.point(at, false)
                            }
                            Geometry::Rect { a, b, .. } | Geometry::Ellipse { a, b } => {
                                self.note(tr("First corner"));
                                self.point(a, false);
                                self.note(tr("Opposite corner"));
                                self.point(b, false);
                                if let Geometry::Rect { radius, .. } = &mut s.geometry {
                                    self.num("Corner radius ", radius, 0..=10000);
                                }
                            }
                            Geometry::Curve { a, control, b } => {
                                for (k, p) in [("Start", a), ("Control", control), ("End", b)] {
                                    self.note(tr(k));
                                    self.point(p, false)
                                }
                            }
                            Geometry::Poly { points, closed } => {
                                if points.len() >= 3 {
                                    self.toggle("Closed polygon", closed);
                                }
                                for (i, p) in points.iter_mut().enumerate() {
                                    self.button(
                                        tf!("Vertex {}", i + 1),
                                        Action::Vertex(id, i),
                                        true,
                                    );
                                    self.point(p, false)
                                }
                            }
                        }
                    }
                }
                Some(Target::Port(id)) => {
                    if let Some(pin) = e.session.circuit.component(id) {
                        self.header(pin_label(pin));
                        self.note(tf!(
                            "{} · {} bit(s)",
                            tr(if pin.output { "Output" } else { "Input" }),
                            pin.bits
                        ));
                        self.note(tf!(
                            "Internal Pin: ({}, {})",
                            pin.position.x,
                            pin.position.y
                        ));
                        if let Some(p) = a.ports.get_mut(&id) {
                            self.point(p, true)
                        }
                        self.note(tr("Move this port to arrange the package. Edit or remove its Pin in the circuit layout."));
                    }
                }
                Some(Target::Anchor) => {
                    self.header(tr("Anchor"));
                    self.point(&mut a.anchor, true);
                    self.facing("Facing", &mut a.facing);
                    self.note(tr(
                        "The anchor sets the placement origin and the artwork's original facing.",
                    ))
                }
                None => {
                    self.note(tf!(
                        "{} shape(s) · {} port(s)",
                        a.shapes.len(),
                        a.ports.len()
                    ));
                    self.note(tr("Select, drag or use arrow keys to move. Drag shape handles to reshape. Ports and anchor stay on the circuit grid."))
                }
            }
        }
        if art.has_selected_shape() {
            self.rows.push(Row::Order);
            self.button(
                tr(Command::AppearanceDuplicate.label()),
                Action::Command(Command::AppearanceDuplicate),
                true,
            );
            self.button(tr("Delete"), Action::Delete, true);
            for (k, cmd, remove) in [
                ("Add vertex", Art::AddVertex, false),
                ("Remove vertex", Art::RemoveVertex, true),
            ] {
                if art.can_edit_vertex(e, remove) {
                    self.button(tr(k), Action::Artwork(cmd), true)
                }
            }
        }
        self.header(tr("Package design"));
        self.number(
            tr("Body width "),
            &mut art.package_width,
            80..=1000,
            false,
            10,
        );
        self.number(
            tr("Port spacing "),
            &mut art.package_pitch,
            10..=100,
            false,
            10,
        );
        art.normalize_package();
        self.toggle("Include pin names", &mut art.package_labels);
        self.button(tr("Generate package"), Action::Generate, true);
        self.rows.push(Row::Ports);
        for pin in e
            .session
            .circuit
            .components
            .iter()
            .filter(|c| c.kind == Kind::Pin)
        {
            self.button(
                format!(
                    "{} {} [{}]",
                    tr(if pin.output { "Output" } else { "Input" }),
                    pin_label(pin),
                    pin.bits
                ),
                Action::Target(Target::Port(pin.id)),
                true,
            )
        }
        self.button(tr("Anchor"), Action::Target(Target::Anchor), true);
        self.button(
            tr("Revert to default appearance"),
            Action::Revert,
            e.session.circuit.appearance.is_some(),
        );
    }
    pub(super) fn artwork(&mut self, m: &CanvasModel) {
        // Copy presentation options only. Never cancel or advance a drawing gesture on render.
        let src = &m.appearance;
        let mut art = AppearanceEditor::default();
        art.selected.clone_from(&src.selected);
        art.tool = src.tool;
        art.paint.clone_from(&src.paint);
        art.font.clone_from(&src.font);
        art.text_anchor = src.text_anchor;
        art.radius = src.radius;
        art.vertex = src.vertex;
        art.package_width = src.package_width;
        art.package_pitch = src.package_pitch;
        art.package_labels = src.package_labels;
        self.art_fields(
            &mut art,
            &m.editor,
            &mut AppearanceEditor::current(&m.editor),
        );
    }
    pub(super) fn edit_artwork(&mut self, m: &mut CanvasModel, editing: bool) {
        let m = &mut m.state;
        let original = AppearanceEditor::current(&m.editor);
        let mut a = original.clone();
        self.art_fields(&mut m.appearance, &m.editor, &mut a);
        m.appearance
            .edit_properties(&mut m.editor, &original, a, editing);
    }
}
fn pin_label(pin: &Component) -> String {
    if pin.label.is_empty() {
        tf!("Pin ({}, {})", pin.position.x, pin.position.y)
    } else {
        pin.label.clone()
    }
}
