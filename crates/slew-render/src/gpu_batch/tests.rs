use super::*;
use slew_core::{Component, Gate, Kind, Point};
use slew_editor::{
    Camera, Editor, Font, Settings,
    drawing::Viewport,
    scene::{Align, CanvasSink, DashPattern, ImageOp, PluginRaster, TextOp},
};
use std::{mem::offset_of, sync::Arc};

fn rect(x: f32, y: f32, w: f32, h: f32) -> RectF {
    RectF::from_min_size(PointF::new(x, y), Vec2F::new(w, h))
}

fn solid(rect: RectF) -> DrawOp {
    DrawOp::Rect {
        rect,
        radius: 0.,
        fill: Rgba8::WHITE,
        stroke: Stroke::default(),
    }
}

fn image(r: RectF) -> DrawOp {
    DrawOp::Image(ImageOp {
        component: 7,
        image: Arc::new(PluginRaster {
            revision: 1,
            width: 1,
            height: 1,
            bounds: [[0, 0], [1, 1]],
            pixels: vec![24, 50, 96, 128],
        }),
        corners: [
            r.left_top(),
            r.right_top(),
            r.right_bottom(),
            r.left_bottom(),
        ],
        tint: Rgba8::WHITE,
    })
}

#[test]
fn retained_live_replay_orders_stamps_reuses_buffers_and_preserves_recorded_text() {
    let sink = SceneSink::new(1.);
    let view = rect(3., 5., 80., 50.);
    let text = DrawOp::Text(TextOp::new(
        PointF::new(10., 12.),
        Align::LeftTop,
        "Tiny",
        Font::monospace(2.),
        Rgba8::WHITE,
    ));
    let scene = [solid(view), solid(view)];
    let bitmap = Rc::new(Bitmap::new(image::RgbaImage::new(8, 8)));
    let stamps = [0, 1, 1, 2].map(|index| Stamp {
        index,
        rect: rect(4., 7., 4., 4.),
        texture: bitmap.clone(),
    });
    let mut frame = GpuFrame::default();
    let mut batcher = GpuBatcher::new();
    let mut record = |frame: &mut GpuFrame| {
        batcher
            .record_live_into(&sink, view, &scene, &stamps, true, frame)
            .unwrap();
    };
    record(&mut frame);
    let buffers = (
        frame.textures.as_ptr(),
        frame.shapes.as_ptr(),
        frame.draws.as_ptr(),
    );
    record(&mut frame);
    assert_eq!(
        buffers,
        (
            frame.textures.as_ptr(),
            frame.shapes.as_ptr(),
            frame.draws.as_ptr()
        )
    );
    use DrawBatch::*;
    assert_eq!(
        frame.draws,
        [
            Clip(0),
            Texture(0),
            Shapes(0..1),
            Texture(1),
            Texture(2),
            Shapes(1..2),
            Texture(3)
        ]
    );
    assert!(
        frame
            .textures
            .iter()
            .all(|q| Rc::ptr_eq(&q.bitmap, &bitmap) && q.dest == [1., 2., 5., 6.])
    );
    let scene = [text];
    batcher
        .record_live_into(&sink, view, &scene, &[], true, &mut frame)
        .unwrap();
    assert!(!frame.textures.is_empty());
    assert!(
        frame
            .textures
            .iter()
            .all(|q| !Rc::ptr_eq(&q.bitmap, &bitmap))
    );
    assert!(
        !batcher
            .record(&sink, view, &scene, RasterMode::Exact)
            .unwrap()
            .textures
            .is_empty()
    );
    assert!(
        batcher
            .record_live_into(&sink, view, &[], &stamps, true, &mut frame)
            .is_err()
    );
}

#[test]
fn aligned_compact_contacts_share_a_texel_but_fractional_edges_keep_coverage() {
    let sink = SceneSink::new(2.);
    let view = rect(0., 0., 16., 12.);
    let scene = [
        solid(rect(0.5, 1., 3., 3.)),
        solid(rect(1., 1., 4., 4.)),
        solid(rect(0.25, 1., 3., 3.)),
    ];
    let mut batcher = GpuBatcher::new();
    let mut frame = GpuFrame::default();
    batcher
        .record_live_into(&sink, view, &scene, &[], true, &mut frame)
        .unwrap();
    assert_eq!(frame.shapes.len(), 1);
    assert_eq!(frame.textures.len(), 2);
    assert!(Rc::ptr_eq(
        &frame.textures[0].bitmap,
        &frame.textures[1].bitmap
    ));
    assert_eq!(frame.textures[0].dest, [0.5, 1., 3.5, 4.]);
    assert_eq!(frame.textures[0].bitmap.rgba.as_raw(), &[255; 4]);
    batcher
        .record_live_into(&sink, view, &scene, &[], false, &mut frame)
        .unwrap();
    assert_eq!(frame.shapes.len(), 3);
    assert!(frame.textures.is_empty());
}

