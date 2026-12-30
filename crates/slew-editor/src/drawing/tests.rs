use super::*;
use crate::{Editor, SignalTone, SignalView, ThemeMode, editor::Tool, input::CanvasInput};
use slew_core::{
    Appearance, Geometry, Paint,
    plugin::api::{self, Shape},
};
use std::sync::Arc;

fn viewport() -> Viewport {
    Viewport {
        rect: RectF::from_min_size(PointF::ZERO, vec2(640., 480.)),
        camera: crate::Camera {
            offset: Vec2F::ZERO,
            zoom: 1.,
        },
    }
}
fn painter(sink: &dyn CanvasSink) -> Painter<'_> {
    Painter::new(
        sink,
        viewport().rect,
        2.,
        crate::ResolvedTheme::from(&crate::Settings {
            theme: ThemeMode::Dark,
            ..Default::default()
        }),
    )
}
fn signal(tone: SignalTone) -> Arc<SignalView> {
    Arc::new(SignalView {
        text: "1".into(),
        binary: "1".into(),
        tone,
    })
}

#[test]
fn circuit_order_preserves_fault_dashes_live_ports_and_placement_preview() {
    let mut editor: Editor = Editor::default();
    editor.set_tool(Tool::Place(Kind::Gate(Gate::And)));
    let doc = &mut editor.session.circuit;
    let view = &mut editor.simulation.view;
    for (y, tone) in [(30, SignalTone::Error), (60, SignalTone::WidthMismatch)] {
        let wire = doc
            .add_wire(Point::new(-100, y), Point::new(700, y))
            .unwrap();
        view.wires.insert(wire, signal(tone));
    }
    let id = doc.add_component(Component::new(Kind::Pin, Point::new(200, 100)));
    view.ports.insert((id, 0), signal(SignalTone::High));
    editor.session.selection.insert(id);
    let sink = RecordingCanvasSink::default();
    let p = painter(&sink);
    let canvas = viewport();
    background(&p, &canvas, true, false);
    circuit(
        &p,
        &canvas,
        doc,
        &editor.session.selection,
        view,
        &mut CircuitCache::default(),
        editor.display,
    );
    let input = CanvasInput {
        camera: canvas.camera,
        rect: canvas.rect,
        hovered: true,
        pointer: Some(PointF::new(400., 200.)),
        ..Default::default()
    };
    assert_eq!(overlays(&p, &editor, &input), Some(CanvasCursor::Crosshair));
    let ops = sink.take();
    assert!(matches!(ops[0], DrawOp::Rect { fill, .. } if fill == p.palette.canvas));
    assert!(matches!(
        ops[1],
        DrawOp::Grid(GridDots { spacing: 10., .. })
    ));
    let dashes: Vec<_> = ops
        .iter()
        .filter_map(|op| {
            let DrawOp::Line { stroke, points } = op else {
                return None;
            };
            let dash = stroke.dash?;
            assert_eq!([points[0].x, points[1].x], [-6., 646.]);
            Some(dash.segments())
        })
        .collect();
    assert_eq!(
        dashes,
        [(&[5.][..], &[3.][..]), (&[9., 2.][..], &[3., 3.][..])]
    );
    let index = |predicate: &dyn Fn(&DrawOp) -> bool| ops.iter().position(predicate).unwrap();
    let body = index(&|op| matches!(op, DrawOp::Triangles { .. }));
    let value = index(&|op| matches!(op,DrawOp::Text(t) if t.text == "1"));
    let port = index(
        &|op| matches!(op,DrawOp::Circle { fill, .. } if *fill == p.signal(SignalTone::High)),
    );
    let selected = index(
        &|op| matches!(op,DrawOp::Rect { stroke, .. } if stroke.placement == Placement::Outside),
    );
    let ghost = index(
        &|op| matches!(op,DrawOp::Path { stroke, .. } if stroke.color == p.accent.base.opacity(0.45)),
    );
    assert!(matches!(
        (&ops[2], &ops[3]),
        (DrawOp::Line { .. }, DrawOp::Line { .. })
    ));
    assert!(3 < body && body < value && value < port && port < selected && selected < ghost);
}

#[test]
fn concave_artwork_keeps_the_notch_and_one_device_pixel_rim_inside_nested_clips() {
    let mut appearance = Appearance {
        anchor: Point::ZERO,
        facing: Facing::East,
        shapes: vec![],
        ports: Default::default(),
    };
    appearance
        .add(
            Geometry::Poly {
                points: [(0, 0), (10, 0), (10, 4), (4, 4), (4, 10), (0, 10)]
                    .map(|(x, y)| Point::new(x, y))
                    .to_vec(),
                closed: true,
            },
            Paint {
                fill: Some([0; 3]),
                width: 2,
                ..Default::default()
            },
        )
        .unwrap();
    let mut part = Component::new(Kind::Subcircuit(9), Point::new(100, 50));
    part.facing = Facing::South;
    part.interface.appearance = Some(appearance);
    let sink = RecordingCanvasSink::default();
    let p = painter(&sink);
    let outer = viewport().rect.shrink(5.);
    let inner = RectF::from_min_size(PointF::new(98., 51.), vec2(10., 10.));
    p.clipped(outer, |p| {
        p.clipped(inner, |p| {
            component(
                p,
                &viewport(),
                &part,
                false,
                false,
                None,
                ArtworkContrast::new(&p.palette, p.pixels_per_point, true),
            );
        });
        assert_eq!(p.clip_rect(), outer);
    });
    assert_eq!(p.clip_rect(), viewport().rect);
    let replay = RecordingCanvasSink::default();
    sink.replay(&replay);
    let ops = sink.take();
    assert_eq!(ops, replay.into_ops());
    let [
        DrawOp::PushClip(a),
        DrawOp::PushClip(b),
        DrawOp::Path { stroke: rim, .. },
        DrawOp::Triangles {
            points, indices, ..
        },
        DrawOp::Path { stroke, .. },
        DrawOp::PopClip,
        DrawOp::PopClip,
    ] = ops.as_slice()
    else {
        panic!("{ops:?}")
    };
    assert_eq!((*a, *b), (outer, inner));
    assert!(rim.contrast_rim && !stroke.contrast_rim);
    assert_eq!(rim.width - stroke.width, 1.);
    assert_eq!(points[1], PointF::new(100., 60.));
    assert_eq!(indices.len(), 4);
    let area: f32 = indices
        .iter()
        .map(|&[a, b, c]| {
            let (u, v) = (points[b] - points[a], points[c] - points[a]);
            (u.x * v.y - u.y * v.x).abs() * 0.5
        })
        .sum();
    assert_eq!(area, 64.);
}

