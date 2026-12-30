use super::*;
use slew_core::{Component, Kind, Point};

#[test]
fn measured_content_includes_labels_and_negative_wire_endpoints() {
    let mut project = Project::default();
    let circuit = &mut project.main_circuit_mut().circuit;
    circuit.add_wire(Point::new(-150, 0), Point::new(0, 0));
    let mut pin = Component::new(Kind::Pin, Point::ZERO);
    pin.label_facing = slew_core::Facing::East;
    pin.label = "a wide input label for the export".into();
    circuit.add_component(pin);
    let image = render_project_png(&project, None, &RenderOptions::default()).unwrap();
    assert!(image.viewport.left() <= -190.);
    assert!(image.viewport.right() > 180.);
    let decoded = image::load_from_memory(&image.png).unwrap().into_rgba8();
    assert_eq!(decoded.dimensions(), (image.width, image.height));
    assert!(decoded.pixels().any(|p| p != decoded.get_pixel(0, 0)));
}

#[test]
fn fixed_pixels_and_logical_crops_survive_fractional_scale() {
    let project = Project::default();
    let mut options = RenderOptions {
        scale: 1.3,
        width: Some(311),
        height: Some(177),
        ..Default::default()
    };
    let image = render_project_png(&project, None, &options).unwrap();
    assert_eq!(
        image::load_from_memory(&image.png)
            .unwrap()
            .into_rgba8()
            .dimensions(),
        (311, 177)
    );
    options.width = None;
    options.height = None;
    options.viewport = Some(RectF::from_min_size(
        PointF::new(-45., 73.),
        Vec2F::new(120., 100.),
    ));
    let image = render_project_png(&project, None, &options).unwrap();
    assert_eq!(Some(image.viewport), options.viewport);
    assert_eq!((image.width, image.height), (156, 130));
}

#[test]
fn invalid_frames_are_rejected_before_allocation() {
    let options = RenderOptions::default();
    for invalid in [
        RenderOptions {
            world_bounds: Some(RectF::EMPTY),
            ..options.clone()
        },
        RenderOptions {
            world_bounds: Some(RectF::default()),
            viewport: Some(RectF::from_min_size(PointF::ZERO, Vec2F::splat(20.))),
            ..options.clone()
        },
        RenderOptions {
            scale: f32::NAN,
            ..options.clone()
        },
        RenderOptions {
            scale: 8.01,
            ..options.clone()
        },
        RenderOptions {
            zoom: Some(0.),
            ..options.clone()
        },
        RenderOptions {
            padding: -1.,
            ..options.clone()
        },
        RenderOptions {
            viewport: Some(RectF::EMPTY),
            ..options.clone()
        },
        RenderOptions {
            width: Some(0),
            ..options.clone()
        },
        RenderOptions {
            width: Some(8192),
            height: Some(8192),
            ..options.clone()
        },
        RenderOptions {
            circuit: Some(54321),
            ..options
        },
    ] {
        assert!(render_project_png(&Project::default(), None, &invalid).is_err());
    }
}

#[test]
fn world_crop_uses_pixel_edges_and_never_refits_the_sheet() {
    let mut project = Project::default();
    project
        .main_circuit_mut()
        .circuit
        .add_wire(Point::new(-500, 0), Point::new(500, 0));
    let crop = RectF::from_min_max(PointF::new(-40., -10.), PointF::new(20., 10.));
    let mut options = RenderOptions {
        world_bounds: Some(crop),
        padding: 5.,
        zoom: Some(2.),
        scale: 1.5,
        ..Default::default()
    };
    let image = render_project_png(&project, None, &options).unwrap();
    assert_eq!((image.width, image.height), (210, 90));
    assert_eq!(image.world_viewport, crop.expand(5.));
    options.world_bounds = None;
    options.viewport = Some(RectF::from_min_size(
        PointF::new(-10., 20.),
        Vec2F::splat(7.9),
    ));
    let image = render_project_png(&project, None, &options).unwrap();
    assert_eq!(
        image.world_viewport,
        RectF::from_min_size(PointF::new(-5., 10.), Vec2F::splat(4.))
    );
}

