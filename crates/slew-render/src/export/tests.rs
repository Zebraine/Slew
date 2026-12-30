use super::*;
use slew_core::{Component, Facing, Geometry, Paint, Point};
use slew_editor::{SignalTone, SignalView, appearance::Target};
use std::sync::Arc;

fn frame() -> ExportFrame {
    ExportFrame::contain(
        [160., 100.],
        [320., 200.],
        1.,
        OutputSize::new(640, 400).unwrap(),
    )
    .unwrap()
}
fn snapshot(editor: &Editor) -> ExportScene {
    ExportScene::capture(editor, &AppearanceEditor::default(), Settings::default())
}

#[test]
fn sizes_reject_overflow_and_reduce_with_the_original_lock() {
    use SizeError::*;
    assert_eq!(OutputSize::new(0, 1), Err(ZeroDimension));
    assert_eq!(OutputSize::new(1, 0), Err(ZeroDimension));
    assert_eq!(OutputSize::new(u32::MAX, 1), Err(WidthTooLarge));
    assert_eq!(OutputSize::new(1, 32769), Err(HeightTooLarge));
    assert!(OutputSize::new(32768, 1024).is_ok());
    assert!(OutputSize::new(8192, 4096).is_ok());
    assert_eq!(OutputSize::new(8192, 4097), Err(PixelCountTooLarge));
    assert_eq!(OutputSize::max_opposite(8192), Ok(4096));
    assert_eq!(OutputSize::max_opposite(1), Ok(32768));
    assert_eq!(OutputSize::max_opposite(0), Err(ZeroDimension));
    let ratio = Aspect::new(16, 9).unwrap();
    assert_eq!(OutputSize::new(1920, 1080).unwrap().aspect(), ratio);
    assert_eq!(ratio.with_width(8).unwrap().dimensions(), (8, 5));
    assert_eq!(
        ratio.with_long_edge(1024).unwrap().dimensions(),
        (1024, 576)
    );
    assert_eq!(
        Aspect::new(9, 16)
            .unwrap()
            .with_long_edge(2048)
            .unwrap()
            .dimensions(),
        (1152, 2048)
    );
    assert_eq!(ratio.largest_safe(0), Err(ZeroDimension));
    assert_eq!(ratio.height_for_width(65_536), 36_864);
    assert_eq!(ratio.width_for_height(36_864), 65_536);
    assert_eq!(ratio.with_height(5).unwrap().dimensions(), (9, 5));
    assert_eq!(ratio.with_width(1920).unwrap().dimensions(), (1920, 1080));
    assert_eq!(
        Aspect::new(1, u32::MAX).unwrap().with_width(u32::MAX),
        Err(WidthTooLarge)
    );
    for (w, h) in [
        (u32::MAX, u32::MAX),
        (40000, 1),
        (8192, 4097),
        (9000, 16000),
    ] {
        let (x, y) = OutputSize::largest_safe(w, h).unwrap().dimensions();
        let aspect = Aspect::new(w, h).unwrap();
        assert!(x <= w && y <= h);
        assert!(
            if w >= h {
                aspect.with_width(x + 1)
            } else {
                aspect.with_height(y + 1)
            }
            .is_err()
        );
    }
}

#[test]
fn contain_is_reversible_and_gestures_are_anchored_in_reference_space() {
    let initial = frame();
    let square = initial.resized(OutputSize::new(333, 333).unwrap()).unwrap();
    assert_eq!(square.visible_span(), [320., 320.]);
    assert_eq!(square.world_at([0., 0.]), [0., -60.]);
    assert_eq!(square.world_at(square.logical()), [320., 260.]);
    assert_eq!(square.resized(initial.output()).unwrap(), initial);
    assert_eq!(
        square.pan([1., 0.]).unwrap().intent_span(),
        square.visible_span()
    );
    assert_eq!(
        ExportFrame::capture(initial.viewport(), initial.output()).unwrap(),
        initial
    );
    for z in [MIN_ZOOM, 0.74, 1., 4., MAX_ZOOM] {
        let anchor = [73.25, 100.5];
        let zoomed = initial.zoom_at(z, anchor).unwrap();
        for (a, b) in zoomed
            .world_at(anchor)
            .into_iter()
            .zip(initial.world_at(anchor))
        {
            assert!((a - b).abs() < 1e-8);
        }
        let moved = zoomed.pan([z * 10., -z * 5.]).unwrap();
        assert_eq!(
            moved.center(),
            [zoomed.center()[0] - 10., zoomed.center()[1] + 5.]
        );
    }
    let far = initial
        .pan([1_500_000., 0.])
        .unwrap()
        .pan([2., 1.])
        .unwrap();
    assert_eq!(far.viewport().camera.offset.x, 1_500_002.);
    assert_eq!(far.pan([1e10, 0.]), Err(ExportError::PrecisionLoss));
    for z in [f64::NAN, f64::INFINITY, 0., -1., 0.00009, MAX_ZOOM + 0.001] {
        assert_eq!(
            initial.zoom_at(z, [0., 0.]),
            Err(ExportError::InvalidTransform)
        );
    }
}