#[test]
fn vertical_pin_and_tunnel_labels_keep_their_anchor_and_unclipped_ink() {
    for (facing, rotation) in [
        (Facing::North, Rotation::CounterClockwise),
        (Facing::South, Rotation::Clockwise),
    ] {
        for kind in [Kind::Pin, Kind::Tunnel] {
            let mut c = Component::new(kind, Point::new(100, 150));
            c.facing = facing;
            if kind == Kind::Tunnel {
                c.label = "BUS 引脚".into();
                c.font.bold = true;
                c.font.italic = true;
                c.font.family = "Serif".into();
            }
            let sink = RecordingCanvasSink::default();
            let p = painter(&sink);
            p.clipped(RectF::from_min_size(PointF::ZERO, Vec2F::splat(1.)), |p| {
                component(p, &viewport(), &c, false, false, None, None);
            });
            let all = sink.bounds();
            let op = sink
                .into_ops()
                .into_iter()
                .find_map(|op| {
                    if let DrawOp::Text(t) = op {
                        Some(t)
                    } else {
                        None
                    }
                })
                .unwrap();
            assert_eq!(op.rotation, rotation);
            assert_eq!(op.align, Align::Center);
            let metrics = RecordingCanvasSink::default().measure(&op);
            assert!(all.contains_rect(metrics.ink));
            assert!((metrics.ink.width() - metrics.size.y).abs() < 0.0001);
            assert!(metrics.ink.contains(op.anchor));
            if kind == Kind::Tunnel {
                assert!(op.font.bold && op.font.italic);
                assert_eq!(op.font.family, crate::FontFamily::Serif);
                assert!(metrics.ink.height() > metrics.size.x);
            }
        }
    }
}

fn display() -> Component {
    let ink = [20, 40, 60, 255];
    let mut c = Component::from_plugin(
        api::Component {
            plugin: "test.scene".into(),
            version: "1".into(),
            properties: Default::default(),
            tool: api::Tool {
                id: "display".into(),
                name: "Display".into(),
                ports: vec![],
                actions: vec![],
                properties: vec![],
                bounds: [[0, 0], [40, 20]],
                graphics: vec![
                    Shape::Rect {
                        min: [0, 0],
                        max: [40, 20],
                        fill: ink,
                        stroke: ink,
                    },
                    Shape::Ellipse {
                        min: [2, 2],
                        max: [8, 8],
                        fill: ink,
                        stroke: ink,
                    },
                    Shape::Text {
                        at: [3, 3],
                        size: 10,
                        color: ink,
                        text: "XY".into(),
                    },
                ],
            },
        },
        Point::new(100, 100),
    );
    c.facing = Facing::West;
    c
}

#[test]
fn plugin_icon_keeps_visible_body_and_smaller_port_dots() {
    let mut c = display();
    c.plugin.as_mut().unwrap().tool.ports.push(api::Port {
        id: "in".into(),
        label: "Input".into(),
        at: [0, 10],
        width: 1,
        output: false,
    });
    let canvas = Viewport {
        rect: RectF::from_min_size(PointF::ZERO, Vec2F::splat(20.)),
        camera: crate::Camera {
            offset: vec2(-22., -26.),
            zoom: 0.4,
        },
    };
    let sink = RecordingCanvasSink::default();
    let p = painter(&sink);
    let icon_ink = Rgba8::new(34, 48, 62, 255);
    for (icon, expected) in [(true, 1.), (false, 2.6)] {
        if icon {
            component_icon(&p, &canvas, &c, icon_ink);
        } else {
            component(&p, &canvas, &c, false, false, None, None);
        }
        let ops = sink.take();
        if icon {
            assert!(ops.iter().any(|op| matches!(
                op,
                DrawOp::Rect { rect, fill, stroke, .. }
                    if canvas.rect.contains_rect(*rect)
                        && rect.width() >= 15.
                        && *fill == Rgba8::TRANSPARENT
                        && stroke.color == icon_ink
            )));
            assert!(ops.iter().all(|op| match op {
                DrawOp::Rect { fill, stroke, .. } | DrawOp::Ellipse { fill, stroke, .. } => {
                    *fill == Rgba8::TRANSPARENT && stroke.color == icon_ink
                }
                DrawOp::Circle { fill, stroke, .. } => {
                    (*fill == icon_ink || *fill == Rgba8::TRANSPARENT)
                        && (stroke.width == 0. || stroke.color == icon_ink)
                }
                DrawOp::Line { stroke, .. } | DrawOp::Path { stroke, .. } => {
                    stroke.color == icon_ink
                }
                DrawOp::PushClip(_) | DrawOp::PopClip => true,
                _ => false,
            }));
            assert!(matches!(
                ops.last(),
                Some(DrawOp::Circle { center, radius, fill, .. })
                    if *center == PointF::new(18., 10.) && *radius == expected && *fill == icon_ink
            ));
        } else {
            assert!(ops.iter().any(|op| matches!(
                op,
                DrawOp::Rect { rect, fill, .. }
                    if canvas.rect.contains_rect(*rect) && rect.width() >= 15. && fill.a > 0
            )));
            assert!(matches!(
                ops.last(),
                Some(DrawOp::Circle { center, radius, fill, .. })
                    if *center == PointF::new(18., 10.) && *radius == expected && fill.a > 0
            ));
        }
    }
}

#[test]
fn plugin_static_vectors_then_dynamic_then_raster_then_focus_preserve_arc_and_tint() {
    let c = display();
    let mut view = SimulationView::default();
    view.plugin_graphics.insert(
        c.id,
        vec![Shape::Line {
            a: [0, 0],
            b: [2, 0],
            color: [10, 20, 30, 255],
        }]
        .into(),
    );
    let raster = Arc::new(PluginRaster {
        revision: 17,
        width: 1,
        height: 1,
        bounds: [[2, 1], [10, 7]],
        pixels: vec![10, 20, 30, 255],
    });
    view.plugin_rasters.insert(c.id, raster.clone());
    view.keyboard_focus = Some(c.id);
    for ghost in [false, true] {
        let sink = RecordingCanvasSink::default();
        component(
            &painter(&sink),
            &viewport(),
            &c,
            false,
            ghost,
            Some(&view),
            None,
        );
        let ops = sink.take();
        let [
            DrawOp::PushClip(clip),
            DrawOp::Rect { fill, .. },
            DrawOp::Ellipse { .. },
            DrawOp::Text(text),
            DrawOp::Line { .. },
            DrawOp::Image(image),
            DrawOp::Rect { stroke: focus, .. },
            DrawOp::PopClip,
        ] = ops.as_slice()
        else {
            panic!("{ops:?}")
        };
        assert_eq!(
            *clip,
            RectF::from_min_max(PointF::new(58., 78.), PointF::new(102., 102.))
        );
        assert_eq!(text.rotation, Rotation::Half);
        assert_eq!(text.anchor, PointF::new(97., 97.));
        let ink = RecordingCanvasSink::default().measure(text).ink;
        assert_eq!(ink.max, text.anchor);
        assert_eq!(ink.min, PointF::new(85., 85.));
        assert_eq!(image.revision_key(), (c.id, 17));
        assert!(Arc::ptr_eq(&image.image, &raster));
        assert_eq!(
            image.corners,
            [
                PointF::new(98., 99.),
                PointF::new(90., 99.),
                PointF::new(90., 93.),
                PointF::new(98., 93.)
            ]
        );
        let alpha = if ghost { 115 } else { 255 };
        assert_eq!(image.tint, Rgba8::new(255, 255, 255, alpha));
        assert_eq!(fill.a, alpha);
        assert_eq!(focus.placement, Placement::Outside);
    }
    view.keyboard_focus = None;
    view.plugin_errors.insert(c.id, "fault".into());
    let sink = RecordingCanvasSink::default();
    let p = painter(&sink);
    component(
        &p,
        &viewport(),
        &c,
        false,
        false,
        Some(&view),
        ArtworkContrast::new(&p.palette, 2., true),
    );
    let ops = sink.take();
    let [
        DrawOp::PushClip(_),
        DrawOp::Rect { .. },
        DrawOp::Ellipse { .. },
        DrawOp::Text(_),
        DrawOp::Rect { stroke, .. },
        DrawOp::PopClip,
    ] = ops.as_slice()
    else {
        panic!("fault should suppress stale runtime data: {ops:?}")
    };
    assert_eq!(stroke.placement, Placement::Inside);
    assert_eq!(stroke.color, p.signal(SignalTone::Error));
}

