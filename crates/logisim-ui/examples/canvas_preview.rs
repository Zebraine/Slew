//! cargo run -p logisim-ui --example canvas_preview -- examples/agent/counter.lrs NEW.png
//! A disposable preview. Dispatch native GPUI events only to this window,
//! publish two real simulator snapshots, export and close automatically.
use gpui::Focusable;
#[path = "../src/support.rs"]
mod support;
use gpui::{
    App, Bounds, Context, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput,
    ScrollDelta, ScrollEvent, Window, WindowBounds, WindowOptions, point, prelude::*, px, size,
};
use logisim_core::Kind;
use logisim_editor::{PointF, SimulationAction, bounds, editor::Tool};
use logisim_ui::{
    CanvasModel, CircuitCanvasView, GpuiCanvasSink, SnapshotSender, application, export,
};
use std::{io::Write, path::PathBuf, sync::mpsc, thread, time::Duration};

fn main() {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let path = args.next().expect("input project");
    let output = args.next().expect("new PNG path");
    let (project, plugins) = support::load(&path).unwrap();
    let mut model = CanvasModel::new(project.clone(), Default::default());
    model.libraries = plugins.libraries().collect();
    model.editor.set_tool(Tool::Poke);
    let (publish, receiver) = mpsc::channel::<SnapshotSender>();
    let (tx, rx) = mpsc::channel::<Vec<SimulationAction>>();
    let worker = thread::spawn(move || {
        let mut sim = support::simulation(&project, plugins);
        let Ok(sender) = receiver.recv() else {
            return false;
        };
        sender.publish(support::snapshot(&project, &mut sim));
        let Ok(actions) = rx.recv() else { return false };
        assert!(!actions.is_empty(), "poke missed the component");
        println!("ordered actions {actions:?}");
        for action in actions {
            match action {
                SimulationAction::ToggleInput { id, bit } => sim.toggle_input(id, bit),
                SimulationAction::PokeClock { id } => sim.poke_clock(&[], id),
                SimulationAction::PressButton { id } => sim.set_button(&[], id, true),
                SimulationAction::ReleaseButtons => sim.release_buttons(),
                other => panic!("unexpected action {other:?}"),
            }
            sim.advance(100_000);
        }
        sender.publish(support::snapshot(&project, &mut sim))
    });
    let (done, completed) = mpsc::channel();
    application().run(move |cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1080.), px(720.)),
                cx,
            ))),
            ..Default::default()
        };
        let open = cx.open_window(options, move |w, cx| {
            w.set_window_title("Logisim GPUI canvas preview");
            let model = cx.new(|cx| {
                publish.send(model.snapshots(cx)).unwrap();
                model
            });
            cx.new(|cx| {
                let view = CircuitCanvasView::new(model, w, cx);
                w.focus(&view.focus_handle(cx), cx);
                schedule(w, cx, tx, done, output);
                view
            })
        });
        cx.spawn(async move |_| {
            open.await.unwrap();
        })
        .detach();
        cx.activate(true);
    });
    assert!(worker.join().unwrap());
    completed
        .try_recv()
        .expect("window closed before the probe finished");
    println!("window closed and simulation joined");
}

fn click(w: &mut Window, cx: &mut App, p: PointF, button: MouseButton, pan: bool) {
    let mut position = point(px(p.x), px(p.y));
    w.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            ..Default::default()
        }),
        cx,
    );
    w.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            button,
            position,
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
    if pan {
        position.x += px(16.);
        position.y += px(12.);
        w.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                pressed_button: Some(button),
                ..Default::default()
            }),
            cx,
        );
    }
    w.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            button,
            position,
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
}

fn exercise(
    view: &gpui::Entity<CircuitCanvasView>,
    w: &mut Window,
    cx: &mut App,
) -> Vec<SimulationAction> {
    let model = view.read(cx).model.clone();
    let before = view.read(cx).viewport();
    println!(
        "{} scale={} GPU={:?}",
        cx.compositor_name(),
        w.scale_factor(),
        w.gpu_specs()
    );
    let center = before.rect.min + before.rect.size() * 0.12;
    click(w, cx, center, MouseButton::Middle, true);
    let pan = view.read(cx).viewport();
    assert_ne!(pan.camera.offset, before.camera.offset);
    w.dispatch_event(
        PlatformInput::Scroll(ScrollEvent {
            position: point(px(center.x), px(center.y)),
            delta: ScrollDelta::Lines(point(0., 1.)),
            ..Default::default()
        }),
        cx,
    );
    let after = view.read(cx).viewport();
    assert!(after.camera.zoom > before.camera.zoom);
    let editor = &model.read(cx).editor;
    let sim = &editor.simulation.view;
    println!(
        "pan={:?} zoom={:.3}->{:.3} wires={} graphics={}",
        pan.camera.offset - before.camera.offset,
        before.camera.zoom,
        after.camera.zoom,
        sim.wires.len(),
        sim.plugin_graphics.len()
    );
    let target = editor
        .session
        .circuit
        .components
        .iter()
        .find_map(|c| {
            let p = bounds::bounds(c).center();
            let screen = after.screen_vec(p.to_vec());
            ((c.kind == Kind::Button
                || sim.clocks.contains(&c.id)
                || sim.inputs.get(&c.id).is_some_and(|v| v.bits == 1))
                && after.rect.shrink(2.).contains(screen)
                && editor.hit(p.to_vec(), 7. / after.camera.zoom) == Some(c.id))
            .then_some(screen)
        })
        .expect("visible poke target");
    click(w, cx, target, MouseButton::Left, false);
    model.update(cx, |m, cx| {
        m.editor.simulation.view.awaiting_snapshot = true;
        cx.notify();
        std::mem::take(&mut m.editor.simulation.actions)
    })
}

fn schedule(
    w: &Window,
    cx: &mut Context<CircuitCanvasView>,
    tx: mpsc::Sender<Vec<SimulationAction>>,
    done: mpsc::Sender<()>,
    output: PathBuf,
) {
    cx.spawn_in(w, async move |weak, cx| {
        let mut initial = None;
        for _ in 0..100 {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let finished = cx
                .update(|w, cx| {
                    let view = weak.upgrade().unwrap();
                    let v = view.read(cx);
                    let m = v.model.read(cx);
                    if m.editor.simulation.view.awaiting_snapshot || v.painted_frames() == 0 {
                        return false;
                    }
                    let Some(count) = initial else {
                        initial = Some(v.painted_frames());
                        tx.send(exercise(&view, w, cx)).unwrap();
                        return false;
                    };
                    if v.painted_frames() <= count {
                        return false;
                    }
                    let viewport = v.viewport();
                    let sink = GpuiCanvasSink::new(w.scale_factor());
                    sink.circuit(&m.editor, &m.settings, viewport, None);
                    let bytes = export::png(&sink, viewport.rect, &sink.take()).unwrap();
                    let image =
                        image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                            .unwrap();
                    std::fs::File::create_new(&output)
                        .unwrap()
                        .write_all(&bytes)
                        .unwrap();
                    println!(
                        "paints={} steps={} PNG={}x{} {} bytes",
                        v.painted_frames(),
                        m.editor.simulation.view.steps,
                        image.width(),
                        image.height(),
                        bytes.len()
                    );
                    done.send(()).unwrap();
                    w.remove_window();
                    true
                })
                .unwrap();
            if finished {
                return;
            }
        }
        panic!("canvas or simulation did not respond")
    })
    .detach();
}