#[test]
fn fit_includes_rotated_ink_and_centers_empty_tiny_and_huge_regions() {
    let policy = RenderPolicy::default();
    let fonts = Fonts::default();
    let mut editor = Editor::default();
    let empty = snapshot(&editor)
        .fit(frame(), policy, fonts.clone())
        .unwrap();
    assert_eq!(empty.center(), [0., 0.]);
    assert_eq!(empty.zoom(), 0.9);
    for width in [10., 10_000_000.] {
        let bounds = RectF::from_center_size(PointF::new(-50., 200.), Vec2F::new(width, 2.));
        let fit = frame().fit(bounds).unwrap();
        assert_eq!(fit.center(), [-50., 200.]);
        assert_eq!(fit.zoom(), (320. * 0.9 / f64::from(width)).min(MAX_ZOOM));
        if width > 100. {
            assert!(fit.zoom() < MIN_ZOOM);
            assert_eq!(fit.pan([1., 0.]).unwrap().zoom(), fit.zoom());
        }
    }
    // Fit real wires too. The dangling contacts keep fixed screen radii.
    for half_width in [5, 5_000_000] {
        let mut wire = Editor::default();
        wire.session
            .circuit
            .add_wire(Point::new(-half_width, 0), Point::new(half_width, 0))
            .unwrap();
        let scene = snapshot(&wire);
        let fit = scene.fit(frame(), policy, fonts.clone()).unwrap();
        assert_eq!(fit.center(), [0., 0.]);
        let ink = scene
            .bounds_at(
                &SceneSink::with_fonts(fit.density() as f32, fonts.clone()),
                policy,
                fit.zoom() as f32,
            )
            .unwrap();
        assert!(f64::from(ink.width()) / fit.visible_span()[0] <= 0.9001);
    }
    let mut part = Component::new(Kind::Tunnel, Point::new(-200, 500));
    part.label = "中文 rotated label".into();
    part.facing = Facing::North;
    editor.session.circuit.add_component(part);
    let scene = snapshot(&editor);
    let ink = scene.measure_ink_bounds(policy, fonts.clone()).unwrap();
    assert!(ink.height() > 70. && ink.width() < ink.height());
    let fit = scene.fit(frame(), policy, fonts.clone()).unwrap();
    let proof = scene
        .render(
            fit,
            RenderPolicy {
                background: BackgroundMode::Transparent,
                ..policy
            },
            fonts,
        )
        .unwrap();
    let mut rows = proof
        .pixels()
        .data()
        .as_chunks::<{ 4 * 640 }>()
        .0
        .iter()
        .enumerate()
        .filter(|(_, row)| row.iter().any(|v| *v != 0));
    assert!((17..26).contains(&rows.next().unwrap().0));
    assert!((373..383).contains(&rows.next_back().unwrap().0));
}

#[test]
fn png_demultiplies_the_exact_output_once() {
    let mut editor = Editor::default();
    let mut text = Component::new(Kind::Text, Point::new(160, 100));
    text.label = "Proof 简".into();
    text.color_alpha = 129;
    editor.session.circuit.add_component(text);
    let input = snapshot(&editor);
    let size = OutputSize::new(317, 197).unwrap();
    let frame = frame().resized(size).unwrap();
    let fonts = Fonts::default();
    for background in [BackgroundMode::Canvas, BackgroundMode::Transparent] {
        let proof = input
            .render(
                frame,
                RenderPolicy {
                    background,
                    ..Default::default()
                },
                fonts.clone(),
            )
            .unwrap();
        let decoded = image::load_from_memory(&proof.png().unwrap())
            .unwrap()
            .into_rgba8();
        assert_eq!(decoded.dimensions(), size.dimensions());
        for (straight, pixel) in decoded.pixels().zip(proof.pixels().pixels()) {
            let c = pixel.demultiply();
            assert_eq!(straight.0, [c.red(), c.green(), c.blue(), c.alpha()]);
        }
        assert_eq!(
            decoded[(316, 196)][3],
            if background == BackgroundMode::Canvas {
                255
            } else {
                0
            }
        );
        if background == BackgroundMode::Transparent {
            assert!(decoded.pixels().any(|p| (1..=129).contains(&p[3])));
        }
    }
}