#[test]
fn cache_keeps_multiline_ink_visible_and_remeasures_when_fonts_change() {
    let sink = RecordingCanvasSink::default();
    let p = painter(&sink);
    let mut doc = Circuit::default();
    let mut gate = Component::new(Kind::Gate(Gate::And), Point::new(750, 200));
    gate.label = "wide label beyond the body\\nsecond line".into();
    gate.font.size = 32;
    gate.font.bold = true;
    gate.font.italic = true;
    assert!(!bounds(&gate).intersects(viewport().rect));
    doc.add_component(gate);
    let mut cache = CircuitCache::default();
    let frame = |cache: &mut CircuitCache, dx| {
        let mut canvas = viewport();
        canvas.camera.offset.x = dx;
        circuit(
            &p,
            &canvas,
            &doc,
            &BTreeSet::new(),
            &SimulationView::default(),
            cache,
            crate::Settings::default().editor_display(),
        );
        sink.take()
    };
    let cold = frame(&mut cache, 0.);
    let label = cold
        .iter()
        .find_map(|op| match op {
            DrawOp::Text(t) => Some(t),
            _ => None,
        })
        .unwrap();
    let ink = sink.measure(label).ink;
    assert!(ink.intersects(viewport().rect));
    assert!(cache.visual_bounds()[0].unwrap().contains_rect(ink));
    assert_eq!(frame(&mut cache, 0.), cold);
    assert!(frame(&mut cache, 1000.).is_empty());
    cache.invalidate_bounds();
    assert!(!frame(&mut cache, 1000.).is_empty());
    assert!(frame(&mut cache, 1000.).is_empty());
    assert_eq!(frame(&mut cache, 0.), cold);
}

#[test]
fn toolbar_catalogue_and_thumbnail_emit_their_own_scaled_strokes() {
    let sink = RecordingCanvasSink::default();
    let p = painter(&sink);
    let rect = RectF::from_min_size(PointF::new(20., 30.), Vec2F::splat(16.));
    let ink = p.palette.ink;
    icons::paint(&p, rect, icons::Icon::Plus, ink);
    let ops = sink.take();
    let [
        DrawOp::Line { points: x, .. },
        DrawOp::Line { points: y, .. },
    ] = ops.as_slice()
    else {
        panic!("plus should use two independent strokes")
    };
    assert_eq!(x.map(|p| p.x), [rect.center().x; 2]);
    assert_eq!(y.map(|p| p.y), [rect.center().y; 2]);
    icons::ComponentIcon::Builtin(Kind::Gate(Gate::Not)).paint(&p, rect, ink);
    let ops = sink.take();
    assert!(
        ops.iter()
            .any(|op| matches!(op, DrawOp::Circle { stroke, .. } if stroke.color == ink))
    );
    let mut doc = Circuit::default();
    doc.add_wire(Point::ZERO, Point::new(100, 0)).unwrap();
    doc.add_component(Component::new(Kind::Pin, Point::ZERO));
    let thumb = thumbnails::Thumbnail::new(&doc);
    let baseline: Vec<_> = thumb.lines(p.palette).collect();
    let Some(DrawOp::Line { stroke: wire, .. }) = baseline.first() else {
        panic!("missing wire")
    };
    assert_eq!(wire.color, p.palette.border_strong);
    let Some(DrawOp::Line { stroke: body, .. }) = baseline.get(1) else {
        panic!("missing pin")
    };
    assert_eq!(body.color, p.palette.muted);
    assert!(body.width > wire.width);
    let mut frame = Component::new(Kind::Frame, Point::new(-500, -400));
    frame.label = "Section".into();
    doc.add_component(frame);
    let with_frame: Vec<_> = thumbnails::Thumbnail::new(&doc).lines(p.palette).collect();
    assert_eq!(with_frame, baseline);
    doc.add_component(Component::new(Kind::Callout, Point::new(750, 500)));
    let with_callout: Vec<_> = thumbnails::Thumbnail::new(&doc).lines(p.palette).collect();
    assert_eq!(with_callout, baseline);
}

fn markers(c: &Circuit) -> Vec<(Point, Option<Id>)> {
    c.junctions()
        .into_iter()
        .chain(c.dangling_ends())
        .map(|p| (p, c.wires.iter().find(|w| w.contains(p)).map(|w| w.id)))
        .collect()
}

