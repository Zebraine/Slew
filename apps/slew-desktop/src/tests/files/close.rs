use super::*;
use crate::{
    DesktopApp, Trigger, tests::support::TIMEOUT, tests::support::Temp, window::WindowGeometry as _,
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
        DesktopApp::new(model, preferences, None, w, cx)
    });
    crate::tests::drain_startup(&mut cx, window);
    let (started, running) = mpsc::channel();
    let (finished, joined) = mpsc::channel();
    window
        .update(&mut cx, |app, w, cx| {
            app.view.read(cx).model.clone().update(cx, |m, _| {
                app.session.block_preparation(m, started, finished);
            });
            assert_ne!(
                running.recv_timeout(TIMEOUT).unwrap(),
                std::thread::current().id()
            );
            app.update(Trigger::Close, w, cx);
            assert!(app.session.closed() && app.session.loader_stopped());
            joined
                .try_recv()
                .expect("preparation still running after close");
        })
        .unwrap();
    cx.run_until_parked();
    assert!(cx.read(|cx| cx.windows().is_empty()));
    cx.quit();
}
