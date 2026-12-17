//! Read-only host for a disposable editor session. No file request is executed.
//! cargo run -p logisim-ui-gpui --example workbench_preview -- INPUT [--dark-zh] [--smoke]
#[path = "../src/support.rs"]
mod support;
use gpui::{
    App, Bounds, Context, EntityInputHandler, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PlatformInput, Window, WindowBounds, WindowOptions, point,
    prelude::*, px, size,
};
use logisim_core::{Kind, Project, generation::Analysis};
use logisim_editor::{DefaultZoom, Language, Settings, ThemeMode, editor::Tool};
use logisim_editor::{FileAction, settings::registry::Category};
use logisim_ui_gpui::{
    CanvasModel, GpuiWorkspace, SnapshotSender, application, workspace::LayoutTab,
};
use logisim_ui_gpui::{
    Dialog,
    dialogs::{AnalysisRequest, HostDialog, Response},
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
                view.document.path = Some(path.clone());
                if smoke {
                    exercise(w, cx, done)
                } else {
                    // The disposable host previews file choices, never writes them.
                    let directory = std::path::absolute(&path)
                        .unwrap()
                        .parent()
                        .unwrap()
                        .to_owned();
                    cx.observe_in(&cx.entity(), w, move |v, _, w, cx| {
                        let requests = v.take_requests(cx);
                        if let Some(request) = requests.analysis {
                            analyze(request, w, cx)
                        }
                        for f in requests.files {
                            if v.present_file(f, directory.clone(), "", w, cx) {
                                break;
                            }
                        }
                    })
                    .detach()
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

fn analyze(request: AnalysisRequest, w: &mut Window, cx: &mut Context<GpuiWorkspace>) {
    let serial = request.serial;
    let task = cx.background_executor().spawn(async move {
        logisim_sim::analysis::analyze_cancellable(&request.project, request.root, || {
            request.cancelled()
        })
    });
    cx.spawn_in(w, async move |weak, cx| {
        let result = task.await;
        let _ = cx.update(|w, cx| {
            let _ = weak.update(cx, |v, cx| v.receive_analysis(serial, result, w, cx));
        });
    })
    .detach();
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
                    if paints < last_frame + frames
                        || m.editor.simulation.view.awaiting_snapshot
                        || (stage == 13 && v.appearance.read(cx).painted_frames() == 0)
                    {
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
                        "stage={stage} frames={paints} dialog={:?} tool={:?} tab={:?} canvas={:?}",
                        v.current_dialog(),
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
                        15 => {
                            assert!(!m.editor.session.context.appearance_mode);
                            let bytes = v.canvas_png(1., cx).unwrap();
                            println!(
                                "PNG={} bytes, signals={}",
                                bytes.len(),
                                m.editor.simulation.view.wires.len()
                            );
                            view.update(cx, |v, cx| v.open_dialog(Dialog::Settings, w, cx))
                        }
                        16 => {
                            assert_eq!(v.current_dialog(), Some(Dialog::Settings));
                            key(w, cx, "ctrl-f");
                            view.update(cx, |v, cx| {
                                assert!(v.accepts_text_input(w, cx));
                                v.replace_text_in_range(None, "wasm", w, cx);
                            })
                        }
                        17 => {
                            key(w, cx, "escape");
                            view.update(cx, |v, cx| {
                                assert_eq!(v.current_dialog(), Some(Dialog::Settings));
                                v.select_settings_category(Category::Shortcuts, cx)
                            })
                        }
                        18 => {
                            let size = w.viewport_size();
                            let (width, height) = (f32::from(size.width), f32::from(size.height));
                            if width >= 1100.
                                && height >= 720.
                                && m.settings.language == Language::English
                            {
                                // First command in the global shortcuts section, 150% compact.
                                click(
                                    w,
                                    cx,
                                    width / 2. + (width * 0.94).min(1410.) / 2. - 222.,
                                    height / 2. - (height * 0.92).min(1110.) / 2. + 233.,
                                );
                                key(w, cx, "ctrl-f");
                                key(w, cx, "ctrl-alt-j");
                                let keys = view.read(cx).settings(cx).shortcuts;
                                let binding = keys.get(logisim_editor::shortcuts::Command::New);
                                assert_eq!(binding.label(false), "Ctrl+Alt+J");
                                println!(
                                    "Shortcuts rejected reserved Ctrl+F and captured {}",
                                    binding.label(false)
                                );
                            }
                            key(w, cx, "ctrl-s");
                            assert!(view.read(cx).model.read(cx).file_actions.is_empty());
                            key(w, cx, "escape");
                            view.update(cx, |v, cx| {
                                assert!(!v.busy());
                                let mut s = v.settings(cx);
                                s.ui_scale = Default::default();
                                s.truth_table = true;
                                v.set_settings(s, cx);
                                v.open_dialog(Dialog::ProjectOptions, w, cx);
                            })
                        }
                        19..=21 => {
                            if stage == 19 {
                                assert_eq!(v.current_dialog(), Some(Dialog::ProjectOptions))
                            } else {
                                assert!(matches!(v.current_dialog(), Some(Dialog::Memory { .. })))
                            }
                            key(w, cx, "escape");
                            let kind = [Kind::Rom, Kind::Ram, Kind::PlaRom][stage - 19];
                            view.update(cx, |v, cx| {
                                let id = v.model.update(cx, |m, _| {
                                    m.editor.set_tool(Tool::Place(kind));
                                    if kind == Kind::Ram {
                                        m.editor.place(logisim_core::Point::new(700, 300));
                                        m.editor.session.circuit.components.last().unwrap().id
                                    } else {
                                        m.editor.template.id
                                    }
                                });
                                v.open_dialog(
                                    if kind == Kind::PlaRom {
                                        Dialog::Pla { placing: true, id }
                                    } else {
                                        Dialog::Memory {
                                            placing: kind != Kind::Ram,
                                            id,
                                        }
                                    },
                                    w,
                                    cx,
                                );
                            });
                        }
                        22 => {
                            assert!(matches!(v.current_dialog(), Some(Dialog::Pla { .. })));
                            key(w, cx, "escape");
                            key(w, cx, "ctrl-o");
                            view.update(cx, |v, cx| {
                                let f = v.take_requests(cx).files.pop().expect("Open command");
                                assert_eq!(f, FileAction::Open);
                                assert!(
                                    v.present_file(
                                        f,
                                        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                                            .join("../../examples/agent"),
                                        "",
                                        w,
                                        cx
                                    )
                                );
                                assert!(v.suspends_simulation())
                            })
                        }
                        23 => {
                            let picker = v.host_dialog().and_then(HostDialog::picker).unwrap();
                            if picker.pending() {
                                w.refresh();
                                return false;
                            }
                            println!("Open picker entries={}", picker.entry_count());
                            assert!(picker.entry_count() > 0);
                            key(w, cx, "escape");
                            view.update(cx, |v, cx| {
                                assert_eq!(
                                    v.take_requests(cx).responses.pop().unwrap().1,
                                    Response::Cancel
                                );
                                assert!(v.present_file(
                                    FileAction::Print,
                                    PathBuf::new(),
                                    "",
                                    w,
                                    cx
                                ));
                                assert!(!v.suspends_simulation())
                            });
                        }
                        24 => {
                            let Some(HostDialog::PrintPreview(p)) = v.host_dialog() else {
                                panic!("no preview")
                            };
                            println!(
                                "Print Preview {:?} PNG={} bytes",
                                p.image.size(0),
                                p.png.len()
                            );
                            key(w, cx, "escape");
                            view.update(cx, |v, cx| {
                                v.present_host(
                                    HostDialog::Printing {
                                        progress: 42,
                                        cancelling: false,
                                    },
                                    w,
                                    cx,
                                )
                            });
                        }
                        25 => {
                            key(w, cx, "escape");
                            view.update(cx, |v, cx| {
                                v.print_progress(100, true, w, cx);
                                assert_eq!(
                                    v.take_requests(cx).responses.pop().unwrap().1,
                                    Response::Printed
                                );
                                let mut a = Analysis::expressions();
                                for i in 0..12 {
                                    a.add_input(format!("B{i}")).unwrap()
                                }
                                a.add_output("Y".into()).unwrap();
                                a.apply_expression(0, "B0 ^ B1").unwrap();
                                let project = Project::single("logic", a.generate().unwrap());
                                let root = project.main;
                                v.replace_project(project, Default::default(), vec![], w, cx)
                                    .publish(Default::default());
                                v.open_dialog(Dialog::Analysis(root), w, cx)
                            });
                        }
                        26 => {
                            view.update(cx, |v, cx| {
                                analyze(v.take_requests(cx).analysis.unwrap(), w, cx);
                            });
                        }
                        _ => {
                            let Some(g) = v.generator() else {
                                w.refresh();
                                return false;
                            };
                            assert_eq!(g.tab, logisim_editor::generation::Tab::Table);
                            println!("Analysis table rows={}", g.analysis.rows());
                            assert_eq!(g.analysis.rows(), 4096);
                            let size = w.viewport_size();
                            let (width, height) = (f32::from(size.width), f32::from(size.height));
                            if width >= 1000. && height >= 760. {
                                // One output following twelve single-bit inputs.
                                let first = g.analysis.outputs()[0].values()[0];
                                let list_height =
                                    ((height * 0.92).min(740.) - 320.).clamp(100., 380.);
                                click(
                                    w,
                                    cx,
                                    width / 2. - 470. + 17. + 12.5 * 64.,
                                    height / 2. - list_height / 2. + 41.,
                                );
                                let edited = view.read(cx).generator().unwrap().analysis.outputs()
                                    [0]
                                .values()[0];
                                assert_eq!(edited, first.next());
                                println!("Truth-table edit {} -> {}", first.text(), edited.text());
                            }
                            key(w, cx, "escape");
                            assert!(!view.read(cx).busy());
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
