//! Translate the editor display list. All coordinates, styles and layering
//! decisions have already been resolved by the editor.
use crate::{
    canvas::{logical, point, position, vector},
    theme::{self, color},
};
use egui::{Align2, Mesh, Painter, Rect, Shape, StrokeKind};
use logisim_editor::{
    RectF,
    scene::{Align, CanvasSink, DrawOp, Placement, Stroke, TextMetrics, TextOp},
};
use std::{cell::RefCell, sync::Arc};

pub(crate) fn logical_rect(rect: Rect) -> RectF {
    RectF::from_min_max(point(rect.min), point(rect.max))
}
fn rect(r: RectF) -> Rect {
    Rect::from_min_max(position(r.min), position(r.max))
}
fn stroke(s: Stroke) -> egui::Stroke {
    egui::Stroke::new(s.width, color(s.color))
}
fn placement(s: Stroke) -> StrokeKind {
    match s.placement {
        Placement::Inside => StrokeKind::Inside,
        Placement::Middle => StrokeKind::Middle,
        Placement::Outside => StrokeKind::Outside,
    }
}

// Measurement and emission can be separated by a badge or a baseline adjustment.
// Keep at most one layout for this pass. No atlas coordinates survive the frame.
struct MeasuredRun {
    font: logisim_editor::Font,
    color: logisim_editor::Rgba8,
    galley: Arc<egui::Galley>,
}

pub(crate) struct EguiCanvasSink<'a> {
    measured: RefCell<Option<MeasuredRun>>,
    root: &'a Painter,
    clips: RefCell<Vec<Painter>>,
}
impl<'a> EguiCanvasSink<'a> {
    pub fn new(root: &'a Painter) -> Self {
        Self {
            root,
            clips: RefCell::default(),
            measured: RefCell::default(),
        }
    }
    pub fn painter(&self) -> logisim_editor::drawing::Painter<'_> {
        let ctx = self.root.ctx();
        logisim_editor::drawing::Painter::new(
            self,
            logical_rect(self.root.clip_rect()),
            self.root.pixels_per_point(),
            theme::palette(ctx).mode,
            theme::accent(ctx),
            theme::active_palette(ctx),
        )
    }
    fn text(&self, op: &TextOp) -> egui::epaint::TextShape {
        let align = match op.align {
            Align::LeftTop => Align2::LEFT_TOP,
            Align::LeftCenter => Align2::LEFT_CENTER,
            Align::LeftBottom => Align2::LEFT_BOTTOM,
            Align::CenterTop => Align2::CENTER_TOP,
            Align::Center => Align2::CENTER_CENTER,
            Align::CenterBottom => Align2::CENTER_BOTTOM,
            Align::RightCenter => Align2::RIGHT_CENTER,
        };
        let galley = self
            .measured
            .take()
            .filter(|run| {
                run.font == op.font && run.color == op.color && run.galley.job.text == op.text
            })
            .map_or_else(|| crate::fonts::layout(self.root, op), |run| run.galley);
        let origin = align.anchor_size(position(op.anchor), galley.size()).min;
        egui::epaint::TextShape::new(origin, galley, color(op.color))
            .with_angle_and_anchor(op.rotation.radians(), align)
    }
}

fn bold(op: &TextOp) -> egui::Vec2 {
    vector(
        op.rotation
            .rotate(logisim_editor::Vec2F::new(op.bold_offset, 0.)),
    )
}

impl CanvasSink for EguiCanvasSink<'_> {
    fn measure(&self, op: &TextOp) -> TextMetrics {
        let shape = self.text(op);
        self.measured.replace(Some(MeasuredRun {
            font: op.font,
            color: op.color,
            galley: shape.galley.clone(),
        }));
        let ink = shape.visual_bounding_rect();
        TextMetrics {
            size: logical(shape.galley.size()),
            ink: logical_rect(ink.union(ink.translate(bold(op)))),
        }
    }

    fn emit(&self, op: DrawOp) {
        let mut clips = self.clips.borrow_mut();
        let p = clips.last().unwrap_or(self.root);
        match op {
            DrawOp::PushClip(clip) => {
                let child = p.with_clip_rect(rect(clip));
                clips.push(child);
            }
            DrawOp::PopClip => {
                clips.pop().expect("balanced scene clips");
            }
            DrawOp::Line { points, stroke: s } => {
                let points = points.map(position);
                if let Some(dash) = s.dash {
                    let (dashes, gaps) = dash.segments();
                    p.extend(Shape::dashed_line_with_offset(
                        &points,
                        stroke(s),
                        dashes,
                        gaps,
                        0.,
                    ));
                } else {
                    p.line_segment(points, stroke(s));
                }
            }
            DrawOp::Path {
                points,
                closed,
                stroke: s,
            } => {
                let points = points.into_iter().map(position).collect();
                p.add(if closed {
                    Shape::closed_line(points, stroke(s))
                } else {
                    Shape::line(points, stroke(s))
                });
            }
            DrawOp::Convex {
                points,
                fill,
                stroke: s,
            } => {
                p.add(Shape::convex_polygon(
                    points.into_iter().map(position).collect(),
                    color(fill),
                    stroke(s),
                ));
            }
            DrawOp::Triangles {
                points,
                indices,
                fill,
            } => {
                let mut mesh = Mesh::default();
                let fill = color(fill);
                for point in points {
                    mesh.colored_vertex(position(point), fill);
                }
                for [a, b, c] in indices {
                    mesh.add_triangle(a as u32, b as u32, c as u32);
                }
                p.add(mesh);
            }
            DrawOp::Rect {
                rect: r,
                radius,
                fill,
                stroke: s,
            } => {
                p.rect(rect(r), radius, color(fill), stroke(s), placement(s));
            }
            DrawOp::Circle {
                center,
                radius,
                fill,
                stroke: s,
            } => {
                p.circle(position(center), radius, color(fill), stroke(s));
            }
            DrawOp::Ellipse {
                center,
                radii,
                fill,
                stroke: s,
            } => {
                p.add(Shape::ellipse_filled(
                    position(center),
                    vector(radii),
                    color(fill),
                ));
                p.add(Shape::ellipse_stroke(
                    position(center),
                    vector(radii),
                    stroke(s),
                ));
            }
            DrawOp::Text(text) => {
                let mut shape = self.text(&text);
                if text.font.bold {
                    p.add(shape.clone());
                    shape.pos += bold(&text);
                }
                p.add(shape);
            }
            DrawOp::Image(image) => crate::plugins::raster::draw(p, &image),
            DrawOp::Grid(grid) => {
                let mut mesh = Mesh::default();
                let ink = color(grid.color);
                for dot in grid.centers() {
                    mesh.add_colored_rect(
                        Rect::from_center_size(position(dot), egui::Vec2::splat(1.)),
                        ink,
                    );
                }
                p.add(mesh);
            }
        }
    }
}

#[cfg(test)]
mod tests;
