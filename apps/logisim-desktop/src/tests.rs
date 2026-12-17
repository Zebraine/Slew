mod storage;
pub(crate) mod support;
mod workbench;

pub(crate) fn drain_startup(
    cx: &mut gpui::TestAppContext,
    window: gpui::WindowHandle<crate::DesktopApp>,
) {
    // The test executor cannot see work parked on a native thread.
    window
        .update(cx, |app, w, cx| {
            if app.files.loading() {
                crate::background::support::wait_until(|| app.files.load_ready());
                app.update(crate::Trigger::Workspace, w, cx);
            }
            assert!(!app.files.loading());
        })
        .unwrap();
    cx.run_until_parked();
}

#[test]
fn desktop_close_and_rebound_exit_share_the_dirty_document_guard() {
    use crate::{DesktopApp, Workspace, preferences::Preferences, window::WindowGeometry as _};
    use gpui::{TestAppContext, VisualTestContext};
    use logisim_editor::shortcuts::Command;
    use logisim_ui::dialogs::HostDialog;

    let dir = support::Temp::new();
    let mut model = Workspace::default();
    let preferences = Preferences::at(Some(dir.path("preferences.json")), &mut model);
    let initial = preferences.initial_window(&model);
    let project = dir.path("Counter.lrs");
    let bytes = include_bytes!("../../../examples/agent/counter.lrs");
    std::fs::write(&project, bytes).unwrap();
    let mut cx = TestAppContext::single();
    let window = cx.open_window(initial.size(), |w, cx| {
        DesktopApp::new(model, preferences, initial, Some(project.clone()), w, cx)
    });
    drain_startup(&mut cx, window);
    let state = |cx: &mut TestAppContext| {
        window
            .update(cx, |app, _, cx| {
                (
                    app.title.clone(),
                    matches!(
                        app.view.read(cx).host_dialog(),
                        Some(HostDialog::Unsaved { restart: false })
                    ),
                )
            })
            .unwrap()
    };
    let title = "Logisim rs — Counter · Counter.lrs";
    assert_eq!(state(&mut cx), (title.to_owned(), false));
    let primary = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    cx.simulate_keystrokes(window.into(), &format!("{primary}-a delete"));
    assert_eq!(state(&mut cx), (format!("{title} *"), false));
    let mut visual = VisualTestContext::from_window(window.into(), &cx);
    assert!(!visual.simulate_close());
    assert!(state(&mut cx).1);
    visual.simulate_keystrokes("escape");
    assert!(!state(&mut cx).1);
    visual.simulate_keystrokes(&format!("{primary}-q"));
    assert!(state(&mut cx).1);
    visual.simulate_keystrokes("escape");
    window
        .update(&mut cx, |app, _, cx| {
            app.view.update(cx, |v, cx| {
                let mut s = v.settings(cx);
                s.shortcuts
                    .bind(Command::Exit, "primary+shift+q".parse().unwrap())
                    .unwrap();
                v.set_settings(s, cx);
            });
        })
        .unwrap();
    visual.simulate_keystrokes(&format!("{primary}-q"));
    assert!(!state(&mut cx).1);
    visual.simulate_keystrokes(&format!("{primary}-shift-q"));
    assert!(state(&mut cx).1);
    visual.simulate_keystrokes("escape");
    visual.simulate_keystrokes(&format!("{primary}-z {primary}-shift-q"));
    cx.run_until_parked();
    assert!(cx.read(|cx| cx.windows().is_empty()));
    assert_eq!(std::fs::read(project).unwrap(), bytes);
    cx.quit();
}

fn notifications<T: 'static>(
    cx: &gpui::TestAppContext,
    entity: &gpui::Entity<T>,
) -> std::rc::Rc<std::cell::Cell<usize>> {
    let calls = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = calls.clone();
    cx.update(|cx| {
        cx.observe(entity, move |_, _| count.set(count.get() + 1))
            .detach()
    });
    calls
}

