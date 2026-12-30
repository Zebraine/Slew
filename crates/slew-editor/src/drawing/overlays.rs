use super::*;
use crate::{
    Editor,
    appearance::{AppearanceEditor, Target},
    editor::{HoverHit, HoverIndex, ProjectObserver, Tool},
    input::CanvasInput,
};
use slew_core::{Appearance, Artwork};

pub fn background(p: &Painter, canvas: &Viewport, grid: bool, origin_marker: bool) {
    let rect = canvas.rect;
    if p.policy.background == BackgroundMode::Canvas {
        p.rect_filled(rect, 0., p.palette.canvas);
    }
    if grid {
        let mut spacing = 10. * canvas.camera.zoom;
        // Thin the grid at low zoom, keeping work bounded by viewport size.
        while spacing > 0. && spacing < 7. {
            spacing *= 2.;
        }
        if spacing.is_finite() && spacing >= 7. {
            let first = rect.min
                + vec2(
                    canvas.camera.offset.x.rem_euclid(spacing),
                    canvas.camera.offset.y.rem_euclid(spacing),
                );
            p.add(DrawOp::Grid(GridDots {
                viewport: rect,
                first,
                spacing,
                color: p.palette.grid,
            }));
        }
    }
    let origin = rect.min + canvas.camera.offset;
    if origin_marker && rect.shrink(12.).contains(origin) {
        let stroke = Stroke::new(1., p.palette.faint);
        for delta in [vec2(3., 0.), vec2(0., 3.)] {
            p.line_segment([origin - delta, origin + delta], stroke);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasCursor {
    Crosshair,
    PointingHand,
    Grab,
    ResizeNwse,
    ResizeNesw,
}

pub fn overlays(
    p: &Painter,
    editor: &Editor<impl ProjectObserver>,
    input: &CanvasInput,
) -> Option<CanvasCursor> {
    overlays_indexed(p, editor, input, &mut HoverIndex::default())
}

pub fn overlays_indexed(
    p: &Painter,
    editor: &Editor<impl ProjectObserver>,
    input: &CanvasInput,
    index: &mut HoverIndex,
) -> Option<CanvasCursor> {
    let canvas = Viewport {
        camera: input.camera,
        rect: input.rect,
    };
    let accent = p.accent.base;
    if p.policy.include_selection
        && let Some(c) = editor.selected_annotation()
        && p.policy.base_visibility.shows(c.kind)
    {
        let r = frame::rect(&canvas, c);
        let corners = [
            r.left_top(),
            r.right_top(),
            r.left_bottom(),
            r.right_bottom(),
        ];
        let endpoints = [
            canvas.screen(c.position),
            canvas.screen(c.callout.head(c.position)),
        ];
        let handles = if c.kind == Kind::Callout {
            &endpoints[..]
        } else {
            &corners[..]
        };
        for &at in handles {
            p.rect(
                RectF::from_center_size(at, Vec2F::splat(8.)),
                1.,
                p.palette.surface,
                Stroke::new(1.5, accent),
                Placement::Inside,
            );
        }
    }
    if let Some((start, current)) = editor.marquee() {
        let rect = RectF::from_points(
            canvas.screen_vec(start.to_vec()),
            canvas.screen_vec(current.to_vec()),
        );
        p.rect_filled(rect, 0., accent.opacity(0.08));
        p.rect_stroke(rect, 0., Stroke::new(1., accent), Placement::Inside);
    }
    if let Some((a, b, horizontal)) = editor.preview_wire(input) {
        for pair in Circuit::route(a, b, horizontal).windows(2) {
            p.line_segment(
                [canvas.screen(pair[0]), canvas.screen(pair[1])],
                Stroke::new(2., accent),
            );
        }
    }
    if !input.hovered || input.panning || input.blocked {
        return None;
    }
    let world = input.world(input.pointer?);
    let hit = index.pick(editor, world, input.tolerance());
    let hover = feedback(editor, input, hit);
    if let Some(position) = hover.ghost {
        let ghost = editor.placement_at(position);
        component(p, &canvas, &ghost, false, true, None, None);
    }
    if let Some(port) = hover.connection {
        p.circle_stroke(canvas.screen(port), 6., Stroke::new(1.5, accent));
    }
    hover.cursor
}

#[derive(Default, PartialEq, Eq)]
pub struct HoverFeedback {
    pub cursor: Option<CanvasCursor>,
    pub ghost: Option<Point>,
    pub connection: Option<Point>,
}

/// The same observable state drives pointer invalidation and painting.
pub fn feedback<O: ProjectObserver>(
    editor: &Editor<O>,
    input: &CanvasInput,
    hit: HoverHit,
) -> HoverFeedback {
    let mut result = HoverFeedback::default();
    let Some(pointer) = input
        .pointer
        .filter(|_| input.hovered && !input.panning && !input.blocked)
    else {
        return result;
    };
    let world = input.world(pointer);
    let grid = Point::snapped(world.x, world.y);
    let port = hit.port.map(|(p, _, _)| p);
    let over = hit.body.is_some() || hit.wire.is_some();
    match editor.tool {
        Tool::Place(kind) => {
            result.ghost = Some(if matches!(kind, Kind::Frame | Kind::Callout) {
                grid
            } else {
                port.unwrap_or(grid)
            });
            result.cursor = Some(CanvasCursor::Crosshair);
        }
        Tool::Poke => result.cursor = over.then_some(CanvasCursor::PointingHand),
        Tool::Select
            if let Some((_, handle)) =
                editor.annotation_handle(hit.body, world, input.tolerance()) =>
        {
            result.cursor = Some(handle.cursor());
        }
        Tool::Select if input.modifiers.ctrl && over => result.cursor = Some(CanvasCursor::Grab),
        _ => {
            result.connection =
                port.or_else(|| hit.wire.map(|w| Editor::<O>::wire_anchor(w, grid)));
            result.cursor = (result.connection.is_some() || editor.tool == Tool::Wire)
                .then_some(CanvasCursor::Crosshair);
        }
    }
    result
}

pub fn appearance(
    painter: &Painter,
    canvas: &Viewport,
    editor: &Editor<impl ProjectObserver>,
    editor_ui: &AppearanceEditor,
    preview: &Appearance,
    world: Option<Vec2F>,
) {
    appearance_ink(
        painter,
        canvas,
        &editor.session.circuit,
        editor.display,
        editor_ui,
        preview,
    );
    let accent = painter.accent.base;
    if let Some((start, end)) = editor_ui.marquee() {
        painter.rect_stroke(
            RectF::from_points(canvas.screen_vec(start), canvas.screen_vec(end)),
            0.0,
            Stroke::new(1.0, accent),
            Placement::Middle,
        );
    }

    let drawing = editor_ui.drawing(world);
    if let Some(geometry) = drawing {
        artwork::paint(
            painter,
            canvas,
            &Artwork {
                id: 0,
                geometry,
                paint: editor_ui.paint.clone(),
            },
            |p| p,
            Rotation::Zero,
            None,
        );
    }
}

/// Persistent appearance ink without marquee, draft or pointer gestures.
pub fn appearance_ink(
    painter: &Painter,
    canvas: &Viewport,
    circuit: &Circuit,
    display: crate::EditorDisplay,
    editor_ui: &AppearanceEditor,
    preview: &Appearance,
) {
    let accent = painter.accent.base;
    let custom = circuit.appearance.is_some();
    let contrast = ArtworkContrast::new(
        &painter.palette,
        painter.pixels_per_point,
        custom && display.dark_artwork_contrast,
    );
    for shape in &preview.shapes {
        artwork::paint(
            painter,
            canvas,
            shape,
            |p| p,
            Rotation::Zero,
            contrast.filter(|_| {
                !painter.policy.include_selection
                    || !painter.policy.include_appearance_guides
                    || !editor_ui.selected.contains(&Target::Shape(shape.id))
            }),
        );
    }
    if !painter.policy.include_appearance_guides {
        return;
    }
    for (id, at) in &preview.ports {
        let output = circuit.component(*id).is_some_and(|p| p.output);
        let center = canvas.screen(*at);
        let radius = if output { 5.0 } else { 4.0 } * canvas.camera.zoom;
        let stroke = Stroke::new(1.5, accent);
        if output {
            painter.circle_stroke(center, radius, stroke);
        } else {
            painter.rect_stroke(
                RectF::from_center_size(center, Vec2F::splat(radius * 2.0)),
                0.0,
                stroke,
                Placement::Middle,
            );
        }
        painter.circle_filled(center, 2.0, accent);
    }
    let center = canvas.screen(preview.anchor);
    let green = painter.palette.success;
    painter.circle_stroke(center, 4.0 * canvas.camera.zoom, Stroke::new(1.7, green));
    painter.line_segment(
        [
            center,
            canvas.screen(preview.anchor + preview.facing.transform(Point::new(14, 0))),
        ],
        Stroke::new(1.7, green),
    );
    if !painter.policy.include_selection {
        return;
    }
    for target in &editor_ui.selected {
        let handles = match target {
            Target::Shape(id) => preview
                .shapes
                .iter()
                .find(|s| s.id == *id)
                .map(|s| s.geometry.handles())
                .unwrap_or_default(),
            Target::Port(id) => preview.ports.get(id).copied().into_iter().collect(),
            Target::Anchor => vec![preview.anchor],
        };
        for (i, at) in handles.into_iter().enumerate() {
            let rect = RectF::from_center_size(canvas.screen(at), Vec2F::splat(7.0));
            painter.rect_filled(
                rect,
                1.0,
                if editor_ui.vertex
                    == match target {
                        Target::Shape(id) => Some((*id, i)),
                        _ => None,
                    }
                {
                    accent
                } else {
                    painter.palette.surface
                },
            );
            painter.rect_stroke(rect, 1.0, Stroke::new(1.0, accent), Placement::Middle);
        }
    }
}