#[test]
fn world_overlays_paint_over_ink_with_theme_specific_badges() {
    let mut project = Project::default();
    project
        .main_circuit_mut()
        .circuit
        .add_wire(Point::new(100, -40), Point::new(200, -40));
    let crop = RectF::from_min_max(PointF::new(100., -100.), PointF::new(200., 0.));
    let mut colors = Vec::new();
    for theme in [ThemeMode::Light, ThemeMode::Dark] {
        let mut options = RenderOptions {
            world_bounds: Some(crop),
            padding: 0.,
            zoom: Some(2.),
            theme,
            show_grid: false,
            ..Default::default()
        };
        let fonts = Fonts::default();
        let render = |options: &RenderOptions| {
            let image =
                render_project_png_with_fonts(&project, None, options, fonts.clone()).unwrap();
            assert_eq!(image.world_viewport, crop);
            image::load_from_memory(&image.png).unwrap().into_rgba8()
        };
        let plain = render(&options);
        options.overlays = vec![
            Overlay::Segment {
                from: PointF::new(110., -40.),
                to: PointF::new(190., -40.),
                style: OverlayStyle::Net,
            },
            Overlay::Box {
                bounds: RectF::from_min_max(PointF::new(110., -70.), PointF::new(160., -50.)),
                label: Some("reserve".into()),
                style: OverlayStyle::Keepout,
            },
            Overlay::Point {
                at: PointF::new(140., -15.),
                radius: 5.,
                style: OverlayStyle::Error,
                label: Some("pin".into()),
            },
        ];
        let bounds = overlay_bounds(&options.overlays, fonts.clone()).unwrap();
        assert!(bounds.top() < -80. && crop.contains_rect(bounds));
        let annotated = render(&options);
        for point in [(100, 120), (20, 80), (40, 80), (90, 170)] {
            assert_ne!(annotated[point], plain[point]);
        }
        assert_eq!(annotated[(0, 0)], plain[(0, 0)]);
        colors.push(annotated[(20, 80)]);
        for item in &mut options.overlays {
            if let Overlay::Box { label, .. } | Overlay::Point { label, .. } = item {
                *label = None;
            }
        }
        let without_labels = render(&options);
        assert!((0..55).any(|y| (20..160).any(|x| annotated[(x, y)] != without_labels[(x, y)])));
        assert!((128..160).any(|y| (90..180).any(|x| annotated[(x, y)] != without_labels[(x, y)])));
    }
    assert_ne!(colors[0], colors[1]);
}

#[test]
fn b3_final_crop_measures_marker_strokes_and_badges_independently() {
    let options = RenderOptions {
        world_bounds: Some(RectF::from_min_max(
            PointF::new(100., -100.),
            PointF::new(200., 0.),
        )),
        padding: 0.,
        scale: 1.25,
        zoom: Some(0.4),
        overlays: vec![
            Overlay::Point {
                at: PointF::new(94., -40.),
                radius: 1.,
                style: OverlayStyle::Error,
                label: None,
            },
            Overlay::Box {
                bounds: RectF::from_min_max(PointF::new(180., -95.), PointF::new(195., -85.)),
                style: OverlayStyle::Keepout,
                label: Some("caption".into()),
            },
            Overlay::Segment {
                from: PointF::new(80., -40.),
                to: PointF::new(90., -40.),
                style: OverlayStyle::Net,
            },
        ],
        ..Default::default()
    };
    let image = render_project_png(&Project::default(), None, &options).unwrap();
    // The point's minimum pixel radius reaches inside the crop at this zoom.
    assert_eq!(image.visible_overlays, [true, true, false]);
    assert_eq!(image.clipped_captions, 1);
}

