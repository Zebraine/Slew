//! Pointer transitions and preview geometry for custom packages.
use super::{AppearanceEditor, Gesture, Target, Tool, artwork};
use crate::{Editor, RectF, Vec2F, editor::ProjectObserver, input::CanvasInput};
use logisim_core::{Appearance, Geometry};
use std::collections::BTreeSet;

impl AppearanceEditor {
    pub fn interact(&mut self, editor: &mut Editor<impl ProjectObserver>, canvas: &CanvasInput) {
        let a = Self::current(editor);
        let targets = Self::targets(&a);
        self.selected.retain(|t| targets.contains(t));
        let world = canvas.pointer.map(|p| canvas.world(p));

        if canvas.panning {
            self.gesture = None;
            return;
        }
        if canvas.blocked {
            return;
        }
        if let Some(origin) = canvas.drag_origin {
            editor.commit_properties();
            self.start_drag(editor, canvas, a, canvas.world(origin));
        }
        if canvas.dragging
            && let Some(world) = world
            && let Some(gesture) = self.gesture.take()
        {
            self.update_drag(gesture, world);
        }
        if canvas.drag_stopped
            && let Some(gesture) = self.gesture.take()
        {
            self.finish_drag(editor, gesture);
        }
        if canvas.clicked
            && let Some(world) = world
        {
            self.click(editor, canvas, world);
        }
    }
    fn start_drag(
        &mut self,
        editor: &Editor<impl ProjectObserver>,
        canvas: &CanvasInput,
        a: Appearance,
        at: Vec2F,
    ) {
        let tolerance = 6.0 / canvas.camera.zoom;
        if self.tool == Tool::Select {
            if let Some((target, index)) = self.handle(&a, at, tolerance) {
                if let Target::Shape(id) = target {
                    self.vertex = Some((id, index));
                }
                self.gesture = Some(Gesture::Handle {
                    target,
                    index,
                    before: editor.snapshot(),
                    draft: a,
                });
            } else if let Some(target) = Self::hit(&a, at, tolerance) {
                if !self.selected.contains(&target) {
                    if !canvas.modifiers.shift {
                        self.selected.clear();
                    }
                    self.selected.insert(target);
                }
                let grid = self.selected.iter().any(|t| !matches!(t, Target::Shape(_)));
                self.gesture = Some(Gesture::Move {
                    start: self.point(at, grid),
                    base: a.clone(),
                    before: editor.snapshot(),
                    targets: self.selected.clone(),
                    draft: a,
                });
            } else {
                self.gesture = Some(Gesture::Box {
                    start: at,
                    end: at,
                    previous: if canvas.modifiers.shift {
                        self.selected.clone()
                    } else {
                        BTreeSet::new()
                    },
                });
            }
        } else if matches!(
            self.tool,
            Tool::Rect | Tool::Rounded | Tool::Ellipse | Tool::Line | Tool::Curve
        ) {
            self.gesture = Some(Gesture::Draw {
                start: self.point(at, false),
                end: self.point(at, false),
            });
        }
    }
    fn update_drag(&mut self, mut gesture: Gesture, world: Vec2F) {
        match &mut gesture {
            Gesture::Move {
                start,
                base,
                targets,
                draft,
                ..
            } => {
                let grid = targets.iter().any(|t| !matches!(t, Target::Shape(_)));
                let delta = self.point(world, grid) - *start;
                *draft = base.clone();
                Self::translate(draft, targets, delta);
            }
            Gesture::Handle {
                target,
                index,
                draft,
                ..
            } => {
                let at = self.point(world, !matches!(target, Target::Shape(_)));
                match target {
                    Target::Shape(id) => {
                        if let Some(s) = draft.shapes.iter_mut().find(|s| s.id == *id) {
                            s.geometry.set_handle(*index, at);
                        }
                    }
                    Target::Port(id) => {
                        draft.ports.insert(*id, at);
                    }
                    Target::Anchor => draft.anchor = at,
                }
            }
            Gesture::Draw { end, .. } => *end = self.point(world, false),
            Gesture::Box { end, .. } => *end = world,
        }
        self.gesture = Some(gesture);
    }
    fn finish_drag(&mut self, editor: &mut Editor<impl ProjectObserver>, gesture: Gesture) {
        match gesture {
            Gesture::Move { before, draft, .. } | Gesture::Handle { before, draft, .. } => {
                if draft.shapes.iter().all(|s| s.geometry.valid()) {
                    self.apply(editor, before, draft);
                }
            }
            Gesture::Draw { start, end } if start != end => {
                if self.tool == Tool::Curve {
                    self.points = vec![start, end];
                } else if let Some(g) = self.draw_geometry(start, end) {
                    self.insert(editor, g);
                }
            }
            Gesture::Box {
                start,
                end,
                previous,
            } => {
                self.selected = previous;
                let rect = RectF::from_points(start.to_point(), end.to_point());
                let a = Self::current(editor);
                for s in &a.shapes {
                    let (a, b) = s.geometry.bounds();
                    if rect.contains_rect(RectF::from_points(
                        artwork::vector(a).to_point(),
                        artwork::vector(b).to_point(),
                    )) {
                        self.selected.insert(Target::Shape(s.id));
                    }
                }
                for (id, at) in &a.ports {
                    if rect.contains(artwork::vector(*at).to_point()) {
                        self.selected.insert(Target::Port(*id));
                    }
                }
                if rect.contains(artwork::vector(a.anchor).to_point()) {
                    self.selected.insert(Target::Anchor);
                }
            }
            _ => {}
        }
    }
    fn click(
        &mut self,
        editor: &mut Editor<impl ProjectObserver>,
        canvas: &CanvasInput,
        world: Vec2F,
    ) {
        editor.commit_properties();
        let at = self.point(world, false);
        match self.tool {
            Tool::Select => {
                let a = Self::current(editor);
                let tolerance = 6.0 / canvas.camera.zoom;
                if let Some((Target::Shape(id), index)) = self.handle(&a, world, tolerance) {
                    self.vertex = Some((id, index));
                } else {
                    self.vertex = None;
                    let hit = Self::hit(&a, world, tolerance);
                    if !canvas.modifiers.shift {
                        self.selected.clear();
                    }
                    if let Some(target) = hit
                        && !self.selected.insert(target)
                    {
                        self.selected.remove(&target);
                    }
                }
            }
            Tool::Text => {
                self.insert(
                    editor,
                    Geometry::Text {
                        at,
                        text: "Text".into(),
                        font: self.font.clone(),
                        anchor: self.text_anchor,
                    },
                );
                self.tool = Tool::Select;
                self.focus_text = true;
            }
            Tool::Polyline | Tool::Polygon => {
                if self.points.last() != Some(&at) {
                    self.points.push(at);
                }
                if canvas.double_clicked {
                    self.finish_points(editor);
                }
            }
            Tool::Curve if self.points.len() == 2 => {
                let a = self.points[0];
                let b = self.points[1];
                self.points.clear();
                self.insert(editor, Geometry::Curve { a, control: at, b });
            }
            _ => {}
        }
    }
    pub fn marquee(&self) -> Option<(Vec2F, Vec2F)> {
        if let Some(Gesture::Box { start, end, .. }) = &self.gesture {
            Some((*start, *end))
        } else {
            None
        }
    }
    pub fn preview(&self, editor: &Editor<impl ProjectObserver>) -> Appearance {
        match &self.gesture {
            Some(Gesture::Move { draft, .. } | Gesture::Handle { draft, .. }) => draft.clone(),
            _ => Self::current(editor),
        }
    }
    pub fn drawing(&self, world: Option<Vec2F>) -> Option<Geometry> {
        match &self.gesture {
            Some(Gesture::Draw { start, end }) => self.draw_geometry(*start, *end),
            _ => None,
        }
        .or_else(|| {
            let at = self.point(world?, false);
            if self.tool == Tool::Curve && self.points.len() == 2 {
                Some(Geometry::Curve {
                    a: self.points[0],
                    control: at,
                    b: self.points[1],
                })
            } else if !self.points.is_empty() {
                let mut points = self.points.clone();
                points.push(at);
                Some(Geometry::Poly {
                    points,
                    closed: self.tool == Tool::Polygon,
                })
            } else {
                None
            }
        })
    }
}
