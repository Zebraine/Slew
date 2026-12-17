//! Read-only host for a disposable editor session. No file request is executed.
//! cargo run -p logisim-ui-gpui --example workbench_preview -- INPUT [--dark-zh] [--smoke]
#[path = "../src/support.rs"]
mod support;
use gpui::{
    App, Bounds, Context, EntityInputHandler, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PlatformInput, Window, WindowBounds, WindowOptions, point,
    prelude::*, px, size,
};
use logisim_editor::{DefaultZoom, Language, Settings, ThemeMode, editor::Tool};
use logisim_ui_gpui::{
    CanvasModel, GpuiWorkspace, SnapshotSender, application, workspace::LayoutTab,
};
use std::{cell::Cell, path::PathBuf, rc::Rc, sync::mpsc, thread, time::Duration};

fn main() {
    let mut args = std::env::args_os().skip(1);
    let path = PathBuf::from(args.next().expect("input circuit"));
    let mut smoke = false;
    let mut settings = Settings {
        default_zoom: DefaultZoom::Fit,
        ..Default::default()
    };
    for arg in args {
        match arg.to_str() {
            Some("--dark-zh") => {
                settings.theme = ThemeMode::Dark;
                settings.language = Language::SimplifiedChinese
            }
            Some("--smoke") => smoke = true,
            _ => panic!("expected --dark-zh or --smoke"),
        }
    }
    let (project, plugins) = support::load(&path).unwrap();
    let mut model = CanvasModel::new(project.clone(), settings);
    model.libraries = plugins.libraries().collect();
    println!(
        "{} {:?} {} circuits={} libraries={}",
        path.display(),
        settings.theme,
        settings.language.code(),
        project.circuits.len(),
        model.libraries.len()
    );
    let (publish, receiver) = mpsc::channel::<SnapshotSender>();
    let worker = thread::spawn(move || {
        let mut sim = support::simulation(&project, plugins);
        if let Ok(sender) = receiver.recv() {
            sender.publish(support::snapshot(&project, &mut sim));
        }
    });
    let (done, completed) = mpsc::channel();
    application().run(move |cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1280.), px(840.)),
                cx,
            ))),
            ..Default::default()
        };
        let open = cx.open_window(options, move |w, cx| {
            w.set_window_title("Logisim GPUI workbench preview");
            let model = cx.new(|cx| {
                publish.send(model.snapshots(cx)).unwrap();
                model
            });
            cx.new(|cx| {
                let mut view = GpuiWorkspace::new(model, w, cx);
                view.document.title = path.file_name().unwrap().to_string_lossy().into();
                view.document.untitled = false;
                if smoke {
                    exercise(w, cx, done)
                }
                view
            })
        });
        cx.spawn(async move |_| {
            open.await.unwrap();
        })
        .detach();
        cx.activate(true);
    });
    worker.join().unwrap();
    if smoke {
        completed.try_recv().expect("smoke did not finish")
    }
    println!("window closed and simulation joined")
}