#[test]
fn instance_buffer_layouts() {
    assert_eq!(
        (size_of::<ShapeInstance>(), align_of::<ShapeInstance>()),
        (64, 16)
    );
    assert_eq!(offset_of!(ShapeInstance, bounds), 0);
    assert_eq!(offset_of!(ShapeInstance, fill), 16);
    assert_eq!(offset_of!(ShapeInstance, stroke_color), 32);
    assert_eq!(offset_of!(ShapeInstance, radius), 48);
    assert_eq!(offset_of!(ShapeInstance, stroke_width), 52);
    assert_eq!(offset_of!(ShapeInstance, stroke_offset), 56);
    assert_eq!(offset_of!(ShapeInstance, kind), 60);
    assert_eq!(
        (size_of::<GridInstance>(), align_of::<GridInstance>()),
        (48, 16)
    );
    assert_eq!(offset_of!(GridInstance, bounds), 0);
    assert_eq!(offset_of!(GridInstance, origin), 16);
    assert_eq!(offset_of!(GridInstance, spacing), 24);
    assert_eq!(offset_of!(GridInstance, dot_size), 28);
    assert_eq!(offset_of!(GridInstance, color), 32);
}

#[test]
fn mixed_shapes_coalesce_until_a_clip_grid_or_texture() {
    use DrawBatch::*;
    let sink = SceneSink::new(1.5);
    let view = rect(100000., -200000., 80., 60.);
    let local = |x, y| view.min + Vec2F::new(x, y);
    let inner = RectF::from_min_size(local(4., 2.), Vec2F::splat(40.));
    let stroke = Stroke::new(2., Rgba8::new(255, 0, 51, 153));
    let line = |a, b| DrawOp::Line {
        points: [a, b],
        stroke,
    };
    let ops = [
        solid(view),
        DrawOp::Circle {
            center: local(10., 10.),
            radius: 5.,
            fill: Rgba8::WHITE,
            stroke,
        },
        line(local(6., 8.), local(30., 8.)),
        line(local(30., 8.), local(1., 20.)),
        DrawOp::PushClip(inner),
        solid(inner),
        DrawOp::PushClip(view),
        solid(inner),
        DrawOp::PopClip,
        DrawOp::Grid(GridDots {
            viewport: view,
            first: local(1., 2.),
            spacing: 8.,
            color: Rgba8::WHITE,
        }),
        solid(inner),
        image(inner),
        solid(inner),
        DrawOp::PopClip,
        solid(view),
        DrawOp::PushClip(inner),
        solid(inner),
        DrawOp::PopClip,
    ];
    let f = GpuBatcher::new()
        .record(&sink, view, &ops, RasterMode::Exact)
        .unwrap();
    assert_eq!((f.width, f.height, f.scale), (120, 90, 1.5));
    assert_eq!(f.clips, [view, inner]);
    assert_eq!(
        f.draws,
        [
            Clip(0),
            Shapes(0..4),
            Clip(1),
            Shapes(4..6),
            Grid(0),
            Shapes(6..7),
            Texture(0),
            Shapes(7..8),
            Clip(0),
            Shapes(8..9),
            Clip(1),
            Shapes(9..10),
            Clip(0),
        ]
    );
    assert_eq!(f.grids[0].bounds, [4., 2., 44., 42.]);
    assert_eq!(f.shapes[0].bounds, [0., 0., 80., 60.]);
    assert_eq!(f.shapes[0].kind, 0);
    assert_eq!(f.shapes[1].kind, 1);
    assert_eq!(f.shapes[1].bounds, [4., 4., 16., 16.]);
    assert_eq!(f.shapes[1].radius, 5.);
    assert_eq!(f.shapes[2].bounds, [6., 8., 30., 8.]);
    assert_eq!(f.shapes[3].bounds, [30., 8., 1., 20.]);
    for segment in &f.shapes[2..4] {
        assert_eq!(segment.kind, 2);
        assert_eq!(segment.stroke_width, 2.);
        assert_eq!(segment.stroke_color, [1., 0., 0.2, 0.6]);
    }
}

