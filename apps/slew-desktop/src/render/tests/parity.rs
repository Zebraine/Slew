//! Match the same immutable native editor snapshot on CPU, exact GPU, and
//! cold/warm/patched workbench GPU. Never compare against an unstamped list.
use super::*;
use crate::{LiveScene, Picture, State};
use slew_core::{Appearance, Component, Facing, Geometry, Id, Kind, Paint, Point, plugin::api};
use slew_editor::{
    Camera, SignalTone, SignalView, ThemeMode,
    drawing::Viewport,
    scene::{CanvasSink, DrawOp, PluginRaster, TextMetrics, TextOp},
    simulation::{SignalMap, SignalSource},
};
use slew_render::{
    export::{ExportFrame, ExportScene, OutputSize},
    gpu_batch::GpuFrame,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ops::Range,
    sync::Arc,
};

struct Signals(Vec<Arc<SignalView>>);
impl SignalSource for Signals {
    fn signal(&self, i: usize) -> &Arc<SignalView> {
        &self.0[i]
    }
    fn style(&self, i: usize) -> (SignalTone, bool) {
        let signal = self.signal(i);
        (signal.tone, signal.binary.len() > 1)
    }
}

fn signals(patched: bool) -> Arc<Signals> {
    use SignalTone::*;
    Arc::new(Signals(
        [
            if patched { (High, "1") } else { (Low, "0") },
            (High, "1"),
            (Unknown, "X"),
            (Error, "E"),
            (Bus, "1010"),
        ]
        .into_iter()
        .map(|(tone, binary)| {
            Arc::new(SignalView {
                tone,
                text: binary.into(),
                binary: binary.into(),
            })
        })
        .collect(),
    ))
}

fn fixture(s: &mut State, z: f32, dark: bool) -> (Arc<HashMap<Id, usize>>, Id) {
    let m = &mut s.m;
    m.settings.theme = if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    m.settings.show_grid = true;
    m.settings.show_origin_marker = true;
    m.settings.colors_mut().signal_high = Some([22, 190, 95]);
    m.settings.colors_mut().canvas = Some(if dark { [20, 24, 40] } else { [236, 242, 249] });
    m.settings.colors_mut().grid = Some(if dark { [60, 65, 80] } else { [189, 192, 199] });
    s.view = Viewport {
        camera: Camera {
            offset: Vec2F::new(20., 20.),
            zoom: z,
        },
        rect: RectF::from_min_size(PointF::ZERO, Vec2F::new(512., 352.)),
    };
    let at = |x: f32, y: f32| {
        Point::new(
            ((x - 20.) / z).round() as i32,
            ((y - 20.) / z).round() as i32,
        )
    };
    let editor = &mut m.editor;
    editor.display.show_wire_values = true;
    editor.display.show_connection_markers = true;
    editor.display.dark_artwork_contrast = true;
    let c = &mut editor.session.circuit;
    **c = Default::default();
    editor.session.selection.clear();
    let mut wires = HashMap::new();
    for i in 0..5 {
        let y = 40. + 22. * i as f32;
        let id = c.add_wire(at(32., y), at(192., y)).unwrap();
        wires.insert(id, i);
        if dark && i == 1 {
            editor.session.selection.insert(id);
        }
    }
    let wires = Arc::new(wires);
    let mut label = Component::new(Kind::Text, at(64., 218.));
    label.label = "中文".into();
    label.font.size = 16;
    label.font.bold = true;
    label.font.italic = true;
    c.add_component(label);
    let led = c.add_component(Component::new(Kind::Led, at(300., 74.)));
    let hex = c.add_component(Component::new(Kind::HexDisplay, at(396., 278.)));
    let mut art = Appearance {
        anchor: Point::ZERO,
        facing: Facing::East,
        ports: Default::default(),
        shapes: vec![],
    };
    art.add(
        Geometry::Rect {
            a: Point::ZERO,
            b: Point::new(20, 20),
            radius: 0,
        },
        Paint {
            stroke: Some([0; 3]),
            fill: Some([163, 93, 47]),
            width: 1,
        },
    )
    .unwrap();
    let mut sub = Component::new(Kind::Subcircuit(100), at(266., 198.));
    sub.facing = Facing::South;
    sub.interface.appearance = Some(art);
    c.add_component(sub);
    let view = &mut editor.simulation.view;
    *view = Default::default();
    view.wires = SignalMap::shared(wires.clone(), signals(false));
    view.ports = SignalMap::shared(
        Arc::new(HashMap::from([((led, 0), 1), ((hex, 0), 4)])),
        signals(false),
    );
    view.indicators.insert(led, [true; 8]);
    view.indicators
        .insert(hex, [true, false, true, true, false, true, true, false]);
    let raster = Arc::new(PluginRaster {
        revision: 1,
        width: 2,
        height: 1,
        bounds: [[0, 0], [20, 20]],
        pixels: vec![23, 55, 211, 255, 241, 202, 3, 255],
    });
    for (x, fault) in [(325., false), (478., true)] {
        let mut plugin = Component::from_plugin(
            api::Component {
                plugin: "fixture".into(),
                version: "1".into(),
                properties: Default::default(),
                tool: api::Tool {
                    id: "lcd".into(),
                    name: "LCD".into(),
                    ports: vec![],
                    actions: vec![],
                    properties: vec![],
                    bounds: [[0, 0], [20, 20]],
                    graphics: vec![api::Shape::Rect {
                        min: [0, 0],
                        max: [20, 20],
                        fill: [108, 78, 95, 255],
                        stroke: [30, 35, 40, 255],
                    }],
                },
            },
            at(x, if fault { 300. } else { 153. }),
        );
        plugin.facing = Facing::South;
        let id = c.add_component(plugin);
        view.plugin_rasters.insert(id, raster.clone());
        if fault {
            view.plugin_errors.insert(id, "fault".into());
        }
    }
    (wires, led)
}