#[test]
fn counts_all_rotated_plugin_text_intersections_beyond_sample_limits() {
    use slew_core::{Facing, plugin::api};
    let mut project = Project::default();
    let circuit = &mut project.main_circuit_mut().circuit;
    let tool = api::Tool {
        id: "display".into(),
        name: "Display".into(),
        properties: vec![],
        ports: vec![],
        actions: vec![],
        bounds: [[0, 0], [100, 30]],
        graphics: vec![],
    };
    let mut component = Component::from_plugin(
        api::Component {
            plugin: "test.scene".into(),
            version: "1".into(),
            properties: Default::default(),
            tool,
        },
        Point::new(100, 100),
    );
    component.facing = Facing::South;
    let id = circuit.add_component(component);
    let mut view = SimulationView::default();
    let label = api::Shape::Text {
        at: [10, 10],
        text: "Repeated".into(),
        size: 12,
        color: [0, 0, 0, 255],
    };
    view.plugin_graphics.insert(id, vec![label; 65].into());
    circuit.add_wire(Point::new(0, 130), Point::new(200, 130));
    let options = RenderOptions {
        inspect_visuals: true,
        show_values: false,
        ..Default::default()
    };
    let report = render_project_png(&project, Some(&view), &options)
        .unwrap()
        .visual_inspection
        .unwrap();
    assert_eq!(report.text_count, 65);
    assert_eq!(report.text_overlap_count, 65 * 64 / 2);
    assert_eq!(report.wire_text_collision_count, 65);
    assert_eq!(report.text_overlaps.len(), 64);
    assert_eq!(report.wire_text_collisions.len(), 64);
    assert!(report.truncated);
    let hit = &report.wire_text_collisions[0];
    assert_eq!(hit.text, "Repeated");
    assert!(hit.bounds.height() > hit.bounds.width());
    assert_eq!(hit.segment.min.y, 130.);
}

#[test]
fn frame_underlay_preserves_wire_and_component_ink_and_uses_measured_badge() {
    let mut p = Project::default();
    let c = &mut p.main_circuit_mut().circuit;
    c.add_wire(Point::new(10, 100), Point::new(270, 100));
    c.add_component(Component::new(Kind::Pin, Point::new(140, 145)));
    let render = |project: &Project| {
        let options = RenderOptions {
            viewport: Some(RectF::from_min_size(PointF::ZERO, Vec2F::new(280., 240.))),
            show_grid: false,
            ..Default::default()
        };
        let image = render_project_png(project, None, &options).unwrap();
        image::load_from_memory(&image.png).unwrap().into_rgba8()
    };
    let original = render(&p);
    let mut frame = Component::new(Kind::Frame, Point::new(40, 60));
    frame.label = "Registers".into();
    p.main_circuit_mut().circuit.add_component(frame);
    let tinted = render(&p);
    let background = original.get_pixel(80, 80);
    let blue = image::Rgba([23, 88, 203, 255]);
    assert_ne!(tinted.get_pixel(80, 80), background);
    assert_ne!(tinted.get_pixel(80, 80), &blue);
    assert_eq!(tinted.get_pixel(40, 80), &blue);
    assert!((35..57).any(|y| tinted.get_pixel(44, y) == &blue));
    p.main_circuit_mut().circuit.components[1].frame.fill_alpha = 255;
    let solid = render(&p);
    assert_eq!(solid.get_pixel(80, 80), &blue);
    assert_ne!(solid.get_pixel(80, 100), &blue);
    assert_eq!(solid.get_pixel(140, 145), original.get_pixel(140, 145));
    let c = &mut p.main_circuit_mut().circuit.components[1];
    c.frame.fill_alpha = 0;
    c.label.clear();
    let outline = render(&p);
    for xy in [(80, 80), (44, 48), (80, 100), (140, 145)] {
        assert_eq!(outline[xy], original[xy]);
    }
}