#[test]
fn rounded_rectangles_keep_fill_radius_and_stroke_placement() {
    let sink = SceneSink::new(1.);
    let view = rect(0., 0., 80., 80.);
    let ops =
        [Placement::Inside, Placement::Middle, Placement::Outside].map(|placement| DrawOp::Rect {
            rect: rect(10., 20., 40., 30.),
            radius: 6.,
            fill: Rgba8::WHITE,
            stroke: Stroke {
                placement,
                ..Stroke::new(4., Rgba8::from_rgb(0, 0, 0))
            },
        });
    let f = GpuBatcher::new()
        .record(&sink, view, &ops, RasterMode::Live)
        .unwrap();
    assert_eq!(f.draws, [DrawBatch::Clip(0), DrawBatch::Shapes(0..3)]);
    for (s, offset) in f.shapes.iter().zip([-2., 0., 2.]) {
        let pad = offset + 2.;
        assert_eq!(s.bounds, [10. - pad, 20. - pad, 50. + pad, 50. + pad]);
        assert_eq!(
            (s.radius, s.stroke_width, s.stroke_offset),
            (6., 4., offset)
        );
        assert_eq!(s.fill, [1.; 4]);
    }
}

#[test]
fn procedural_grid_starts_at_the_first_center_for_either_viewport_sign() {
    let sink = SceneSink::new(1.25);
    for sign in [-1., 1.] {
        let viewport = rect(30.5 * sign, 51.25 * sign, 100., 80.);
        let dots = GridDots {
            viewport,
            first: viewport.min + Vec2F::new(-4.5, 2.25),
            spacing: 7.5,
            color: Rgba8::new(102, 255, 0, 51),
        };
        let f = GpuBatcher::new()
            .record(&sink, viewport, &[DrawOp::Grid(dots)], RasterMode::Exact)
            .unwrap();
        let grid = f.grids[0];
        let first = dots.centers().next().unwrap() - viewport.min;
        assert_eq!(grid.origin, [first.x, first.y]);
        assert_eq!(grid.bounds, [0., 0., 100., 80.]);
        assert_eq!((grid.dot_size, grid.spacing), (1., 7.5));
        assert_eq!(grid.color, [0.4, 1., 0., 0.2]);
    }
}

#[test]
fn clip_errors_and_empty_clips_follow_shared_replay() {
    let sink = SceneSink::new(1.);
    let view = rect(0., 0., 20., 20.);
    let mut batcher = GpuBatcher::new();
    for op in [DrawOp::PushClip(view), DrawOp::PopClip] {
        let ops = [op];
        let error = cpu::render(&sink, view, &ops).unwrap_err();
        assert_eq!(
            batcher
                .record(&sink, view, &ops, RasterMode::Exact)
                .unwrap_err(),
            error
        );
    }
    let ops = [
        solid(view),
        DrawOp::PushClip(rect(20., 0., 1., 20.)),
        solid(view),
        image(view),
        DrawOp::Triangles {
            points: vec![],
            indices: vec![[0, 1, 2]],
            fill: Rgba8::WHITE,
        },
        DrawOp::PopClip,
        solid(view),
    ];
    let f = batcher
        .record(&sink, view, &ops, RasterMode::Exact)
        .unwrap();
    assert_eq!(f.draws, [DrawBatch::Clip(0), DrawBatch::Shapes(0..2)]);
    assert_eq!(f.clips, [view]);
    assert!(f.textures.is_empty());
}

