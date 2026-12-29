//! Appearance gestures are previews until release, then join the project undo timeline.

pub mod artwork;
mod interaction;
use crate::{Editor, Snapshot, Vec2F, editor::ProjectObserver, input::EditKey};
use slew_core::{Appearance, Artwork, ArtworkFont, Geometry, Id, Paint, Point, TextAnchor};
use slew_core::{Facing, Kind};
use std::collections::BTreeMap;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Target {
    Shape(Id),
    Port(Id),
    Anchor,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Select,
    Text,
    Line,
    Curve,
    Polyline,
    Rect,
    Rounded,
    Ellipse,
    Polygon,
}
impl Tool {
    pub fn name(self) -> &'static str {
        match self {
            Self::Select => "Select",
            Self::Text => "Text",
            Self::Line => "Line",
            Self::Curve => "Curve",
            Self::Polyline => "Polyline",
            Self::Rect => "Rect",
            Self::Rounded => "Round",
            Self::Ellipse => "Ellipse",
            Self::Polygon => "Polygon",
        }
    }
}
enum Gesture {
    Move {
        start: Point,
        base: Appearance,
        before: Snapshot,
        targets: BTreeSet<Target>,
        draft: Appearance,
    },
    Handle {
        target: Target,
        index: usize,
        before: Snapshot,
        draft: Appearance,
    },
    Draw {
        start: Point,
        end: Point,
    },
    Box {
        start: Vec2F,
        end: Vec2F,
        previous: BTreeSet<Target>,
    },
}
#[derive(Clone, Copy)]
pub enum Command {
    Cut,
    Copy,
    Paste,
    Duplicate,
    Delete,
    All,
    Raise,
    Lower,
    Front,
    Back,
    AddVertex,
    RemoveVertex,
}
pub struct AppearanceEditor {
    pub selected: BTreeSet<Target>,
    pub tool: Tool,
    pub paint: Paint,
    pub font: ArtworkFont,
    pub text_anchor: TextAnchor,
    pub radius: i32,
    pub snap: bool,
    gesture: Option<Gesture>,
    pub points: Vec<Point>,
    pub vertex: Option<(Id, usize)>,
    pub clipboard: Vec<Artwork>,
    pub focus_text: bool,
    pub package_width: i32,
    pub package_pitch: i32,
    pub package_labels: bool,
    pub fit_requested: bool,
    publish_clipboard: bool,
}

impl Default for AppearanceEditor {
    fn default() -> Self {
        Self {
            selected: Default::default(),
            tool: Tool::Select,
            paint: Default::default(),
            font: Default::default(),
            text_anchor: Default::default(),
            radius: 10,
            snap: true,
            gesture: None,
            points: vec![],
            vertex: None,
            clipboard: vec![],
            focus_text: false,
            package_width: 140,
            package_pitch: 20,
            package_labels: true,
            fit_requested: false,
            publish_clipboard: false,
        }
    }
}
impl AppearanceEditor {
    pub fn current(editor: &Editor<impl ProjectObserver>) -> Appearance {
        let mut definition = editor
            .session
            .project
            .circuit(editor.session.context.active)
            .unwrap()
            .clone();
        definition.circuit = editor.session.circuit.clone();
        definition.editable_appearance()
    }
    pub fn reset_context(&mut self) {
        self.cancel();
        self.selected.clear();
        self.vertex = None;
        self.tool = Tool::Select;
    }
    pub fn cancel(&mut self) {
        self.gesture = None;
        self.points.clear();
    }
    pub fn revert(&mut self, editor: &mut Editor<impl ProjectObserver>) {
        if !editor.allow_edit() {
            return;
        }
        self.fit_requested = true;
        self.cancel();
        editor.commit_properties();
        let before = editor.snapshot();
        editor.session.circuit.appearance = None;
        editor.record(before);
        self.selected.clear();
        self.vertex = None;
    }
    fn apply(
        &mut self,
        editor: &mut Editor<impl ProjectObserver>,
        before: Snapshot,
        appearance: Appearance,
    ) {
        if !editor.allow_edit() {
            return;
        }
        if appearance == Self::current(editor) {
            return;
        }
        editor.session.circuit.appearance = Some(appearance);
        editor.record(before);
    }