#[test]
fn capture_freezes_live_values_and_selection_and_neutral_preserves_the_document() {
    fn is_send_sync<T: Send + Sync>() {}
    is_send_sync::<ExportScene>();
    let mut editor: Editor = Editor::default();
    let circuit = &mut editor.session.circuit;
    let led = circuit.add_component(Component::new(Kind::Led, Point::new(70, 40)));
    let probe = circuit.add_component(Component::new(Kind::Probe, Point::new(240, 40)));
    let mut slider = Component::new(Kind::Slider, Point::new(160, 140));
    slider.bits = 8;
    slider.radix = slew_core::Radix::Unsigned;
    slider.io.slider_value = 3;
    let mut rom = Component::new(Kind::Rom, Point::new(290, 150));
    rom.bits = 8;
    rom.memory.contents.set(0, 0x5C);
    circuit.add_component(rom);
    circuit.add_component(slider);
    let wire = circuit
        .add_wire(Point::new(20, 80), Point::new(300, 80))
        .unwrap();
    let signal = Arc::new(SignalView {
        text: "AB".into(),
        binary: "10101011".into(),
        tone: SignalTone::Bus,
    });
    editor.simulation.view.wires.insert(wire, signal.clone());
    editor.simulation.view.ports.insert((probe, 0), signal);
    editor.simulation.view.indicators.insert(led, [true; 8]);
    editor.session.selection.insert(wire);
    editor.display.show_wire_values = true;
    let captured = snapshot(&editor);
    let fonts = Fonts::default();
    let policy = RenderPolicy::default();
    let record = |policy| captured.record(frame(), policy, fonts.clone()).unwrap().1;
    let on = record(policy);
    assert_eq!(
        on.iter()
            .filter(|op| matches!(op,DrawOp::Text(t) if t.text=="AB"))
            .count(),
        2
    );
    let neutral = RenderPolicy {
        state: StateProjection::Neutral,
        ..policy
    };
    let off = record(neutral);
    assert!(
        !off.iter()
            .any(|op| matches!(op,DrawOp::Text(t) if t.text=="AB"))
    );
    assert!(
        off.iter()
            .any(|op| matches!(op,DrawOp::Text(t) if t.text=="3"))
    );
    assert!(
        off.iter()
            .any(|op| matches!(op,DrawOp::Text(t) if t.text=="5C"))
    );
    assert_ne!(on, record(policy.clean()));
    assert!(editor.session.selection.contains(&wire));
    editor.simulation.view = SimulationView::default();
    editor.session.selection.clear();
    editor.session.circuit.components.clear();
    assert_eq!(on, record(policy));
    // A newer tick preserves the bus width while changing its value.
    let mut newer = captured.simulation.clone();
    let value = Arc::new(SignalView {
        text: "CD".into(),
        binary: "11001101".into(),
        tone: SignalTone::Bus,
    });
    newer.wires.insert(wire, value.clone());
    newer.ports.insert((probe, 0), value);
    let updated = captured.refreshed(&newer);
    assert!(Arc::ptr_eq(&captured.circuit, &updated.circuit));
    assert!(Arc::ptr_eq(&captured.selection, &updated.selection));
    let refreshed = updated.record(frame(), policy, fonts.clone()).unwrap().1;
    assert_eq!(
        refreshed
            .iter()
            .filter(|op| matches!(op,DrawOp::Text(t) if t.text=="CD"))
            .count(),
        2
    );
    assert_eq!(
        off,
        updated.record(frame(), neutral, fonts.clone()).unwrap().1
    );
    let png = |policy| {
        captured
            .render(frame(), policy, fonts.clone())
            .unwrap()
            .png()
            .unwrap()
    };
    assert_ne!(png(policy), png(neutral));
    assert_ne!(png(policy), png(policy.clean()));
}

#[test]
fn match_uses_reference_em_and_contacts_even_when_output_is_enlarged() {
    let mut editor: Editor = Editor::default();
    for size in [12, 16] {
        let mut c = Component::new(Kind::Text, Point::new(100, size as i32 * 10));
        c.font.size = size;
        c.label = format!("font {size}");
        editor.session.circuit.add_component(c);
    }
    editor
        .session
        .circuit
        .add_component(Component::new(Kind::Pin, Point::new(50, 50)));
    let captured = snapshot(&editor);
    let fonts = Fonts::default();
    let tiny = frame().zoom_at(0.2, [0., 0.]).unwrap();
    let matched = RenderPolicy {
        detail: DetailPolicy::Match {
            reference_scale: 1.,
        },
        ..Default::default()
    };
    let ops = |frame, policy| captured.record(frame, policy, fonts.clone()).unwrap().1;
    let compact = ops(tiny, matched);
    assert_eq!(
        compact,
        ops(
            tiny.resized(OutputSize::new(1280, 800).unwrap()).unwrap(),
            matched
        )
    );
    assert!(
        !compact
            .iter()
            .any(|op| matches!(op,DrawOp::Text(t) if t.text=="font 12"))
    );
    assert!(
        compact
            .iter()
            .any(|op| matches!(op,DrawOp::Text(t) if t.text=="font 16" && t.font.size==7.))
    );
    assert!(
        ops(
            tiny,
            RenderPolicy {
                detail: DetailPolicy::Match {
                    reference_scale: 1.25
                },
                ..matched
            }
        )
        .iter()
        .any(|op| matches!(op,DrawOp::Text(t) if t.text=="font 12"))
    );
    let full = ops(tiny, RenderPolicy::default());
    assert!(
        full.iter()
            .any(|op| matches!(op,DrawOp::Circle{radius,..} if *radius==2.6))
    );
    assert!(
        !compact
            .iter()
            .any(|op| matches!(op,DrawOp::Circle{radius,..} if *radius==2.6))
    );
    let png = |policy| {
        captured
            .render(tiny, policy, fonts.clone())
            .unwrap()
            .png()
            .unwrap()
    };
    assert_ne!(png(matched), png(RenderPolicy::default()));
}