#[test]
fn frames_retain_sink_text_and_plugin_tiles_after_eviction() {
    let view = rect(-7., 3., 80., 50.);
    let sink = SceneSink::new(1.25);
    let op = TextOp::new(
        PointF::new(2., 5.),
        Align::LeftTop,
        "Label",
        Font::monospace(13.),
        Rgba8::WHITE,
    );
    let scene = [DrawOp::Text(op.clone()), image(rect(10., 20., 8., 8.))];
    let mut batcher = GpuBatcher::new();
    let exact = batcher
        .record_sized(&sink, view, &scene, (100, 62), 1.25, RasterMode::Exact)
        .unwrap();
    let live = batcher
        .record(&sink, view, &scene, RasterMode::Live)
        .unwrap();
    assert_eq!((exact.width, exact.height), (100, 62));
    for (frame, mode) in [(&exact, RasterMode::Exact), (&live, RasterMode::Live)] {
        let ink = sink.label(&op, mode).unwrap();
        assert!(Rc::ptr_eq(&frame.textures[0].bitmap, &ink.tiles[0].1));
        assert_eq!(frame.textures[1].uv, [0., 0., 1., 1.]);
        assert_eq!(frame.textures[1].dest, [16.8, 16.8, 24.8, 24.8]);
    }
    assert_ne!(live.textures[0].dest, exact.textures[0].dest);
    assert!(Rc::ptr_eq(
        &exact.textures[1].bitmap,
        &live.textures[1].bitmap
    ));
    sink.clear_project_caches();
    drop(live);
    for quad in &exact.textures {
        assert_eq!(Rc::strong_count(&quad.bitmap), 1);
    }
    assert_eq!(
        exact.textures[1].bitmap.rgba.get_pixel(0, 0).0,
        [24, 50, 96, 128]
    );
}

#[test]
fn translated_gate_paths_share_pixels_in_a_recorded_circuit() {
    let sink = SceneSink::new(1.);
    let mut editor: Editor = Editor::default();
    let circuit = &mut editor.session.circuit;
    for x in [100, 230] {
        let mut gate = Component::new(Kind::Gate(Gate::And), Point::new(x, 100));
        gate.label = "enable".into();
        circuit.add_component(gate);
    }
    circuit
        .add_wire(Point::new(100, 100), Point::new(160, 100))
        .unwrap();
    let view = rect(0., 0., 360., 220.);
    let viewport = Viewport {
        rect: view,
        camera: Camera {
            zoom: 1.,
            offset: Vec2F::ZERO,
        },
    };
    sink.circuit(
        &editor,
        &Settings {
            show_grid: true,
            ..Settings::default()
        },
        viewport,
        None,
    );
    sink.emit(DrawOp::PushClip(view.shrink(10.)));
    sink.emit(image(rect(300., 120., 12., 8.)));
    sink.emit(DrawOp::PopClip);
    let scene = sink.take();
    assert!(
        scene
            .iter()
            .any(|op| matches!(op, DrawOp::Text(t) if t.text == "enable"))
    );
    let mut batcher = GpuBatcher::new();
    let f = batcher
        .record(&sink, view, &scene, RasterMode::Exact)
        .unwrap();
    assert_eq!(
        f.draws[..3],
        [
            DrawBatch::Clip(0),
            DrawBatch::Shapes(0..1),
            DrawBatch::Grid(0)
        ]
    );
    assert!(
        f.shapes
            .iter()
            .any(|s| s.kind == ShapeKind::Segment as u32 && s.bounds == [100., 100., 160., 100.])
    );
    assert!(f.shapes.iter().any(|s| s.kind == ShapeKind::Circle as u32));
    assert!(batcher.stats().hits >= 2);
    // Replay the two gate outlines on their own to isolate them from labels.
    let outlines: Vec<_> = scene
        .into_iter()
        .filter(|op| matches!(op, DrawOp::Path { closed: true, .. }))
        .collect();
    let paths = batcher
        .record(&sink, view, &outlines, RasterMode::Exact)
        .unwrap();
    assert_eq!(paths.textures.len(), 2);
    let [a, b] = &paths.textures[..] else {
        unreachable!()
    };
    assert!(Rc::ptr_eq(&a.bitmap, &b.bitmap));
    assert_eq!(b.dest[0] - a.dest[0], 130.);
    assert!(a.bitmap.rgba.pixels().any(|p| p[3] > 0));
    assert_eq!(f.textures.last().unwrap().dest, [300., 120., 312., 128.]);
}