#[test]
fn static_labels_follow_full_detail_hex_rows_and_frame_pills_without_replay() {
    use slew_core::Facing;
    use slew_editor::scene::{CanvasSink, DrawOp};
    let sink = SceneSink::new(1.);
    let view = Viewport {
        camera: Camera {
            offset: Vec2F::ZERO,
            zoom: 1.,
        },
        rect: RectF::from_min_size(PointF::ZERO, Vec2F::splat(8000.)),
    };
    let painter = sink.painter(view.rect, &Settings::default());
    let mut fonts = std::collections::BTreeSet::new();
    for (facing, origin) in [
        (Facing::East, Point::new(6050, 2100)),
        (Facing::North, Point::new(2740, 1560)),
    ] {
        let mut splitter = Component::new(Kind::Splitter, origin);
        splitter.facing = facing;
        splitter.bits = 32;
        splitter.splitter.fanout = 8;
        splitter.splitter.distribute(32, false);
        let labels = sink.measure_static_labels(&splitter, &mut fonts).unwrap();
        assert_eq!(labels.len(), if facing == Facing::North { 16 } else { 8 });
        assert!(sink.take().is_empty());
        drawing::component(&painter, &view, &splitter, false, false, None, None);
        let scene = sink.take();
        let actual = scene
            .iter()
            .filter_map(|op| match op {
                DrawOp::Text(t) => Some(t),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(actual.len(), labels.len());
        for (i, (entry, op)) in labels.iter().zip(actual).enumerate() {
            let marker = i >= 8;
            let i = i % 8;
            assert_eq!(entry.label.branch_index, Some(i));
            assert_eq!(entry.label.port_index(), Some(i + 1));
            assert_eq!(
                entry.label.op.text,
                if marker {
                    i.to_string()
                } else {
                    format!("{i}:{}-{}", 4 * i, 4 * i + 3)
                }
            );
            assert_eq!(entry.label.op.anchor, op.anchor);
            assert_eq!(entry.bounds, sink.measure(op).ink);
        }

        let mut frame = Component::new(Kind::Frame, origin);
        frame.label = "Hex digits".into();
        let labels = sink.measure_static_labels(&frame, &mut fonts).unwrap();
        assert_eq!(labels.len(), 1);
        drawing::component(&painter, &view, &frame, false, false, None, None);
        let scene = sink.take();
        assert!(
            scene
                .iter()
                .any(|op| matches!(op,DrawOp::Rect {rect,..} if *rect==labels[0].bounds))
        );
        assert!(
            scene
                .iter()
                .any(|op| matches!(op,DrawOp::Text(t) if sink.measure(t).ink==labels[0].ink))
        );
    }
    assert!(!fonts.is_empty());
}

#[test]
fn static_plugin_ink_respects_rotation_alpha_and_body_clip() {
    use slew_core::{Facing, plugin::api};
    use slew_editor::scene::CanvasSink;
    let component = Component::from_plugin(
        api::Component {
            plugin: "test.clip".into(),
            version: "1".into(),
            properties: Default::default(),
            tool: api::Tool {
                id: "clip".into(),
                name: "Clip".into(),
                ports: vec![],
                actions: vec![],
                properties: vec![],
                bounds: [[0, 0], [40, 30]],
                graphics: [255, 0]
                    .map(|alpha| api::Shape::Text {
                        at: [20, 5],
                        text: "A long label".into(),
                        size: 12,
                        color: [0, 0, 0, alpha],
                    })
                    .into(),
            },
        },
        Point::new(100, 100),
    );
    let sink = SceneSink::new(1.);
    for facing in [Facing::North, Facing::South] {
        let mut c = component.clone();
        c.facing = facing;
        let labels = sink
            .measure_static_labels(&c, &mut Default::default())
            .unwrap();
        assert_eq!(labels.len(), 1);
        let t = &labels[0];
        assert_eq!(t.label.kind, "plugin_text");
        assert!(t.ink.height() < sink.measure(&t.label.op).ink.height());
        assert_eq!(t.ink, t.bounds);
        if facing == Facing::South {
            assert_eq!(t.bounds.bottom(), 142.);
        } else {
            assert_eq!(t.bounds.top(), 58.);
        }
    }
}

#[test]
fn single_digit_display_png_has_clean_segments_even_with_unknown_inputs() {
    use slew_editor::{SignalTone, SignalView};
    use std::sync::Arc;
    let mut project = Project::default();
    let circuit = &mut project.main_circuit_mut().circuit;
    let mut view = SimulationView::default();
    for (kind, at) in [
        (Kind::HexDisplay, Point::new(25, 70)),
        (Kind::SevenSegment, Point::new(75, 10)),
    ] {
        let c = Component::new(kind, at);
        let ports = c.ports().len();
        let id = circuit.add_component(c);
        for i in 0..ports {
            view.ports.insert(
                (id, i),
                Arc::new(SignalView {
                    text: "X".into(),
                    binary: "X".into(),
                    tone: SignalTone::Unknown,
                }),
            );
        }
        view.indicators
            .insert(id, [true, false, false, false, false, false, false, false]);
    }
    let options = RenderOptions {
        scale: 4.,
        viewport: Some(RectF::from_min_size(PointF::ZERO, Vec2F::new(120., 80.))),
        show_grid: false,
        ..Default::default()
    };
    let out = render_project_png(&project, Some(&view), &options).unwrap();
    let pixels = image::load_from_memory(&out.png).unwrap().into_rgba8();
    let bezel = image::Rgba([20, 26, 35, 255]);
    let off = image::Rgba([62, 70, 81, 255]);
    for x in [10, 70] {
        let pixel = |dx: u32, dy: u32| pixels[((x + dx) * 4, (10 + dy) * 4)];
        assert_eq!(pixel(10, 8), off);
        assert_eq!(pixel(20, 30), image::Rgba([240, 0, 0, 255]));
        assert_eq!(pixel(20, 32), bezel);
        assert_eq!(pixel(35, 53), off);
        assert_eq!(pixel(35, 50), bezel);
    }
}

#[test]
fn native_png_renders_live_devices_and_annotation_ink_without_editor_overlays() {
    use slew_core::{BreakpointMode, CalloutArrow, CalloutElbow};
    let mut p = Project::default();
    let c = &mut p.main_circuit_mut().circuit;
    c.add_component(Component::new(Kind::BitSlice, Point::new(60, 40)));
    c.add_component(Component::new(Kind::ReductionGate, Point::new(130, 40)));
    let pulse = c.add_component(Component::new(Kind::ResetPulse, Point::new(180, 40)));
    let mut stop = Component::new(Kind::Breakpoint, Point::new(210, 40));
    stop.breakpoint.mode = BreakpointMode::AssertEqual;
    let stop = c.add_component(stop);
    let bar = c.add_component(Component::new(Kind::LedBar, Point::new(270, 40)));
    let mut display = Component::new(Kind::HexDisplay, Point::new(35, 150));
    display.io.set_hex_digits(8);
    display.io.hex_show_dp = true;
    let hex = c.add_component(display);
    let mut callout = Component::new(Kind::Callout, Point::new(30, 220));
    callout.label = "Address bus".into();
    callout.callout.dx = 170;
    callout.callout.dy = -50;
    callout.callout.elbow = CalloutElbow::Hv;
    callout.callout.arrow = CalloutArrow::Both;
    let badge = SceneSink::new(1.)
        .measure_static_labels(&callout, &mut Default::default())
        .unwrap()[0]
        .bounds;
    c.add_component(callout);
    let mut v = SimulationView::default();
    v.reset_pulse_remaining.insert(pulse, 1);
    v.active_breakpoints.insert(stop);
    v.led_bar_lights.insert(
        bar,
        vec![true, false, true, false, true, false, true, false],
    );
    v.hex_indicators.insert(
        hex,
        (0..8)
            .map(|i| {
                let mut cell = [false; 8];
                cell[0] = i % 2 == 0;
                cell[7] = i % 2 != 0;
                cell
            })
            .collect(),
    );
    let render = |snapshot| {
        let options = RenderOptions {
            viewport: Some(RectF::from_min_size(PointF::ZERO, Vec2F::new(380., 260.))),
            show_grid: false,
            show_values: false,
            inspect_visuals: true,
            ..Default::default()
        };
        let out = render_project_png(&p, snapshot, &options).unwrap();
        let inspect = out.visual_inspection.unwrap();
        assert_eq!(inspect.text_count, 6);
        assert_eq!(inspect.text_overlap_count, 0, "{:?}", inspect.text_overlaps);
        image::load_from_memory(&out.png).unwrap().into_rgba8()
    };
    let dark = render(None);
    let live = render(Some(&v));
    assert_ne!(dark[(170, 40)], live[(170, 40)]);
    assert_ne!(dark[(225, 17)], live[(225, 17)]);
    let red = image::Rgba([240, 0, 0, 255]);
    for i in 0..8 {
        assert_eq!(live[(275 + 10 * i, 40)] == red, i % 2 == 0);
        assert_eq!(live[(39 + 40 * i, 120)] == red, i % 2 == 0);
        assert_eq!(live[(55 + 40 * i, 143)] == red, i % 2 != 0);
    }
    let blue = image::Rgba([23, 88, 203, 255]);
    // The horizontal leg leaves the top-right corner and the vertical leg ends at the tip.
    let top = badge.top().floor() as u32;
    for xy in [(160, top), (200, (170 + top) / 2), (40, 203)] {
        assert_eq!(live[xy], blue, "{xy:?}");
    }
    let background = live[(0, 0)];
    let wing = badge.right().round() as u32 + 7;
    assert!((top + 3..=top + 5).any(|y| live[(wing, y)] != background));
    assert_eq!(live[(100, 220)], background);
    assert_eq!(live[(200, 210)], background);
    assert_ne!(live[(204, 178)], background);
    assert_eq!(live[(140, 180)], background);
    for center in [40, 110] {
        assert!((center - 10..center + 10).any(|x| (36..44).any(|y| live[(x, y)] != background)));
    }
}

#[test]
fn native_static_text_matches_measured_scene_ink_at_every_orientation() {
    use slew_editor::scene::{CanvasSink, DrawOp};
    let sink = SceneSink::new(1.);
    let mut fonts = std::collections::BTreeSet::new();
    let view = Viewport {
        camera: Camera {
            offset: Vec2F::ZERO,
            zoom: 1.,
        },
        rect: RectF::from_min_size(PointF::ZERO, Vec2F::splat(320.)),
    };
    let painter = sink.painter(view.rect, &Settings::default());
    for kind in [
        Kind::BitSlice,
        Kind::ReductionGate,
        Kind::Breakpoint,
        Kind::Callout,
    ] {
        for facing in slew_core::Facing::ALL {
            let mut c = Component::new(kind, Point::new(120, 120));
            if kind.rotatable() {
                c.facing = facing;
            }
            if kind == Kind::Breakpoint {
                c.breakpoint.mode = slew_core::BreakpointMode::AssertEqual;
            }
            if kind == Kind::Callout {
                c.label = "Tail badge".into();
            }
            let measured = sink.measure_static_labels(&c, &mut fonts).unwrap();
            drawing::component(&painter, &view, &c, false, false, None, None);
            let scene = sink.take();
            let text: Vec<_> = scene
                .iter()
                .filter_map(|o| {
                    if let DrawOp::Text(t) = o {
                        Some(t)
                    } else {
                        None
                    }
                })
                .collect();
            assert_eq!(measured.len(), text.len());
            assert!(!text.is_empty());
            for (item, op) in measured.iter().zip(text) {
                assert_eq!(item.label.op.text, op.text);
                assert_eq!(item.ink, sink.measure(op).ink);
                if kind == Kind::Callout {
                    assert!(
                        scene
                            .iter()
                            .any(|o| matches!(o,DrawOp::Rect{rect,..} if *rect==item.bounds))
                    );
                } else {
                    assert_eq!(item.bounds, item.ink);
                }
            }
        }
    }
}