// Record the exact command ranges eligible for replacement. Verify each
// stamp's insertion point and ink before expanding it in painter order.
#[derive(Default)]
struct Ranges {
    start: Cell<usize>,
    bodies: RefCell<Vec<Range<usize>>>,
    ops: RefCell<Vec<DrawOp>>,
    sink: Option<SceneSink>,
}
impl CanvasSink for Ranges {
    fn reuse_body(&self, _: Id, _: PointF) -> Option<RectF> {
        self.start.set(self.ops.borrow().len());
        None
    }
    fn finish_body(&self, _: Id, _: PointF) {
        self.bodies
            .borrow_mut()
            .push(self.start.get()..self.ops.borrow().len());
    }
    fn emit(&self, op: DrawOp) {
        self.ops.borrow_mut().push(op)
    }
    fn measure(&self, text: &TextOp) -> TextMetrics {
        self.sink.as_ref().unwrap().measure(text)
    }
}

fn expanded(s: &State, picture: &Picture) -> Vec<DrawOp> {
    let m = &s.m;
    let settings = m.display_settings();
    let policy = slew_editor::scene::RenderPolicy::matched(&settings, picture.scale);
    let ranges = Ranges {
        sink: Some(SceneSink::with_fonts(picture.scale, s.fonts.clone())),
        ..Default::default()
    };
    let sink = ranges.sink.as_ref().unwrap();
    sink.circuit_into(&ranges, &m.editor, &settings, s.view, None, policy);
    let reference = ranges.ops.borrow();
    let bodies = ranges.bodies.borrow();
    assert!(!bodies.is_empty());
    assert_eq!(picture.stamps.len(), bodies.len());
    let mut ops = picture.ops.clone();
    for (stamp, range) in picture.stamps.iter().zip(bodies.iter()) {
        assert!(stamp.texture.rgba.pixels().any(|p| p[3] != 0));
        let offset = ops.len() - picture.ops.len();
        assert_eq!(stamp.index + offset, range.start);
        for op in &reference[range.clone()] {
            assert!(stamp.rect.expand(2.).intersects(op.bounds(sink)));
        }
        ops.splice(
            range.start..range.start,
            reference[range.clone()].iter().cloned(),
        );
    }
    assert_eq!(ops, *reference);
    ops
}

fn retained_frame(
    s: &State,
    live: &mut LiveScene,
    batcher: &mut GpuBatcher,
    scale: f32,
) -> (Picture, slew_render::gpu_batch::LivePlan, GpuFrame) {
    let (picture, plan) = live.record(s, scale, [0., 0., 512. * scale, 352. * scale], true);
    let mut plan = plan.unwrap();
    let mut frame = GpuFrame::default();
    plan.record(
        batcher,
        &live.scene,
        &s.m.editor.simulation.view,
        &picture.ops,
        &picture.stamps,
        &mut frame,
    )
    .unwrap();
    (picture, plan, frame)
}