#[test]
fn fallback_tiles_match_cpu_straight_rgba_and_separate_paint_keys() {
    let sink = SceneSink::new(1.);
    let view = rect(-10., -10., 64., 64.);
    let mut batcher = GpuBatcher::new();
    let color = Rgba8::new(255, 0, 0, 128);
    let stroke = Stroke::new(2., color);
    let dashed = Stroke {
        dash: Some(DashPattern::Error),
        ..stroke
    };
    let line = |stroke| DrawOp::Line {
        points: [PointF::new(4., 7.), PointF::new(40., 7.)],
        stroke,
    };
    let triangle = vec![PointF::ZERO, PointF::new(20., 0.), PointF::new(10., 20.)];
    let ops = [
        line(dashed),
        line(Stroke {
            dash: Some(DashPattern::WidthMismatch),
            ..dashed
        }),
        line(Stroke {
            width: 3.,
            ..dashed
        }),
        line(Stroke {
            color: Rgba8::WHITE,
            ..dashed
        }),
        DrawOp::Rect {
            rect: rect(4., 4., 18., 15.),
            radius: 3.,
            fill: Rgba8::TRANSPARENT,
            stroke: dashed,
        },
        DrawOp::Rect {
            rect: rect(4., 4., 2., 15.),
            radius: 0.,
            fill: Rgba8::TRANSPARENT,
            stroke: Stroke {
                placement: Placement::Inside,
                ..stroke
            },
        },
        DrawOp::Circle {
            center: PointF::new(20., 20.),
            radius: 8.,
            fill: Rgba8::TRANSPARENT,
            stroke: dashed,
        },
        DrawOp::Ellipse {
            center: PointF::new(20., 20.),
            radii: Vec2F::new(10., 6.),
            fill: color,
            stroke: Stroke::default(),
        },
        DrawOp::line(triangle.clone(), stroke),
        DrawOp::convex_polygon(triangle.clone(), color, Stroke::default()),
        DrawOp::Triangles {
            points: triangle,
            indices: vec![[0, 1, 2]],
            fill: color,
        },
    ];
    for op in &ops {
        let scene = std::slice::from_ref(op);
        let frame = batcher
            .record(&sink, view, scene, RasterMode::Exact)
            .unwrap();
        assert_eq!(frame.draws, [DrawBatch::Clip(0), DrawBatch::Texture(0)]);
        let quad = &frame.textures[0];
        let mut actual = image::RgbaImage::new(frame.width, frame.height);
        image::imageops::replace(
            &mut actual,
            &quad.bitmap.rgba,
            quad.dest[0] as i64,
            quad.dest[1] as i64,
        );
        let expected = cpu::render(&sink, view, scene).unwrap().take_demultiplied();
        assert!(actual.pixels().any(|p| p[3] != 0));
        assert_eq!(
            actual
                .as_raw()
                .iter()
                .zip(expected)
                .position(|(&a, b)| a != b),
            None,
            "{op:?}"
        );
    }
    // Convex and Triangles produced the same closed path. Other styles differ.
    assert_eq!((batcher.stats().hits, batcher.stats().misses), (1, 10));
    sink.set_scale(2.);
    batcher
        .record(&sink, view, &ops[..1], RasterMode::Exact)
        .unwrap();
    assert_eq!(batcher.stats().misses, 11);
}

#[test]
fn large_paths_only_allocate_the_visible_crop_and_preserve_dash_phase() {
    let view = rect(0., 0., 40., 16.);
    let sink = SceneSink::new(1.);
    let mut batcher = GpuBatcher::new();
    let scene = [DrawOp::Line {
        points: [PointF::new(-20001., 8.), PointF::new(20000., 8.)],
        stroke: Stroke {
            dash: Some(DashPattern::Error),
            ..Stroke::new(2., Rgba8::WHITE)
        },
    }];
    for x in [0., 3.] {
        let viewport = view.translate(Vec2F::X * x);
        let frame = batcher
            .record(&sink, viewport, &scene, RasterMode::Exact)
            .unwrap();
        let quad = &frame.textures[0];
        assert_eq!(quad.bitmap.rgba.width(), 40);
        assert_eq!(quad.dest[0], 0.);
        for column in 0..40 {
            let p = quad.bitmap.rgba.get_pixel(column, 8 - quad.dest[1] as u32);
            assert_eq!(p[3] != 0, (20001 + x as u32 + column) % 8 < 5);
        }
    }
    assert_eq!(batcher.stats().misses, 2);
}

