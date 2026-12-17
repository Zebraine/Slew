mod storage;
pub(crate) mod support;

#[test]
fn desktop_close_and_rebound_exit_share_the_dirty_document_guard() {
    use crate::{DesktopApp, Workspace, preferences::Preferences, window::WindowGeometry as _};
    use gpui::{TestAppContext, VisualTestContext};
    use logisim_editor::shortcuts::Command;
    use logisim_ui_gpui::dialogs::HostDialog;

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
    cx.run_until_parked();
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