fn click(w: &mut Window, cx: &mut App, x: f32, y: f32) {
    let position = point(px(x), px(y));
    let button = MouseButton::Left;
    w.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            ..Default::default()
        }),
        cx,
    );
    w.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            position,
            button,
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
    w.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            position,
            button,
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
}
fn key(w: &mut Window, cx: &mut App, key: &'static str) {
    w.dispatch_event(
        PlatformInput::KeyDown(KeyDownEvent {
            keystroke: Keystroke::parse(key).unwrap(),
            is_held: false,
            prefer_character_input: false,
        }),
        cx,
    );
}
fn exercise(w: &mut Window, cx: &mut Context<GpuiWorkspace>, done: mpsc::Sender<()>) {
    let blurred = Rc::new(Cell::new(false));
    let reset = blurred.clone();
    cx.observe_window_activation(w, move |_, w, _| {
        if !w.is_window_active() {
            reset.set(true);
        }
    })
    .detach();
    cx.spawn_in(w, async move |weak, cx| {
        let mut stage = 0;
        let mut last_frame = 0;
        for _ in 0..100 {
            cx.background_executor()
                .timer(Duration::from_millis(240))
                .await;
            let finished = cx
                .update(|w, cx| {
                    let view = weak.upgrade().unwrap();
                    let v = view.read(cx);
                    let m = v.model.read(cx);
                    // A compositor may throttle frames. Never use a previous
                    // layout's hitboxes after a tab, tool or mode change.
                    let paints = v.circuit.read(cx).painted_frames()
                        + v.appearance.read(cx).painted_frames();
                    let frames = if matches!(stage, 3 | 4 | 7 | 8) { 2 } else { 1 };
                    if paints < last_frame + frames || m.editor.simulation.view.awaiting_snapshot {
                        w.on_next_frame(|w, _| w.refresh());
                        return false;
                    }
                    last_frame = paints;
                    // Desktop focus loss dismisses popups and commits fields.
                    // Reopen only the interrupted control before typing.
                    if blurred.replace(false) {
                        stage = match stage {
                            1 | 2 => 0,
                            6 => 5,
                            9 => 8,
                            s => s,
                        };
                    }
                    println!(
                        "stage={stage} frames={paints} tool={:?} tab={:?} canvas={:?}",
                        m.editor.tool,
                        v.layout().tab,
                        v.viewport(cx).rect
                    );
                    match stage {
                        0 => {
                            assert!(v.viewport(cx).rect.width() > 300.);
                            assert!(m.editor.simulation.view.issues.is_empty());
                            click(w, cx, 24., 15.)
                        }
                        1 => key(w, cx, "down"),
                        2 => key(w, cx, "enter"),
                        3 => {
                            assert_eq!(
                                view.update(cx, |v, cx| v.take_requests(cx)).files,
                                [logisim_editor::FileAction::New]
                            );
                            click(w, cx, 78., 55.)
                        }
                        4 => {
                            assert_eq!(m.editor.tool, Tool::Wire);
                            click(w, cx, 230., 127.)
                        }
                        5 => {
                            assert_eq!(v.layout().tab, LayoutTab::Components);
                            key(w, cx, "ctrl-f")
                        }
                        6 => {
                            view.update(cx, |v, cx| {
                                assert!(v.accepts_text_input(w, cx));
                                v.replace_text_in_range(None, "AND", w, cx)
                            });
                            key(w, cx, "enter")
                        }
                        7 => click(w, cx, 134., 227.),
                        8 => {
                            assert!(matches!(m.editor.tool, Tool::Place(_)));
                            // First inspector field below the two title rows.
                            let y = 159.
                                + (f32::from(w.viewport_size().height) - 125.) * v.layout().split;
                            click(w, cx, 195., y)
                        }
                        9 => {
                            view.update(cx, |v, cx| {
                                assert!(
                                    v.accepts_text_input(w, cx),
                                    "inspector label did not focus"
                                );
                                v.replace_and_mark_text_in_range(None, "pin", Some(3..3), w, cx);
                                v.replace_text_in_range(None, "输入 A", w, cx)
                            });
                            key(w, cx, "enter")
                        }
                        10 => {
                            assert_eq!(m.editor.template.label, "输入 A");
                            key(w, cx, "ctrl-shift-n")
                        }
                        11 => {
                            assert!(v.busy());
                            key(w, cx, "ctrl-s");
                            key(w, cx, "escape")
                        }
                        12 => {
                            assert!(!v.busy() && m.file_actions.is_empty());
                            key(w, cx, "ctrl-shift-e")
                        }
                        13 => {
                            assert!(m.editor.session.context.appearance_mode);
                            assert!(v.appearance.read(cx).painted_frames() > 0);
                            key(w, cx, "ctrl-shift-e")
                        }
                        14 => {
                            let mut s = v.settings(cx);
                            s.density = logisim_editor::Density::Compact;
                            s.ui_scale = logisim_editor::UiScale::P150;
                            s.accent = logisim_editor::Accent::Teal;
                            view.update(cx, |v, cx| v.set_settings(s, cx));
                        }
                        _ => {
                            assert!(!m.editor.session.context.appearance_mode);
                            let bytes = v.canvas_png(1., cx).unwrap();
                            println!(
                                "PNG={} bytes, signals={}",
                                bytes.len(),
                                m.editor.simulation.view.wires.len()
                            );
                            done.send(()).unwrap();
                            w.remove_window();
                            return true;
                        }
                    }
                    w.refresh();
                    stage += 1;
                    false
                })
                .unwrap();
            if finished {
                return;
            }
        }
        eprintln!("timed out waiting for stage {stage}");
        let _ = cx.update(|w, _| w.remove_window());
    })
    .detach()
}