#[test]
fn geometry_tracks_gestures_history_replacement_and_tunnel_renaming() {
    let mut editor: Editor = Editor::default();
    let a = editor
        .session
        .circuit
        .add_wire(Point::ZERO, Point::new(100, 0))
        .unwrap();
    let b = editor
        .session
        .circuit
        .add_wire(Point::new(300, 0), Point::new(400, 0))
        .unwrap();
    for x in [0, 300] {
        let mut tunnel = Component::new(Kind::Tunnel, Point::new(x, 0));
        tunnel.label = "bus".into();
        editor.session.circuit.add_component(tunnel);
    }
    let mut cache = CircuitCache::default();
    let selected = BTreeSet::from([a]);
    cache.synchronize(&editor.session.circuit, &selected);
    assert_eq!(cache.markers(), markers(&editor.session.circuit));
    assert!(cache.selected_net().contains(&b));
    let marker_allocation = cache.markers().as_ptr();
    editor.session.circuit.components[1].label = "separate".into();
    cache.synchronize(&editor.session.circuit, &selected);
    assert_eq!(
        cache.markers().as_ptr(),
        marker_allocation,
        "labels do not rebuild connection geometry"
    );
    assert!(!cache.selected_net().contains(&b));
    let before = editor.snapshot();
    editor.session.circuit.components[0].position = Point::new(50, 0);
    cache.synchronize(&editor.session.circuit, &selected); // before gesture commit
    assert_eq!(cache.markers(), markers(&editor.session.circuit));
    assert!(cache.markers().iter().any(|(p, _)| *p == Point::new(50, 0)));
    editor.record(before);
    editor.undo();
    cache.synchronize(&editor.session.circuit, &selected);
    assert_eq!(cache.markers(), markers(&editor.session.circuit));
    assert!(!cache.markers().iter().any(|(p, _)| *p == Point::new(50, 0)));
    editor.redo();
    cache.synchronize(&editor.session.circuit, &selected);
    assert_eq!(cache.markers(), markers(&editor.session.circuit));
    editor.session.circuit.remove(&BTreeSet::from([a]));
    cache.synchronize(&editor.session.circuit, &selected);
    assert_eq!(cache.markers(), markers(&editor.session.circuit));
    let mut replacement = Circuit::default();
    replacement.add_wire(Point::new(50, 300), Point::new(100, 300));
    cache.synchronize(&replacement, &selected); // reuses ID, different circuit
    assert_eq!(cache.markers(), markers(&replacement));
    cache.synchronize(&Circuit::default(), &BTreeSet::new());
    assert!(cache.markers().is_empty());
    assert!(cache.visual_bounds().is_empty());
    assert!(cache.selected_net().is_empty());
}

#[test]
fn working_geometry_queries_keep_crossing_wires_and_skip_distant_bodies() {
    let mut circuit = Circuit::default();
    let cross = circuit
        .add_wire(Point::new(-9000, 200), Point::new(9000, 200))
        .unwrap();
    for x in 0..32 {
        circuit.add_component(Component::new(
            Kind::Gate(Gate::And),
            Point::new(10000 + x * 100, 200),
        ));
    }
    let sink = RecordingCanvasSink::default();
    let mut cache = CircuitCache::default();
    let p = painter(&sink);
    let render = |doc: &Circuit, cache: &mut CircuitCache, zoom| {
        let mut v = viewport();
        v.camera.zoom = zoom;
        circuit_render(
            &p,
            &v,
            doc,
            &Default::default(),
            &Default::default(),
            cache,
            crate::Settings::default().editor_display(),
        );
        sink.take()
    };
    use super::circuit as circuit_render;
    let first = render(&circuit, &mut cache, 1.);
    assert_eq!(first.len(), 1);
    assert_eq!(circuit.wires[0].id, cross);
    assert!(cache.visual_bounds().iter().all(Option::is_none));
    let generation = cache.working_generation();
    render(&circuit, &mut cache, 0.2);
    assert_eq!(cache.working_generation(), generation);
    circuit.components[0].position = Point::new(100, 100);
    assert!(render(&circuit, &mut cache, 1.).len() > 1);
    assert_ne!(cache.working_generation(), generation);
    let old = cache.visual_bounds()[0];
    render(&circuit, &mut cache, 0.75);
    assert_ne!(cache.visual_bounds()[0], old);
}

#[test]
fn zoom_refreshes_custom_bounds_and_geometry_refreshes_cached_ports() {
    let sink = RecordingCanvasSink::default();
    let p = painter(&sink);
    let mut cache = CircuitCache::default();
    let mut doc = Circuit::default();
    // Subcircuit ink can exceed the interface, so even distant instances
    // enter the candidate set until the first exact measurement at a zoom.
    doc.add_component(Component::new(Kind::Subcircuit(1), Point::new(9000, 100)));
    let render = |doc: &Circuit, cache: &mut CircuitCache, zoom| {
        let mut v = viewport();
        v.camera.zoom = zoom;
        circuit(
            &p,
            &v,
            doc,
            &Default::default(),
            &Default::default(),
            cache,
            crate::Settings::default().editor_display(),
        );
        sink.take()
    };
    for zoom in [1., 0.2, 0.47] {
        assert!(!render(&doc, &mut cache, zoom).is_empty());
        assert!(render(&doc, &mut cache, zoom).is_empty());
    }
    doc.add_component(Component::new(Kind::Constant, Point::new(200, 100)));
    for x in [200, 300] {
        doc.components[1].position.x = x;
        let ops = render(&doc, &mut cache, 0.2);
        assert!(ops.iter().any(|op| matches!(op, DrawOp::Circle{center, ..}
            if *center == PointF::new(x as f32 * 0.2, 20.))));
    }
}

#[test]
fn matching_revision_reuses_measured_ink_and_ports_until_the_key_changes() {
    let mut editor: Editor = Editor::default();
    let mut cache = CircuitCache::default();
    let sink = RecordingCanvasSink::default();
    let p = painter(&sink);
    let pin = editor
        .session
        .circuit
        .add_component(Component::new(Kind::Constant, Point::new(100, 100)));
    let wire = editor
        .session
        .circuit
        .add_wire(Point::new(100, 100), Point::new(200, 100))
        .unwrap();
    editor_circuit(&p, &viewport(), &editor, &mut cache);
    let original = sink.take();
    let bounds = cache.visual_bounds()[0].unwrap();
    let generation = cache.working_generation();
    let id = editor.session.context.active;
    let revision = editor.session.circuit_revision();
    // An intentionally different argument with the same key distinguishes
    // key-only reuse from an equality check on a genuinely identical circuit.
    cache.synchronize_revision(&Circuit::default(), id, revision, &BTreeSet::new());
    assert_eq!(cache.visual_bounds(), &[Some(bounds)]);
    editor_circuit(&p, &viewport(), &editor, &mut cache);
    assert_eq!(cache.working_generation(), generation);
    let port = |ops: &[DrawOp], x: f32| {
        ops.iter()
            .any(|op| matches!(op, DrawOp::Circle{center,..} if *center == PointF::new(x,100.)))
    };
    assert!(port(&original, 100.) && port(&sink.take(), 100.));
    editor.session.selection.insert(wire);
    editor_circuit(&p, &viewport(), &editor, &mut cache);
    assert!(cache.selected_net().contains(&wire));
    assert_eq!(cache.working_generation(), generation);
    editor.session.selection.clear();
    editor_circuit(&p, &viewport(), &editor, &mut cache);
    assert!(cache.selected_net().is_empty());
    sink.take();
    editor
        .session
        .circuit
        .move_selection(&BTreeSet::from([pin]), Point::new(50, 0));
    editor_circuit(&p, &viewport(), &editor, &mut cache);
    assert!(port(&sink.take(), 150.));
    assert_ne!(cache.visual_bounds()[0], Some(bounds));
    assert_ne!(cache.working_generation(), generation);
    // An unversioned call must not leave its predecessor's key valid.
    cache.synchronize(&Circuit::default(), &BTreeSet::new());
    editor_circuit(&p, &viewport(), &editor, &mut cache);
    assert_eq!(cache.visual_bounds().len(), 1);
}