fn compare(cpu: &[u8], gpu: &[u8], width: usize, case: &str, exact: bool) {
    assert_eq!(cpu.len(), gpu.len());
    let (cpu, gpu) = (cpu.as_chunks::<4>().0, gpu.as_chunks::<4>().0);
    let mut total = 0u64;
    let mut max = 0;
    let mut interior = 0;
    let mut edge_count = 0;
    let mut edge_sum = 0;
    let mut worst = 0;
    for (i, (a, b)) in cpu.iter().zip(gpu).enumerate() {
        assert_eq!((a[3], b[3]), (255, 255));
        let delta = [0, 1, 2].map(|j| a[j].abs_diff(b[j]));
        let peak = *delta.iter().max().unwrap();
        let sum = delta.into_iter().map(u64::from).sum::<u64>();
        total += sum;
        max = max.max(peak);
        let edge = i <= width
            || i + width + 1 >= cpu.len()
            || i % width == 0
            || i % width == width - 1
            || [i - width, i, i + width]
                .into_iter()
                .any(|j| (j - 1..=j + 1).any(|k| cpu[k] != *a || gpu[k] != *b));
        if edge {
            edge_count += 1;
            edge_sum += sum;
        } else if peak > interior {
            interior = peak;
            worst = i;
        }
    }
    let mean = total as f64 / (3. * cpu.len() as f64);
    let edge_mean = edge_sum as f64 / (3. * edge_count as f64);
    eprintln!(
        "wave5 {case} max={max} mean={mean:.5} edge={edge_mean:.5} flat={interior} at={},{} {:?}/{:?}",
        worst % width,
        worst / width,
        cpu[worst],
        gpu[worst]
    );
    // A one-pixel band around either edge includes the resampled Live
    // glyph fringe. Large flat regions receive no aggregate-error allowance.
    assert!(interior <= 1);
    assert!(mean < 0.4 && edge_mean < 2.5);
    assert!(max <= if exact { 160 } else { 225 });
}

fn check_layers(ops: &[DrawOp], sink: &SceneSink, cpu: &[u8], gpu: &[u8], exact: bool) {
    let scale = sink.scale();
    let width = (512. * scale) as usize;
    let (cpu, gpu) = (cpu.as_chunks::<4>().0, gpu.as_chunks::<4>().0);
    let at = |p: PointF| (p.y * scale) as usize * width + (p.x * scale) as usize;
    let close = |a: &[u8; 4], b: &[u8; 4], limit| (0..3).all(|i| a[i].abs_diff(b[i]) <= limit);
    let mut contacts = 0;
    for op in ops {
        let center = match op {
            DrawOp::Circle { center, radius, .. } if matches!(*radius, 2.6 | 3.) => *center,
            DrawOp::Rect {
                rect,
                radius: 0.,
                stroke,
                ..
            } if stroke.width == 0. && rect.width() <= 4.1 && rect.height() <= 4.1 => rect.center(),
            DrawOp::Image(image) => {
                // The two texels of the south-facing LCD must form two rows.
                let bounds = RectF::from_points(image.corners[0], image.corners[2]);
                for (fraction, rgb) in [(0.25, [23, 55, 211]), (0.75, [241, 202, 3])] {
                    let i =
                        at(bounds.min
                            + Vec2F::new(bounds.width() * 0.5, bounds.height() * fraction));
                    assert_eq!(gpu[i][..3], rgb);
                    assert_eq!(gpu[i], cpu[i]);
                }
                continue;
            }
            DrawOp::Text(label) => {
                let ink = sink.label(label, RasterMode::Exact).unwrap();
                let mut checked = 0;
                let mut covered = 0;
                for (rect, tile) in ink.destinations(label, scale) {
                    let first = (rect.min.y * scale).round() as usize * width
                        + (rect.min.x * scale).round() as usize;
                    for (x, y, p) in tile.rgba.enumerate_pixels() {
                        if p[3] < 128 {
                            continue;
                        }
                        let i = first + y as usize * width + x as usize;
                        checked += 1;
                        if exact {
                            assert!(
                                close(&cpu[i], &gpu[i], 2),
                                "{label:?} {:?} {:?}",
                                cpu[i],
                                gpu[i]
                            );
                        }
                        if [i - width, i, i + width]
                            .into_iter()
                            .any(|j| (j - 1..=j + 1).any(|k| close(&gpu[k], &cpu[i], 50)))
                        {
                            covered += 1;
                        }
                    }
                }
                assert!(
                    checked > 0 && covered * 10 >= checked * 8,
                    "missing label {label:?} {covered}/{checked}"
                );
                continue;
            }
            _ => continue,
        };
        let i = at(center);
        assert!(
            close(&cpu[i], &gpu[i], 1),
            "missing contact at {center:?} {:?} {:?}",
            cpu[i],
            gpu[i]
        );
        contacts += 1;
    }
    assert!(contacts >= 10);
}