#[test]
fn maintenance_redraws_only_for_worker_failure_autosave_or_job_completion() {
    use crate::{
        DesktopApp, Workspace, WorkspaceExt, preferences::Preferences, window::WindowGeometry as _,
    };
    use gpui::TestAppContext;
    use logisim_core::{Component, Kind, Point};
    use std::time::{Duration, Instant};

    let dir = support::Temp::new();
    let mut model = Workspace::default();
    let preferences = Preferences::at(Some(dir.path("preferences.json")), &mut model);
    let initial = preferences.initial_window(&model);
    let mut cx = TestAppContext::single();
    let window = cx.open_window(initial.size(), |w, cx| {
        DesktopApp::new(model, preferences, initial, None, w, cx)
    });
    drain_startup(&mut cx, window);
    let desktop = window.root(&mut cx).unwrap();
    let view = cx.read(|cx| desktop.read(cx).view.clone());
    let model = cx.read(|cx| view.read(cx).model.clone());
    let updates = notifications(&cx, &desktop);
    let requests = notifications(&cx, &view);
    let now = Instant::now();
    window
        .update(&mut cx, |app, w, cx| {
            // Fail before delivering the initial snapshot.
            app.simulator.stop();
            model.update(cx, |m, _| m.simulation_mut().awaiting_snapshot = true);
            app.refresh(true, now, w, cx);
        })
        .unwrap();
    assert_eq!(updates.get(), 1);
    assert_eq!(requests.get(), 0);
    assert_eq!(
        cx.read(|cx| model.read(cx).editor.simulation.view.state_label()),
        "Error"
    );
    for i in 1..=8 {
        window
            .update(&mut cx, |app, w, cx| {
                app.refresh(true, now + Duration::from_millis(250 * i), w, cx)
            })
            .unwrap();
    }
    assert_eq!(updates.get(), 1);
    assert_eq!(requests.get(), 0);

    cx.update(|cx| {
        model.update(cx, |m, cx| {
            m.editor
                .session
                .circuit
                .add_component(Component::new(Kind::Clock, Point::ZERO));
            m.editor.sync_project();
            cx.notify();
        })
    });
    assert!(cx.read(|cx| view.read(cx).document.dirty));
    updates.set(0);
    let later = Instant::now();
    window
        .update(&mut cx, |app, w, cx| {
            app.refresh(true, later + Duration::from_secs(299), w, cx)
        })
        .unwrap();
    assert_eq!(updates.get(), 0);
    window
        .update(&mut cx, |app, w, cx| {
            app.refresh(true, later + Duration::from_secs(301), w, cx)
        })
        .unwrap();
    assert_eq!(updates.get(), 1);
    assert!(cx.read(|cx| model.read(cx).host.recovery.owned));

    window
        .update(&mut cx, |_, w, cx| {
            let id = model.read(cx).active_circuit();
            view.update(cx, |v, cx| {
                v.open_dialog(logisim_ui::Dialog::Analysis(id), w, cx)
            });
        })
        .unwrap();
    assert!(cx.read(|cx| desktop.read(cx).analysis.active()));
    requests.set(0);
    // No executor pump. Simulate a completion wake that arrived before
    // is_finished became true and rely on the pending-job recheck.
    crate::background::support::wait_until(|| {
        window
            .update(&mut cx, |app, w, cx| {
                app.refresh(true, Instant::now(), w, cx);
                !app.analysis.active()
            })
            .unwrap()
    });
    assert!(requests.get() > 0);
    cx.quit();
}

#[test]
fn canvas_motion_notifies_for_targets_and_placement_cells_only() {
    use gpui::AppContext;
    use gpui::{TestAppContext, VisualTestContext, point, px, size};
    use logisim_core::{Component, Kind, Point};
    use logisim_editor::{Camera, editor::Tool};
    use logisim_ui::{CanvasModel, CircuitCanvasView};

    let mut cx = TestAppContext::single();
    let mut model = CanvasModel::default();
    model
        .editor
        .session
        .circuit
        .add_component(Component::new(Kind::Pin, Point::new(100, 100)));
    model
        .editor
        .session
        .circuit
        .add_wire(Point::new(200, 100), Point::new(350, 100));
    model.editor.sync_project();
    let window = cx.open_window(size(px(600.), px(400.)), |w, cx| {
        let model = cx.new(|_| model);
        CircuitCanvasView::new(model, w, cx)
    });
    window
        .update(&mut cx, |v, _, cx| v.set_camera(Camera::default(), cx))
        .unwrap();
    cx.run_until_parked();
    let entity = window.root(&mut cx).unwrap();
    let updates = notifications(&cx, &entity);
    let mut visual = VisualTestContext::from_window(window.into(), &cx);
    let mut motion = |x: f32, y: f32| {
        visual.simulate_mouse_move(point(px(x + 24.), px(y + 24.)), None, Default::default())
    };
    motion(20., 20.);
    updates.set(0);
    for x in 20..450 {
        motion(x as f32, 20.);
    }
    assert_eq!(updates.get(), 0);
    motion(100., 100.);
    assert_eq!(updates.get(), 1);
    motion(101., 100.);
    assert_eq!(updates.get(), 1);
    motion(250., 100.);
    assert_eq!(updates.get(), 2);
    motion(251., 100.);
    assert_eq!(updates.get(), 2);
    motion(260., 100.);
    assert_eq!(updates.get(), 3);
    window
        .update(&mut cx, |v, _, cx| {
            v.model.update(cx, |m, cx| {
                m.editor.set_tool(Tool::Place(Kind::Pin));
                cx.notify();
            })
        })
        .unwrap();
    motion(100., 200.);
    updates.set(0);
    motion(104., 200.);
    assert_eq!(updates.get(), 0);
    motion(106., 200.);
    assert_eq!(updates.get(), 1);
    cx.quit();
}