#[test]
fn versioned_geometry_tracks_topology_across_label_edits_and_mode_changes() {
    let mut circuit = Circuit::default();
    circuit.add_component(Component::new(Kind::Pin, Point::ZERO));
    let wire = circuit.add_wire(Point::ZERO, Point::new(100, 0)).unwrap();
    let selected = BTreeSet::from([wire]);
    let mut cache = CircuitCache::default();
    cache.synchronize_revision(&circuit, 1, 1, &selected);
    assert_eq!(cache.markers(), markers(&circuit));
    assert!(!cache.markers().is_empty());
    let allocation = cache.markers().as_ptr();
    circuit.components[0].label = "input".into();
    cache.synchronize_revision(&circuit, 1, 2, &selected);
    assert_eq!(cache.markers().as_ptr(), allocation);
    circuit.wires[0].b = Point::new(200, 0);
    cache.synchronize_revision(&circuit, 1, 3, &selected);
    assert_eq!(cache.markers(), markers(&circuit));
    circuit.components[0].position = Point::new(50, 0);
    cache.synchronize_revision(&circuit, 1, 4, &selected);
    assert_eq!(cache.markers(), markers(&circuit));

    let empty = Circuit::default();
    for _ in 0..2 {
        cache.synchronize(&empty, &selected);
        assert!(cache.markers().is_empty());
        assert!(cache.visual_bounds().is_empty());
        cache.synchronize_revision(&circuit, 1, 4, &selected);
        assert_eq!(cache.markers(), markers(&circuit));
        assert_eq!(cache.visual_bounds().len(), 1);
        assert!(cache.selected_net().contains(&wire));
    }
}

#[test]
fn working_revision_invalidates_geometry_for_previews_transactions_and_navigation() {
    let mut editor: Editor = Editor::default();
    let other = editor.session.project.add("other".into()).unwrap();
    let mut cache = CircuitCache::default();
    let mut last = 0;
    let mut check = |e: &Editor| {
        let s = &e.session;
        let revision = s.circuit_revision();
        assert!(revision > last);
        last = revision;
        let generation = cache.working_generation();
        cache.synchronize_revision(&s.circuit, s.context.active, revision, &s.selection);
        assert_ne!(generation, cache.working_generation());
        assert_eq!(cache.markers(), markers(&s.circuit));
        assert_eq!(cache.visual_bounds().len(), s.circuit.components.len());
    };
    check(&editor);
    editor.set_tool(Tool::Place(Kind::Constant));
    editor.place(Point::new(100, 100));
    check(&editor);
    editor.nudge(Point::new(10, 0));
    check(&editor);
    let published = editor.session.revision();
    let mut c = editor.session.circuit.components[0].clone();
    c.label = "preview".into();
    editor.update_property(c);
    assert_eq!(editor.session.revision(), published);
    check(&editor);
    editor.commit_properties();
    let before = editor.snapshot();
    editor
        .session
        .circuit
        .add_wire(Point::ZERO, Point::new(80, 0))
        .unwrap();
    check(&editor);
    editor.record(before);
    editor.select_all();
    editor.delete();
    check(&editor);
    editor.undo();
    check(&editor);
    editor.redo();
    check(&editor);
    assert!(editor.session.switch_circuit(other));
    check(&editor);
    editor.replace_document(Default::default(), Default::default());
    check(&editor);
}