#[test]
fn physical_match_matrix() {
    let gpu = Gpu::try_with_features(Gpu::instance(), None, gpu::Features::empty()).unwrap();
    let (d, q) = (&gpu.device, &gpu.queue);
    eprintln!(
        "matrix adapter {:?} format {OFFSCREEN_FORMAT:?}",
        d.adapter_info()
    );
    let mut s = State::new(None, None);
    let mut canvas = Canvas::new(d, OFFSCREEN_FORMAT);
    let mut batcher = GpuBatcher::new();
    for (i, z) in [0.2, 0.74, 0.75, 0.8, 1., 4.].into_iter().enumerate() {
        for (j, scale) in [1., 1.25, 2.].into_iter().enumerate() {
            let dark = (i + j) % 2 == 1;
            let (wires, led) = fixture(&mut s, z, dark);
            let case = format!("z={z} d={scale} dark={dark}");
            let mut live = LiveScene::new(scale, s.fonts.clone());
            let (cold, _, frame) = retained_frame(&s, &mut live, &mut batcher, scale);
            let size = [(512. * scale) as u32, (352. * scale) as u32];
            let [w, h] = size;
            let target = RenderTarget::full(w, h);
            assert_eq!([frame.width, frame.height], size);
            canvas.prepare(d, q, &frame, target);
            let initial = readback(&gpu, &canvas, OFFSCREEN_FORMAT, size);
            let (warm, mut plan, mut frame) = retained_frame(&s, &mut live, &mut batcher, scale);
            assert!(cold == warm);
            canvas.prepare(d, q, &frame, target);
            let warm_pixels = readback(&gpu, &canvas, OFFSCREEN_FORMAT, size);
            assert!(initial == warm_pixels);
            let reference = |s: &State, picture: &Picture, pixels: &[u8], label: &str| {
                let scene =
                    ExportScene::capture(&s.m.editor, &s.m.appearance, s.m.display_settings());
                let f = ExportFrame::capture(s.view, OutputSize::new(w, h).unwrap()).unwrap();
                for corner in [s.view.rect.min, s.view.rect.max] {
                    let expected = s.view.world(corner);
                    assert!((expected - f.viewport().world(corner)).length() < 0.001);
                }
                let policy = scene.matched(scale);
                let (sink, ops) = scene.record(f, policy, s.fonts.clone()).unwrap();
                assert_eq!(expanded(s, picture), ops);
                assert_eq!(
                    ops.iter()
                        .filter(|op| matches!(op, DrawOp::Image(_)))
                        .count(),
                    1
                );
                assert!(
                    ops.iter()
                        .any(|op| matches!(op,DrawOp::Text(t) if t.text=="中文"))
                );
                assert!(ops.iter().any(|op| matches!(op, DrawOp::Grid(_))));
                let proof = scene.render(f, policy, s.fonts.clone()).unwrap();
                let cpu = proof.pixels().data();
                check_layers(&ops, &sink, cpu, pixels, false);
                if i == 0 && j == 0 && label == "cold" {
                    let mut families = Default::default();
                    for op in &ops {
                        if let DrawOp::Text(t) = op {
                            sink.measure_with_fonts(t, &mut families).unwrap();
                        }
                    }
                    eprintln!("matrix fonts {families:?}");
                }
                compare(cpu, pixels, w as usize, &format!("{case} {label}"), false);
                let exact = GpuBatcher::new()
                    .record_sized(&sink, s.view.rect, &ops, (w, h), scale, RasterMode::Exact)
                    .unwrap();
                let mut exact_canvas = Canvas::new(d, OFFSCREEN_FORMAT);
                exact_canvas.prepare(d, q, &exact, target);
                let reference = readback(&gpu, &exact_canvas, OFFSCREEN_FORMAT, size);
                check_layers(&ops, &sink, cpu, &reference, true);
                compare(
                    cpu,
                    &reference,
                    w as usize,
                    &format!("{case} {label}-exact"),
                    true,
                );
            };
            reference(&s, &cold, &initial, "cold");
            let view = &mut s.m.editor.simulation.view;
            view.wires = SignalMap::shared(wires, signals(true));
            view.indicators.insert(led, [false; 8]);
            assert!(live.refresh(&mut plan, &s));
            assert!(
                plan.patch(
                    &mut batcher,
                    &live.scene,
                    &s.m.editor.simulation.view,
                    &mut frame
                )
                .unwrap()
            );
            canvas.prepare_tick(d, q, &frame, target, plan.changed_textures());
            let patched = readback(&gpu, &canvas, OFFSCREEN_FORMAT, size);
            assert!(patched != initial);
            let (new, _, rebuilt) = retained_frame(&s, &mut live, &mut batcher, scale);
            canvas.prepare(d, q, &rebuilt, target);
            assert!(patched == readback(&gpu, &canvas, OFFSCREEN_FORMAT, size));
            reference(&s, &new, &patched, "patch");
        }
    }
    *s.m.editor.session.circuit = Default::default();
    s.sync(slew_app::Trigger::Close);
    assert!(s.session.closed());
}