#[test]
fn path_lru_evicts_by_count_and_bytes_and_clears_without_invalidating_frames() {
    let sink = SceneSink::new(1.);
    let mut batcher = GpuBatcher::new();
    let view = rect(0., 0., 1200., 1200.);
    let triangle = |i: u16, side| {
        DrawOp::convex_polygon(
            vec![PointF::ZERO, PointF::new(side, 0.), PointF::new(side, side)],
            Rgba8::from_rgb(i as u8, (i >> 8) as u8, 0),
            Stroke::default(),
        )
    };
    let scene: Vec<_> = (0..=2048).map(|i| triangle(i, 4.)).collect();
    let frame = batcher
        .record(&sink, view, &scene, RasterMode::Exact)
        .unwrap();
    assert_eq!(batcher.stats().entries, 2048);
    assert_eq!(Rc::strong_count(&frame.textures[0].bitmap), 1);
    assert_eq!(Rc::strong_count(&frame.textures[1].bitmap), 2);
    batcher.clear_circuit_caches();
    assert_eq!(batcher.stats(), PathCacheStats::default());
    assert_eq!(Rc::strong_count(&frame.textures[1].bitmap), 1);

    let large: Vec<_> = (0..4).map(|i| triangle(i, 1050.)).collect();
    let frame = batcher
        .record(&sink, view, &large, RasterMode::Exact)
        .unwrap();
    assert_eq!(batcher.stats().entries, 3);
    assert!(batcher.stats().bytes <= 32 * 1024 * 1024);
    assert_eq!(Rc::strong_count(&frame.textures[0].bitmap), 1);
    batcher.clear_caches();
    assert_eq!(batcher.stats(), PathCacheStats::default());
    assert_eq!(
        frame.textures[3].bitmap.rgba.get_pixel(100, 50).0,
        [3, 0, 0, 255]
    );
}

#[test]
fn live_slots_follow_projection_identity_and_reject_dash_transitions() {
    use slew_editor::{
        SignalTone, SignalView, SimulationView,
        scene::LiveInk,
        simulation::{SignalMap, SignalSource},
    };
    struct Source(SignalTone);
    impl SignalSource for Source {
        fn signal(&self, _: usize) -> &Arc<SignalView> {
            panic!("unlabelled wire requested formatted text")
        }
        fn style(&self, i: usize) -> (SignalTone, bool) {
            assert_eq!(i, 7);
            (self.0, false)
        }
    }
    let wires = Arc::new(HashMap::from([(1, 7)]));
    let ports = Arc::new(HashMap::new());
    let snapshot = |tone| SimulationView {
        wires: SignalMap::shared(wires.clone(), Arc::new(Source(tone))),
        ports: SignalMap::shared(ports.clone(), Arc::new(Source(tone))),
        ..Default::default()
    };
    let sink = SceneSink::new(1.);
    let mut b = GpuBatcher::new();
    let mut f = GpuFrame::default();
    let theme = sink.theme(&Settings::default());
    let view = snapshot(SignalTone::Low);
    let mut plan = LivePlan::new(&view, rect(0., 0., 30., 20.), false, theme).unwrap();
    plan.begin(
        &sink,
        LiveInk::Wire {
            id: 1,
            highlighted: false,
        },
    );
    sink.emit(DrawOp::Line {
        points: [PointF::ZERO, PointF::new(20., 0.)],
        stroke: Stroke::new(1.8, theme.signals.ink(SignalTone::Low)),
    });
    plan.end(&sink);
    plan.record(&mut b, &sink, &view, &sink.take(), &[], &mut f)
        .unwrap();
    let low = f.shapes.clone();
    assert!(
        plan.patch(&mut b, &sink, &snapshot(SignalTone::High), &mut f)
            .unwrap()
    );
    assert_eq!(f.shapes[0].stroke_width, 4.5);
    assert_eq!(f.shapes[1].stroke_width, 2.);
    assert!(plan.patch(&mut b, &sink, &view, &mut f).unwrap());
    assert_eq!(f.shapes, low);
    let mut remapped = snapshot(SignalTone::Low);
    remapped.wires = SignalMap::shared(
        Arc::new(HashMap::from([(1, 13)])),
        Arc::new(Source(SignalTone::High)),
    );
    assert!(!plan.patch(&mut b, &sink, &remapped, &mut f).unwrap());
    assert!(
        !plan
            .patch(&mut b, &sink, &snapshot(SignalTone::Error), &mut f)
            .unwrap()
    );
}