#[test]
fn persistent_guides_are_optional_while_appearance_artwork_survives() {
    let mut editor: Editor = Editor::default();
    let mut artwork = Appearance {
        anchor: Point::new(160, 100),
        facing: Facing::East,
        shapes: vec![],
        ports: Default::default(),
    };
    let id = artwork
        .add(
            Geometry::Rect {
                a: Point::new(110, 60),
                b: Point::new(200, 140),
                radius: 0,
            },
            Paint {
                fill: Some([50, 80, 100]),
                ..Default::default()
            },
        )
        .unwrap();
    editor.session.circuit.appearance = Some(artwork);
    editor.session.context.appearance_mode = true;
    let mut ui = AppearanceEditor::default();
    ui.selected.insert(Target::Shape(id));
    let input = ExportScene::capture(&editor, &ui, Settings::default());
    let policy = RenderPolicy::default();
    let render = |policy| input.render(frame(), policy, Fonts::default()).unwrap();
    let guides = render(policy);
    let clean = render(policy.clean());
    assert_ne!(guides.pixels().data(), clean.pixels().data());
    assert_eq!(clean.pixels().pixel(320, 200).unwrap().red(), 50);
    assert_eq!(
        render(RenderPolicy {
            include_appearance_guides: false,
            ..policy
        })
        .pixels()
        .data(),
        clean.pixels().data()
    );
}

#[test]
fn text_budget_failures_and_huge_grid_work_are_bounded() {
    let fonts = Fonts::default();
    let error = |n, size, zoom| {
        let mut editor: Editor = Editor::default();
        let mut c = Component::new(Kind::Text, Point::new(160, 100));
        c.label = "W".repeat(n);
        c.font.size = size;
        editor.session.circuit.add_component(c);
        snapshot(&editor)
            .render(
                frame().zoom_at(zoom, [160., 100.]).unwrap(),
                RenderPolicy::default(),
                fonts.clone(),
            )
            .err()
    };
    assert_eq!(error(262145, 12, 1.), Some(ExportError::LabelBudget));
    assert_eq!(error(1, 64, MAX_ZOOM), Some(ExportError::LabelBudget));
    assert_eq!(error(40, 26, MAX_ZOOM), Some(ExportError::MaskBudget));
    assert_eq!(error(600, 26, MAX_ZOOM), Some(ExportError::GlyphBudget));
    let large = ExportFrame::contain([0.; 2], [1e7; 2], 1., frame().output()).unwrap();
    let proof = snapshot(&Editor::default())
        .render(
            large,
            RenderPolicy {
                show_grid: true,
                ..Default::default()
            },
            fonts,
        )
        .unwrap();
    assert_eq!(proof.pixels().width(), 640);
}

#[test]
fn max_zoom_on_a_small_canvas_keeps_large_bold_labels_in_the_png() {
    let mut editor = Editor::default();
    let mut label = Component::new(Kind::Text, Point::new(160, 100));
    label.label = "Slew 中文".into();
    label.font.size = 16;
    label.font.bold = true;
    editor.session.circuit.add_component(label);
    let scene = snapshot(&editor);
    let policy = RenderPolicy {
        background: BackgroundMode::Transparent,
        show_grid: false,
        show_origin: false,
        ..scene.matched(1.).clean()
    };
    let fonts = Fonts::default();
    for (w, h) in [(1920, 1080), (3840, 2160)] {
        let frame = frame()
            .zoom_at(MAX_ZOOM, [160., 100.])
            .unwrap()
            .resized(OutputSize::new(w, h).unwrap())
            .unwrap();
        let png = scene
            .render(frame, policy, fonts.clone())
            .unwrap()
            .png()
            .unwrap();
        let image = image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!(image.dimensions(), (w, h));
        let ink = image.pixels().filter(|p| p[3] > 200).count();
        assert!(
            ink > (w * h / 25) as usize && ink < (w * h / 2) as usize,
            "{w}x{h}: {ink}"
        );
    }
}