    pub fn set_tool(&mut self, editor: &mut Editor<impl ProjectObserver>, tool: Tool) {
        self.cancel();
        editor.commit_properties();
        self.selected.clear();
        self.tool = tool;
    }
    pub fn select_target(&mut self, editor: &mut Editor<impl ProjectObserver>, target: Target) {
        editor.commit_properties();
        self.selected = BTreeSet::from([target]);
        self.tool = Tool::Select;
    }
    pub fn leave(&mut self, editor: &mut Editor<impl ProjectObserver>) {
        self.cancel();
        editor.commit_properties();
        editor.session.context.appearance_mode = false;
    }
    pub fn edit_properties(
        &mut self,
        editor: &mut Editor<impl ProjectObserver>,
        original: &Appearance,
        draft: Appearance,
        editing: bool,
    ) {
        if draft != *original && draft.shapes.iter().all(|s| s.geometry.valid()) {
            editor.update_appearance(draft);
        }
        if !editing {
            editor.commit_properties();
        }
    }
    pub fn normalize_package(&mut self) {
        self.package_width = (self.package_width / 10).clamp(8, 100) * 10;
        self.package_pitch = (self.package_pitch / 10).clamp(1, 10) * 10;
    }
    fn point(&self, world: Vec2F, grid: bool) -> Point {
        if grid || self.snap {
            Point::snapped(world.x, world.y)
        } else {
            Point::new(
                world.x.round().clamp(-1e6, 1e6) as i32,
                world.y.round().clamp(-1e6, 1e6) as i32,
            )
        }
    }
    fn targets(a: &Appearance) -> BTreeSet<Target> {
        a.shapes
            .iter()
            .map(|s| Target::Shape(s.id))
            .chain(a.ports.keys().map(|id| Target::Port(*id)))
            .chain([Target::Anchor])
            .collect()
    }
    pub fn hit(a: &Appearance, world: Vec2F, tolerance: f32) -> Option<Target> {
        if (artwork::vector(a.anchor) - world).length() <= tolerance + 4.0 {
            return Some(Target::Anchor);
        }
        if let Some((id, _)) = a
            .ports
            .iter()
            .find(|(_, p)| (artwork::vector(**p) - world).length() <= tolerance + 4.0)
        {
            return Some(Target::Port(*id));
        }
        a.shapes
            .iter()
            .rev()
            .find(|s| artwork::hit(s, world, tolerance))
            .map(|s| Target::Shape(s.id))
    }
    pub fn handle(&self, a: &Appearance, world: Vec2F, tolerance: f32) -> Option<(Target, usize)> {
        if self.selected.len() != 1 {
            return None;
        }
        let target = *self.selected.first()?;
        if let Target::Shape(id) = target {
            let shape = a.shapes.iter().find(|s| s.id == id)?;
            shape
                .geometry
                .handles()
                .iter()
                .position(|p| (artwork::vector(*p) - world).length() <= tolerance + 3.0)
                .map(|i| (target, i))
        } else {
            let at = match target {
                Target::Port(id) => *a.ports.get(&id)?,
                Target::Anchor => a.anchor,
                _ => return None,
            };
            ((artwork::vector(at) - world).length() <= tolerance + 4.0).then_some((target, 0))
        }
    }
    pub fn history<O: ProjectObserver>(
        &mut self,
        editor: &mut Editor<O>,
        action: fn(&mut Editor<O>),
    ) {
        self.cancel();
        action(editor);
        self.selected.clear();
    }
    pub fn has_selected_shape(&self) -> bool {
        self.selected.iter().any(|t| matches!(t, Target::Shape(_)))
    }
    pub fn command(&mut self, editor: &mut Editor<impl ProjectObserver>, command: Command) {
        if !matches!(command, Command::Copy | Command::All) && !editor.allow_edit() {
            return;
        }
        self.cancel();
        editor.commit_properties();
        let before = editor.snapshot();
        let mut a = Self::current(editor);
        let selected = self.selected.clone();
        let is_selected = |s: &Artwork| selected.contains(&Target::Shape(s.id));
        match command {
            Command::Copy | Command::Cut => {
                self.publish_clipboard = true;
                self.clipboard = a
                    .shapes
                    .iter()
                    .filter(|s| is_selected(s))
                    .cloned()
                    .collect();
                if matches!(command, Command::Copy) {
                    return;
                }
                a.shapes.retain(|s| !is_selected(s));
                self.selected.retain(|t| !matches!(t, Target::Shape(_)));
            }
            Command::Paste | Command::Duplicate => {
                let shapes = if matches!(command, Command::Duplicate) {
                    a.shapes
                        .iter()
                        .filter(|s| is_selected(s))
                        .cloned()
                        .collect()
                } else {
                    self.clipboard.clone()
                };
                self.selected.clear();
                for mut shape in shapes {
                    shape.geometry.translate(Point::new(10, 10));
                    if let Some(id) = a.add(shape.geometry, shape.paint) {
                        self.selected.insert(Target::Shape(id));
                    }
                }
            }
            Command::Delete => {
                a.shapes.retain(|s| !is_selected(s));
                self.selected.retain(|t| !matches!(t, Target::Shape(_)));
            }
            Command::All => {
                self.selected = Self::targets(&a);
                return;
            }
            Command::Raise => {
                for i in (0..a.shapes.len().saturating_sub(1)).rev() {
                    if is_selected(&a.shapes[i]) && !is_selected(&a.shapes[i + 1]) {
                        a.shapes.swap(i, i + 1);
                    }
                }
            }
            Command::Lower => {
                for i in 1..a.shapes.len() {
                    if is_selected(&a.shapes[i]) && !is_selected(&a.shapes[i - 1]) {
                        a.shapes.swap(i, i - 1);
                    }
                }
            }
            Command::Front | Command::Back => {
                a.shapes
                    .sort_by_key(|s| is_selected(s) ^ matches!(command, Command::Back));
            }
            Command::AddVertex | Command::RemoveVertex => {
                if let Some((id, index)) = self.vertex
                    && let Some(shape) = a.shapes.iter_mut().find(|s| s.id == id)
                    && let Geometry::Poly { points, closed } = &mut shape.geometry
                    && index < points.len()
                {
                    if matches!(command, Command::AddVertex) && points.len() < 256 {
                        let next = points[(index + 1) % points.len()];
                        let at = points[index];
                        points.insert(
                            index + 1,
                            Point::new((at.x + next.x) / 2, (at.y + next.y) / 2),
                        );
                        self.vertex = Some((id, index + 1));
                    } else if points.len() > if *closed { 3 } else { 2 } {
                        points.remove(index);
                        self.vertex = None;
                    }
                }
            }
        }
        self.apply(editor, before, a);
    }