#[test]
fn b3_ram_window_starts_exactly_at_requested_word_and_stops_at_capacity() {
    let mut ram = Component::new(Kind::Ram, Point::new(200, 100));
    ram.memory.address_bits = 4;
    ram.bits = 8;
    let mut view = SimulationView::default();
    view.ports.insert(
        (ram.id, 1),
        Arc::new(SignalView {
            binary: "1101".into(),
            text: "D".into(),
            tone: SignalTone::High,
        }),
    );
    let contents = view.memories.entry(ram.id).or_default();
    for i in 0..16 {
        contents.set(i, 0xA0 + i);
    }
    let words = |view: &SimulationView| {
        let sink = RecordingCanvasSink::default();
        memory::draw(&painter(&sink), &viewport(), &ram, Rgba8::WHITE, Some(view));
        sink.take()
            .into_iter()
            .filter_map(|op| match op {
                DrawOp::Text(t) if t.align == Align::RightCenter => Some(t.text),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(words(&view), ["AC", "AD", "AE", "AF"]);
    view.memory_views.insert(ram.id, 0);
    assert_eq!(
        words(&view),
        ["A0", "A1", "A2", "A3", "A4", "A5", "A6", "A7"]
    );
    view.memory_views.insert(ram.id, 13);
    assert_eq!(words(&view), ["AD", "AE", "AF"]);
    assert_eq!(view.ports.get(&(ram.id, 1)).unwrap().binary, "1101");
}

#[test]
fn width_caption_anchors_follow_world_orientation_and_zoom() {
    let mut c = Component::new(Kind::Register, Point::new(200, 120));
    c.bits = 32;
    for facing in Facing::ALL {
        c.facing = facing;
        let (_, x, y) = c.width_caption().unwrap();
        for zoom in [0.5, 1., 2.] {
            let mut frame = viewport();
            frame.camera.zoom = zoom;
            component_labels(&c, &frame, Rgba8::WHITE, None, |kind, op| {
                assert_eq!(kind, "width_caption");
                assert_eq!(op.align, Align::CenterBottom);
                assert_eq!(op.anchor, frame.screen_vec(vec2(x as f32, y as f32)));
                assert_eq!(op.font, Font::proportional(10. * zoom));
            });
        }
    }
    let mut gate = Component::new(Kind::Gate(Gate::Not), Point::ZERO);
    gate.bits = 8;
    assert_eq!(gate.width_caption(), Some((Facing::South, -10., 16.)));
}

#[test]
fn live_value_toggle_keeps_probes_leds_and_dynamic_plugin_text() {
    let mut editor: Editor = Editor::default();
    let doc = &mut editor.session.circuit;
    let view = &mut editor.simulation.view;
    let pin = doc.add_component(Component::new(Kind::Pin, Point::new(100, 200)));
    let probe = doc.add_component(Component::new(Kind::Probe, Point::new(350, 200)));
    let led = doc.add_component(Component::new(Kind::Led, Point::new(300, 300)));
    let plugin = doc.add_component(display());
    let wire = doc
        .add_wire(Point::new(100, 200), Point::new(350, 200))
        .unwrap();
    let val = Arc::new(SignalView {
        text: "A5".into(),
        binary: "10100101".into(),
        tone: SignalTone::Bus,
    });
    view.ports.insert((pin, 0), val.clone());
    view.ports.insert((probe, 0), val.clone());
    view.wires.insert(wire, val);
    view.indicators.insert(led, [true; 8]);
    view.plugin_graphics.insert(
        plugin,
        vec![Shape::Text {
            at: [8, 8],
            text: "live".into(),
            size: 9,
            color: [0, 0, 0, 255],
        }]
        .into(),
    );
    let sink = RecordingCanvasSink::default();
    let mut cache = CircuitCache::default();
    assert!(editor.display.show_live_values);
    let mut paint = |shown, view: &SimulationView| {
        editor.display.show_live_values = shown;
        circuit(
            &painter(&sink),
            &viewport(),
            doc,
            &BTreeSet::new(),
            view,
            &mut cache,
            editor.display,
        );
        sink.take()
    };
    let on = paint(true, view);
    let off = paint(false, view);
    let values = |scene: &[DrawOp]| {
        scene
            .iter()
            .filter(|op| matches!(op, DrawOp::Text(t) if t.text=="A5"))
            .count()
    };
    assert_eq!(values(&on), 3);
    assert_eq!(values(&off), 1);
    assert!(
        off.iter()
            .any(|op| matches!(op, DrawOp::Text(t) if t.text=="live"))
    );
    view.indicators.insert(led, [false; 8]);
    assert_ne!(off, paint(false, view));
}

#[test]
fn neutral_plugin_projection_keeps_authored_graphics_and_omits_focus_and_faults() {
    let mut editor: Editor = Editor::default();
    let id = editor.session.circuit.add_component(display());
    let view = &mut editor.simulation.view;
    view.keyboard_focus = Some(id);
    view.plugin_graphics.insert(
        id,
        vec![Shape::Line {
            a: [0, 0],
            b: [1, 2],
            color: [1, 2, 3, 255],
        }]
        .into(),
    );
    let sink = RecordingCanvasSink::default();
    let mut cache = CircuitCache::default();
    let mut record = |editor: &Editor, policy| {
        let p = painter(&sink).with_policy(policy, 1.);
        editor_circuit(&p, &viewport(), editor, &mut cache);
        sink.take()
    };
    let neutral = RenderPolicy {
        state: StateProjection::Neutral,
        ..Default::default()
    };
    let authored = record(&editor, neutral);
    assert!(
        authored
            .iter()
            .any(|op| matches!(op, DrawOp::Ellipse { .. }))
    );
    let clean = record(&editor, RenderPolicy::default().clean());
    assert_eq!(clean.len(), authored.len() + 1);
    let focused = |op: &DrawOp| {
        matches!(op, DrawOp::Rect { stroke, .. }
        if stroke.placement == Placement::Outside && stroke.color == painter(&sink).accent.base)
    };
    assert!(record(&editor, RenderPolicy::default()).iter().any(focused));
    assert!(!clean.iter().any(focused));
    editor
        .simulation
        .view
        .plugin_errors
        .insert(id, "fault".into());
    assert_eq!(authored, record(&editor, neutral));
    assert_ne!(authored, record(&editor, RenderPolicy::default()));
}

#[test]
fn frame_badge_and_handles_follow_zoom_contrast_and_selection_policy() {
    let mut e: Editor = Editor::default();
    let mut c = Component::new(Kind::Frame, Point::new(80, 100));
    c.label = "Title".into();
    let id = e.session.circuit.add_component(c);
    e.session.selection.insert(id);
    let sink = RecordingCanvasSink::default();
    let mut cache = CircuitCache::default();
    let mut canvas = viewport();
    let mut input = CanvasInput {
        hovered: true,
        rect: canvas.rect,
        camera: canvas.camera,
        pointer: Some(PointF::new(80., 100.)),
        ..Default::default()
    };
    let p = painter(&sink);
    editor_circuit(&p, &canvas, &e, &mut cache);
    let ops = sink.take();
    assert!(
        matches!(ops[0], DrawOp::Rect{ fill, stroke, .. } if fill.a == 41 && stroke.width == 2.)
    );
    let DrawOp::Rect {
        rect: pill,
        radius,
        fill,
        ..
    } = ops[1]
    else {
        panic!("missing badge")
    };
    assert_eq!((radius, fill), (2., Rgba8::from_rgb(23, 88, 203)));
    let DrawOp::Text(title) = &ops[2] else {
        panic!("missing title")
    };
    assert_eq!(
        (title.anchor, title.align, title.color),
        (PointF::new(83., 96.), Align::LeftBottom, Rgba8::WHITE)
    );
    assert_eq!(e.hit(pill.center().to_vec(), 7.), Some(id));
    assert_eq!(e.hit(vec2(pill.right() + 1., pill.center().y), 7.), None);
    assert_eq!(overlays(&p, &e, &input), Some(CanvasCursor::ResizeNwse));
    assert_eq!(sink.take().len(), 4);
    input.pointer = Some(PointF::new(280., 100.));
    assert_eq!(overlays(&p, &e, &input), Some(CanvasCursor::ResizeNesw));
    sink.take();
    e.session.circuit.components[0].color = [250, 240, 180];
    let clean = painter(&sink).with_policy(RenderPolicy::default().clean(), 1.);
    editor_circuit(&clean, &canvas, &e, &mut cache);
    overlays(&clean, &e, &input);
    let ops = sink.take();
    assert_eq!(ops.len(), 3);
    assert!(matches!(&ops[2], DrawOp::Text(t) if t.color == crate::theme::rgb(0x101522)));
    canvas.camera.zoom = 0.1;
    let compact = painter(&sink).with_policy(
        RenderPolicy::matched(&crate::Settings::default(), 1.).clean(),
        0.1,
    );
    editor_circuit(&compact, &canvas, &e, &mut cache);
    let ops = sink.take();
    assert_eq!(ops.len(), 1);
    assert!(matches!(&ops[0],DrawOp::Rect { stroke,.. } if stroke.width == 0.75));
}

#[test]
fn static_splitter_ranges_follow_sparse_port_identity_and_scene_anchors() {
    let sink = RecordingCanvasSink::default();
    let mut c = Component::new(Kind::Splitter, Point::new(100, 200));
    c.bits = 6;
    c.splitter.fanout = 3;
    c.splitter.mapping[..6].copy_from_slice(&[Some(0), Some(0), None, Some(2), Some(0), Some(2)]);
    for facing in Facing::ALL {
        c.facing = facing;
        component(&painter(&sink), &viewport(), &c, false, false, None, None);
        let scene = sink.take();
        let labels = static_labels(&c, &sink);
        let vertical = matches!(facing, Facing::North | Facing::South);
        assert_eq!(labels.len(), if vertical { 6 } else { 3 });
        for (i, text) in ["0:0-1,4", "1:—", "2:3,5"].into_iter().enumerate() {
            let label = &labels[i];
            assert_eq!(label.op.text, text);
            if vertical {
                assert_eq!(labels[i + 3].op.text, i.to_string());
                assert_eq!(labels[i + 3].port_index(), Some(i + 1));
                assert!(
                    c.ports()
                        .iter()
                        .all(|p| (p.x as f32) < label.estimated_bounds().left())
                );
            }
            assert_eq!(label.port_index(), Some(i + 1));

            assert!(scene.iter().any(
                |op| matches!(op,DrawOp::Text(t) if t.text==text && t.anchor==label.op.anchor)
            ));
        }
    }
}

#[test]
fn native_captions_and_callout_badge_match_document_operations() {
    use slew_core::{BreakpointMode, ReductionOp::*};
    let sink = RecordingCanvasSink::default();
    let p = painter(&sink);
    let check = |c: &Component, expected: &[&str]| {
        component(&p, &viewport(), c, false, false, None, None);
        let ops = sink.take();
        let labels = static_labels(c, &sink);
        let rendered: Vec<_> = ops
            .iter()
            .filter_map(|o| {
                if let DrawOp::Text(t) = o {
                    Some(t)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(
            rendered.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(),
            expected
        );
        assert_eq!(rendered.len(), labels.len());
        for (text, entry) in rendered.iter().zip(labels) {
            assert_eq!(text.text, entry.op.text);
            assert_eq!(text.anchor, entry.op.anchor);
            assert_eq!(text.rotation, entry.op.rotation);
            if c.kind == Kind::Callout {
                assert_eq!(entry.kind, "callout_badge");
                let badge = entry.bounds(sink.measure(text));
                assert!(
                    ops.iter()
                        .any(|o| matches!(o,DrawOp::Rect{rect,..} if *rect==badge))
                );
            }
        }
    };
    let at = Point::new(100, 120);
    let mut slice = Component::new(Kind::BitSlice, at);
    slice.facing = Facing::North;
    slice.bit_slice.lsb = 12;
    check(&slice, &["[19:12]"]);
    slice.bits = 1;
    check(&slice, &["[12]"]);
    let mut gate = Component::new(Kind::ReductionGate, at);
    for (op, label) in [
        (And, "&"),
        (Or, "|"),
        (Nand, "~&"),
        (Nor, "~|"),
        (Xor, "^"),
        (Xnor, "~^"),
    ] {
        gate.reduction.op = op;
        check(&gate, &[label]);
    }
    let mut bp = Component::new(Kind::Breakpoint, at);
    bp.breakpoint.mode = BreakpointMode::AssertEqual;
    check(&bp, &["A", "E", "En"]);
    let mut callout = Component::new(Kind::Callout, at);
    callout.label = "Source".into();
    check(&callout, &["Source"]);
}

#[test]
fn segment_displays_use_only_the_bezel_seven_strokes_and_decimal_per_digit() {
    let sink = RecordingCanvasSink::default();
    let p = painter(&sink);
    for (kind, digits) in [
        (Kind::SevenSegment, 1),
        (Kind::HexDisplay, 1),
        (Kind::HexDisplay, 4),
    ] {
        let mut c = Component::new(kind, Point::new(100, 100));
        c.io.set_hex_digits(digits);
        c.io.hex_show_dp = true;
        let mut view = SimulationView::default();
        for i in 0..c.ports().len() {
            view.ports.insert((c.id, i), signal(SignalTone::Unknown));
        }
        let lights = [true, false, true, false, false, false, false, false];
        view.indicators.insert(c.id, lights);
        if kind == Kind::HexDisplay {
            view.hex_indicators
                .insert(c.id, vec![lights; digits.into()]);
        }
        for custom in [false, true] {
            let (bezel, on, off) = if custom {
                c.io.background = [26, 40, 90, 180];
                c.io.on_color = [84, 242, 122, 255];
                c.io.off_color = [59, 141, 90, 230];
                (
                    Rgba8::new(26, 40, 90, 180),
                    Rgba8::new(84, 242, 122, 255),
                    Rgba8::new(59, 141, 90, 230),
                )
            } else {
                (
                    Rgba8::from_rgb(20, 26, 35),
                    Rgba8::from_rgb(240, 0, 0),
                    Rgba8::from_rgb(62, 70, 81),
                )
            };
            io::draw(&p, &viewport(), &c, Rgba8::WHITE, Some(&view));
            let ops = sink.take();
            assert!(matches!(ops[0], DrawOp::Rect{fill, ..} if fill == bezel));
            assert_eq!(ops.len(), 1 + 8 * usize::from(digits));
            for cell in ops[1..].as_chunks::<8>().0 {
                for (op, lit) in cell[..7].iter().zip(lights) {
                    assert!(
                        matches!(op, DrawOp::Line{stroke,..} if stroke.width == 3.3 && stroke.color == if lit {on} else {off})
                    );
                }
                assert!(
                    matches!(cell[7], DrawOp::Circle{fill, radius, ..} if fill == off && radius == 2.1)
                );
            }
        }
    }
}

#[test]
fn native_displays_project_all_digits_dots_and_ordered_bar_cells() {
    let sink = RecordingCanvasSink::default();
    let p = painter(&sink);
    let at = Point::new(100, 120);
    let on = Rgba8::new(240, 0, 0, 255);
    let mut view = SimulationView::default();
    for digits in [4, 8] {
        let mut c = Component::new(Kind::HexDisplay, at);
        c.io.set_hex_digits(digits);
        view.hex_indicators.insert(
            c.id,
            (0..digits)
                .map(|i| {
                    let mut cell = [false; 8];
                    cell[usize::from(i % 7)] = true;
                    cell[7] = i % 2 == 0;
                    cell
                })
                .collect(),
        );
        for dp in [false, true] {
            c.io.hex_show_dp = dp;
            component(&p, &viewport(), &c, false, false, Some(&view), None);
            let ops = sink.take();
            let segments: Vec<_> = ops
                .iter()
                .filter_map(|op| {
                    if let DrawOp::Line { stroke, .. } = op {
                        Some(stroke.color)
                    } else {
                        None
                    }
                })
                .collect();
            assert_eq!(segments.len(), 7 * usize::from(digits));
            for (i, cell) in segments.as_chunks::<7>().0.iter().enumerate() {
                for (j, color) in cell.iter().enumerate() {
                    assert_eq!(*color == on, i % 7 == j);
                }
            }
            let dots = ops
                .iter()
                .filter(|op| matches!(op,DrawOp::Circle{fill,..} if *fill==on))
                .count();
            assert_eq!(dots, if dp { usize::from(digits / 2) } else { 0 });
        }
    }
    let mut bar = Component::new(Kind::LedBar, at);
    bar.bits = 4;
    for (order, bits) in [
        (
            slew_core::LedBarOrder::MsbFirst,
            [true, false, false, false],
        ),
        (
            slew_core::LedBarOrder::LsbFirst,
            [false, false, false, true],
        ),
    ] {
        bar.led_bar.bit_order = order;
        view.led_bar_lights.insert(bar.id, bits.into());
        component(&p, &viewport(), &bar, false, false, Some(&view), None);
        let ops = sink.take();
        let lit: Vec<_> = ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Rect { rect, fill, .. } if rect.width() == 6. => Some(*fill == on),
                _ => None,
            })
            .collect();
        assert_eq!(lit, bits);
    }
    view.ports.insert(
        (bar.id, 0),
        Arc::new(SignalView {
            text: "E".into(),
            binary: "EX01".into(),
            tone: SignalTone::Error,
        }),
    );
    component(&p, &viewport(), &bar, false, false, Some(&view), None);
    let cues: Vec<_> = sink
        .take()
        .into_iter()
        .filter_map(|op| match op {
            DrawOp::Line { points, stroke } => Some((points[0].x, stroke.color)),
            _ => None,
        })
        .collect();
    assert_eq!(
        cues,
        [(122., p.palette.muted), (132., p.signal(SignalTone::Error))]
    );
}

#[test]
fn base_visibility_invalidates_cached_bodies_underlays_and_handles() {
    let sink = RecordingCanvasSink::default();
    let p = painter(&sink);
    let mut cache = CircuitCache::default();
    let mut e: Editor = Editor::default();
    let kinds = [Kind::Text, Kind::Frame, Kind::Callout];
    let ids = kinds.map(|kind| {
        let mut c = Component::new(kind, Point::new(100, 100));
        c.label = kind.name().into();
        e.session.circuit.add_component(c)
    });
    let input = CanvasInput {
        camera: viewport().camera,
        rect: viewport().rect,
        ..Default::default()
    };
    editor_circuit(&p, &viewport(), &e, &mut cache);
    let original = sink.take();
    for (i, kind) in kinds.into_iter().enumerate() {
        let generation = cache.working_generation();
        e.set_base_visibility(kind, false);
        // Even a stale selection must not leak outlines or handles.
        e.session.selection.insert(ids[i]);
        editor_circuit(&p, &viewport(), &e, &mut cache);
        assert_ne!(generation, cache.working_generation());
        let hidden = sink.take();
        for (j, other) in kinds.into_iter().enumerate() {
            assert_eq!(
                hidden
                    .iter()
                    .any(|op| matches!(op, DrawOp::Text(t) if t.text == other.name())),
                i != j
            );
            assert_eq!(cache.visual_bounds()[j].is_some(), i != j);
        }
        overlays(&p, &e, &input);
        assert!(sink.take().is_empty());
        let policy = RenderPolicy {
            base_visibility: e.base_visibility,
            ..Default::default()
        };
        circuit(
            &painter(&sink).with_policy(policy, 1.),
            &viewport(),
            &e.session.circuit,
            &e.session.selection,
            &e.simulation.view,
            &mut cache,
            e.display,
        );
        assert_eq!(sink.take(), hidden);
        e.set_base_visibility(kind, true);
        overlays(&p, &e, &input);
        assert_eq!(sink.take().len(), [0, 4, 2][i]);
        e.session.selection.clear();
        editor_circuit(&p, &viewport(), &e, &mut cache);
        assert_eq!(sink.take(), original);
    }
}

#[test]
fn callout_without_visible_badge_uses_document_anchor() {
    let sink = RecordingCanvasSink::default();
    for label in ["", "Compact"] {
        let mut e: Editor = Editor::default();
        let mut c = Component::new(Kind::Callout, Point::new(100, 100));
        c.callout.dx = 100;
        c.callout.dy = -100;
        c.label = label.into();
        let id = e.session.circuit.add_component(c);
        let mut canvas = viewport();
        canvas.camera.zoom = if label.is_empty() { 1. } else { 0.1 };
        let p = painter(&sink).with_policy(
            RenderPolicy::matched(&crate::Settings::default(), 1.),
            canvas.camera.zoom,
        );
        editor_circuit(&p, &canvas, &e, &mut CircuitCache::default());
        let ops = sink.take();
        assert!(
            matches!(ops[0],DrawOp::Line{points,..} if points[0] == canvas.screen(Point::new(100,100)))
        );
        assert!(!ops.iter().any(|op| matches!(op, DrawOp::Rect { .. })));
        assert_eq!(e.hit(vec2(150., 50.), 1.), Some(id));
    }
}

#[test]
fn pulse_and_breakpoint_bodies_follow_snapshots_and_callout_ghost_follows_drag() {
    let sink = RecordingCanvasSink::default();
    let p = painter(&sink);
    let mut e: Editor = Editor::default();
    let pulse = e
        .session
        .circuit
        .add_component(Component::new(Kind::ResetPulse, Point::new(100, 100)));
    let bp = e
        .session
        .circuit
        .add_component(Component::new(Kind::Breakpoint, Point::new(200, 100)));
    let mut cache = CircuitCache::default();
    for active in [false, true, false] {
        e.simulation
            .view
            .reset_pulse_remaining
            .insert(pulse, u32::from(active));
        e.simulation.view.active_breakpoints = if active {
            [bp].into()
        } else {
            Default::default()
        };
        editor_circuit(&p, &viewport(), &e, &mut cache);
        let ops = sink.take();
        assert_eq!(
            ops.iter()
                .any(|o| matches!(o,DrawOp::Path{stroke,..} if stroke.color==p.palette.success)),
            active
        );
        assert_eq!(
            ops.iter()
                .any(|o| matches!(o,DrawOp::Path{stroke,..} if stroke.width==6.)),
            active
        );
    }
    e.set_tool(Tool::Place(Kind::Callout));
    e.template.label = "Source".into();
    e.template.callout.elbow = slew_core::CalloutElbow::Hv;
    e.template.callout.arrow = slew_core::CalloutArrow::Both;
    let input = CanvasInput {
        camera: viewport().camera,
        rect: viewport().rect,
        hovered: true,
        drag_origin: Some(PointF::new(150., 150.)),
        pointer: Some(PointF::new(253., 204.)),
        dragging: true,
        ..Default::default()
    };
    e.interact(&input, &[]);
    overlays(&p, &e, &input);
    let ops = sink.take();
    assert_eq!(
        ops.iter()
            .filter(|op| matches!(op, DrawOp::Line { .. }))
            .count(),
        6
    );
    let DrawOp::Rect { rect, .. } = ops[6] else {
        panic!("missing ghost badge")
    };
    assert!(matches!(ops[0],DrawOp::Line{points,..} if points[0]==rect.right_bottom()));
    assert!(
        matches!(ops[1],DrawOp::Line{points,..} if points==[PointF::new(250.,rect.bottom()),PointF::new(250.,200.)])
    );
}
