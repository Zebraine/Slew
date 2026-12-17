use super::*;
use crate::{
    DesktopApp, Trigger, background::support::TIMEOUT, preferences::Preferences,
    tests::support::Temp, window::WindowGeometry as _,
};
use gpui::TestAppContext;
use std::sync::mpsc;

#[test]
fn closing_the_window_cancels_and_joins_in_flight_preparation() {
    let dir = Temp::new();
    let mut model = Workspace::default();
    let preferences = Preferences::at(Some(dir.path("preferences.json")), &mut model);
    let initial = preferences.initial_window(&model);
    let mut cx = TestAppContext::single();
    let window = cx.open_window(initial.size(), |w, cx| {
        DesktopApp::new(model, preferences, initial, None, w, cx)
    });
    crate::tests::drain_startup(&mut cx, window);
    let (started, running) = mpsc::channel();
    let (finished, joined) = mpsc::channel();
    window
        .update(&mut cx, |app, w, cx| {
            app.view.read(cx).model.clone().update(cx, |m, _| {
                app.files
                    .schedule(m, &mut app.simulator, Resume::None, move |_, cancel| {
                        started.send(std::thread::current().id()).unwrap();
                        crate::background::support::wait_until(|| cancel.is_cancelled());
                        finished.send(()).unwrap();
                        Err("cancelled".into())
                    });
            });
            assert_ne!(
                running.recv_timeout(TIMEOUT).unwrap(),
                std::thread::current().id()
            );
            app.update(Trigger::Close, w, cx);
            assert!(app.files.allow_close && app.files.loading.worker.is_none());
            joined
                .try_recv()
                .expect("preparation still running after close");
        })
        .unwrap();
    cx.run_until_parked();
    assert!(cx.read(|cx| cx.windows().is_empty()));
    cx.quit();
}
