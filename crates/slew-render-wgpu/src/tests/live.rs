use crate::{
    OffscreenContext,
    support::{self, Case, Scene},
};
use slew_core::{Appearance, Component, Facing, Gate, Geometry, Kind, Paint, Point};
use slew_editor::{
    Camera, Editor, PointF, RectF, Rgba8, Settings, ThemeMode, Vec2F,
    appearance::{AppearanceEditor, Target},
    drawing::{self, CanvasCursor, Viewport},
    editor::{HoverIndex, Tool},
    input::CanvasInput,
    scene::{CanvasSink, DashPattern, DrawOp, Stroke},
};
use slew_render::{SceneSink, text::RasterMode};

#[test]
fn native_live_zooms() -> support::Result<()> {
    let mut gpu = match OffscreenContext::try_new() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("Skipping Live parity: {e}");
            return Ok(());
        }
    };
    for case in [Case::Pipeline, Case::Counter, Case::Lumen] {
        let fixture = case.load()?;
        for zoom in [0.25, 0.5, 1., 1.5, 2.] {
            let name = format!("{}-live-{zoom:.2}x", case.name());
            let m = support::parity_scene(
                &mut gpu,
                fixture.scene(Some(zoom)),
                &name,
                RasterMode::Live,
            )?;
            // CPU uses Exact text. Live snaps to a larger em and resamples.
            // Local filtering errors are tested against glyph coverage separately.
            let (within, mean) = match case {
                Case::Counter => (99.3, 0.14),
                Case::Pipeline if zoom < 1. => (97.8, 0.60),
                Case::Pipeline => (98.7, 0.36),
                Case::Lumen if zoom < 1. => (96., 1.35),
                Case::Lumen => (98.9, 0.24),
                Case::Symbol => unreachable!(),
            };
            assert!(m.within_four >= within && m.mean <= mean, "{name} {m:?}");
        }
    }
    Ok(())
}

fn editing_scene(handles: bool) -> Scene {
    let mut editor: Editor = Editor::default();
    let view = Viewport {
        rect: RectF::from_min_size(PointF::ZERO, Vec2F::new(360., 220.)),
        camera: Camera {
            zoom: 1.,
            offset: Vec2F::ZERO,
        },
    };
    let sink = SceneSink::new(1.5);
    let settings = Settings {
        theme: ThemeMode::Light,
        ..Default::default()
    };
    let painter = sink.painter(view.rect, &settings);
    drawing::background(&painter, &view, true, false);
    if handles {
        let mut appearance = Appearance {
            shapes: vec![],
            ports: Default::default(),
            anchor: Point::new(60, 110),
            facing: Facing::East,
        };
        let id = appearance
            .add(
                Geometry::Poly {
                    points: vec![
                        Point::new(100, 40),
                        Point::new(260, 40),
                        Point::new(310, 110),
                        Point::new(260, 180),
                        Point::new(100, 180),
                    ],
                    closed: true,
                },
                Paint {
                    width: 2,
                    fill: Some([226, 236, 251]),
                    ..Default::default()
                },
            )
            .unwrap();
        let mut ui = AppearanceEditor::default();
        ui.select_target(&mut editor, Target::Shape(id));
        ui.vertex = Some((id, 2));
        drawing::appearance(&painter, &view, &editor, &ui, &appearance, None);
    } else {
        let port = Point::new(90, 70);
        editor
            .session
            .circuit
            .add_component(Component::new(Kind::Pin, port));
        drawing::circuit(
            &painter,
            &view,
            &editor.session.circuit,
            &editor.session.selection,
            &editor.simulation.view,
            &mut Default::default(),
            editor.display,
        );
        let mut index = HoverIndex::default();
        let input = CanvasInput {
            camera: view.camera,
            rect: view.rect,
            hovered: true,
            ..Default::default()
        };
        // Capture several real editor gestures in separate areas of one scene.
        editor.set_tool(Tool::Select);
        let marquee = CanvasInput {
            drag_origin: Some(PointF::new(30., 30.)),
            pointer: Some(PointF::new(140., 110.)),
            ..input
        };
        editor.interact(&marquee, &[]);
        assert!(editor.marquee().is_some());
        drawing::overlays_indexed(&painter, &editor, &marquee, &mut index);

        editor.set_tool(Tool::Wire);
        let wire = CanvasInput {
            drag_origin: Some(PointF::new(210., 140.)),
            pointer: Some(input.screen(port)),
            ..input
        };
        editor.interact(&wire, &[]);
        assert!(matches!(editor.preview_wire(&wire), Some((_, p, _)) if p == port));
        drawing::overlays_indexed(&painter, &editor, &wire, &mut index);

        editor.set_tool(Tool::Place(Kind::Gate(Gate::And)));
        let ghost = CanvasInput {
            pointer: Some(PointF::new(300., 70.)),
            ..input
        };
        assert_eq!(
            drawing::overlays_indexed(&painter, &editor, &ghost, &mut index),
            Some(CanvasCursor::Crosshair)
        );

        let dashed = |dash| Stroke {
            dash: Some(dash),
            ..Stroke::new(2., Rgba8::new(180, 38, 42, 255))
        };
        sink.emit(DrawOp::Line {
            points: [PointF::new(30., 180.), PointF::new(230., 180.)],
            stroke: dashed(DashPattern::WidthMismatch),
        });
        sink.emit(DrawOp::Circle {
            center: PointF::new(290., 165.),
            radius: 30.,
            fill: Rgba8::new(0, 0, 0, 0),
            stroke: dashed(DashPattern::Error),
        });
    }
    let ops = sink.take();
    if handles {
        let handles = ops
            .iter()
            .filter(|op| {
                matches!(op, DrawOp::Rect { rect, fill, .. }
            if rect.size() == Vec2F::splat(7.) && fill.a != 0)
            })
            .count();
        assert_eq!(handles, 5);
    } else {
        assert!(
            ops.iter()
                .any(|op| matches!(op, DrawOp::Circle { radius: 6., center, .. }
            if *center == PointF::new(90., 70.)))
        );
    }
    Scene {
        sink,
        viewport: view.rect,
        ops,
    }
}

#[test]
fn editing_overlays_dashes_and_selected_vertices() -> support::Result<()> {
    let mut gpu = match OffscreenContext::try_new() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("Skipping editing parity: {e}");
            return Ok(());
        }
    };
    for (name, handles) in [("editing-overlays", false), ("appearance-handles", true)] {
        let m = support::parity_scene(&mut gpu, editing_scene(handles), name, RasterMode::Live)?;
        let (within, mean) = if handles { (99.8, 0.04) } else { (99., 0.40) };
        assert!(m.within_four >= within && m.mean <= mean, "{name} {m:?}");
    }
    Ok(())
}