    pub fn take_clipboard(&mut self) -> Option<&'static str> {
        std::mem::take(&mut self.publish_clipboard)
            .then_some("Slew appearance (paste in the same window)")
    }
    pub fn can_edit_vertex(&self, editor: &Editor<impl ProjectObserver>, remove: bool) -> bool {
        let Some((id, index)) = self.vertex else {
            return false;
        };
        let current = Self::current(editor);
        let Some(Geometry::Poly { points, closed }) = current
            .shapes
            .iter()
            .find(|s| s.id == id)
            .map(|s| &s.geometry)
        else {
            return false;
        };
        let minimum = if *closed { 3 } else { 2 };
        index < points.len()
            && if remove {
                points.len() > minimum
            } else {
                points.len() < 256
            }
    }
    fn insert(&mut self, editor: &mut Editor<impl ProjectObserver>, geometry: Geometry) {
        editor.commit_properties();
        let before = editor.snapshot();
        let mut a = Self::current(editor);
        let mut paint = self.paint.clone();
        if matches!(geometry, Geometry::Text { .. }) {
            paint.stroke = None;
            paint.fill = Some(self.paint.fill.unwrap_or([0; 3]));
        }
        if let Some(id) = a.add(geometry, paint) {
            self.selected = BTreeSet::from([Target::Shape(id)]);
            self.apply(editor, before, a);
        } else {
            editor.project_error =
                Some("The shape is empty, invalid, or exceeds the appearance limit.".into());
        }
    }
    fn finish_points(&mut self, editor: &mut Editor<impl ProjectObserver>) {
        let mut points = std::mem::take(&mut self.points);
        points.dedup();
        let closed = self.tool == Tool::Polygon;
        if closed && points.len() > 1 && points.first() == points.last() {
            points.pop();
        }
        if points.len() >= if closed { 3 } else { 2 } {
            self.insert(editor, Geometry::Poly { points, closed });
        }
    }
    fn draw_geometry(&self, start: Point, end: Point) -> Option<Geometry> {
        Some(match self.tool {
            Tool::Line => Geometry::Poly {
                points: vec![start, end],
                closed: false,
            },
            Tool::Rect | Tool::Rounded => Geometry::Rect {
                a: start,
                b: end,
                radius: if self.tool == Tool::Rounded {
                    self.radius
                } else {
                    0
                },
            },
            Tool::Ellipse => Geometry::Ellipse { a: start, b: end },
            _ => return None,
        })
    }

    pub fn edit_keys(
        &mut self,
        editor: &mut Editor<impl ProjectObserver>,
        mut consume: impl FnMut(EditKey) -> bool,
    ) {
        if consume(EditKey::Delete) {
            self.command(editor, Command::Delete);
        }
        if consume(EditKey::Escape) {
            self.cancel();
            self.selected.clear();
            self.tool = Tool::Select;
        }
        if consume(EditKey::Enter) && matches!(self.tool, Tool::Polyline | Tool::Polygon) {
            self.finish_points(editor);
        }
        if consume(EditKey::Backspace) {
            self.points.pop();
        }
        let mut delta = Point::ZERO;
        for (key, p) in [
            (EditKey::Left, Point::new(-1, 0)),
            (EditKey::Right, Point::new(1, 0)),
            (EditKey::Up, Point::new(0, -1)),
            (EditKey::Down, Point::new(0, 1)),
        ] {
            if consume(key) {
                delta = delta + p;
            }
        }
        if delta != Point::ZERO && !self.selected.is_empty() {
            let step = if self.snap || self.selected.iter().any(|t| !matches!(t, Target::Shape(_)))
            {
                10
            } else {
                1
            };
            let delta = Point::new(delta.x * step, delta.y * step);
            editor.commit_properties();
            let before = editor.snapshot();
            let mut a = Self::current(editor);
            Self::translate(&mut a, &self.selected, delta);
            self.apply(editor, before, a);
        }
    }
    fn translate(a: &mut Appearance, targets: &BTreeSet<Target>, delta: Point) {
        for target in targets {
            match target {
                Target::Shape(id) => {
                    if let Some(s) = a.shapes.iter_mut().find(|s| s.id == *id) {
                        s.geometry.translate(delta);
                    }
                }
                Target::Port(id) => {
                    if let Some(at) = a.ports.get_mut(id) {
                        *at = *at + delta;
                    }
                }
                Target::Anchor => a.anchor = a.anchor + delta,
            }
        }
    }

    pub fn generate_package(&mut self, editor: &mut Editor<impl ProjectObserver>) {
        if !editor.allow_edit() {
            return;
        }
        self.fit_requested = true;
        self.cancel();
        editor.commit_properties();
        let before = editor.snapshot();
        let width = self.package_width.max(80);
        let pitch = self.package_pitch.max(10);
        let mut inputs: Vec<_> = editor
            .session
            .circuit
            .components
            .iter()
            .filter(|p| p.kind == Kind::Pin && !p.output)
            .collect();
        let mut outputs: Vec<_> = editor
            .session
            .circuit
            .components
            .iter()
            .filter(|p| p.kind == Kind::Pin && p.output)
            .collect();
        inputs.sort_by_key(|p| (p.position.y, p.position.x, p.id));
        outputs.sort_by_key(|p| (p.position.y, p.position.x, p.id));
        let height = 40 + (inputs.len().max(outputs.len()).max(1) as i32) * pitch;
        let mut a = Appearance {
            shapes: vec![],
            ports: BTreeMap::new(),
            anchor: Point::ZERO,
            facing: Facing::East,
        };
        a.add(
            Geometry::Rect {
                a: Point::ZERO,
                b: Point::new(width, height),
                radius: 8,
            },
            Paint {
                stroke: Some([51, 65, 85]),
                fill: Some([241, 245, 251]),
                width: 2,
            },
        );
        let text_paint = Paint {
            stroke: None,
            fill: Some([51, 65, 85]),
            width: 1,
        };
        let title = editor
            .session
            .project
            .circuit(editor.session.context.active)
            .unwrap()
            .name
            .clone();
        a.add(
            Geometry::Text {
                at: Point::new(width / 2, 20),
                text: title,
                font: ArtworkFont {
                    bold: true,
                    ..Default::default()
                },
                anchor: TextAnchor::Middle,
            },
            text_paint.clone(),
        );
        for (right, pins) in [(false, inputs), (true, outputs)] {
            for (index, pin) in pins.into_iter().enumerate() {
                let at = Point::new(if right { width } else { 0 }, 40 + index as i32 * pitch);
                a.ports.insert(pin.id, at);
                if self.package_labels {
                    let label = if pin.label.is_empty() {
                        format!("{}{}", if right { "OUT" } else { "IN" }, index + 1)
                    } else {
                        pin.label.clone()
                    };
                    a.add(
                        Geometry::Text {
                            at: Point::new(if right { width - 8 } else { 8 }, at.y + 4),
                            text: label,
                            font: ArtworkFont {
                                size: 10,
                                ..Default::default()
                            },
                            anchor: if right {
                                TextAnchor::End
                            } else {
                                TextAnchor::Start
                            },
                        },
                        text_paint.clone(),
                    );
                }
            }
        }
        editor.session.circuit.appearance = Some(a);
        editor.record(before);
        self.selected.clear();
        self.tool = Tool::Select;
    }
}

#[cfg(test)]
mod tests;
