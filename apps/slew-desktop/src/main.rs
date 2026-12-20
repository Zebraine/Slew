//! Single-window GPUI desktop host.
#![forbid(unsafe_code)]

#[cfg(test)]
mod tests;
mod window;

use gpui::{Context, Entity, Window, prelude::*};
use slew_app::{
    DesktopSession, Layout, MAINTENANCE_INTERVAL, Preferences, Trigger, WindowState,
    workspace::WorkspaceState as Workspace,
};
use slew_editor::i18n::with_language;
use slew_ui::{GpuiWorkspace, dialogs::PreferenceRequest};
use std::time::Instant;
use window::WindowGeometry as _;

fn main() -> std::io::Result<()> {
    let argument = std::env::args_os().nth(1);
    if argument.as_deref() == Some(std::ffi::OsStr::new("--print-plugin-runtime")) {
        // Packaging queries the actual executable before any preferences or window are opened.
        println!(
            "{}",
            serde_json::json!({
                "abi": slew_core::plugin::api::ABI_VERSION,
                "private_disk_cache": cfg!(target_os = "linux"),
            })
        );
        return Ok(());
    }

    let mut model = Workspace::default();
    let preferences = Preferences::load(&mut model);
    let initial = preferences.initial_window(&model);
    slew_ui::application().run(move |cx| {
        cx.set_app_identity(window::APP_ID, "Slew");
        let open = cx.open_window(initial.options(cx), move |w, cx| {
            cx.new(|cx| DesktopApp::new(model, preferences, argument.map(Into::into), w, cx))
        });
        cx.spawn(async move |_| {
            open.await.expect("open desktop window");
        })
        .detach();
        cx.activate(true);
    });
    Ok(())
}

struct DesktopApp {
    view: Entity<GpuiWorkspace>,
    session: DesktopSession,
    previous_window: Option<WindowState>,
    title: String,
    wake: async_channel::Sender<()>,
}

impl DesktopApp {
    fn new(
        mut model: Workspace,
        preferences: Preferences,
        cli: Option<std::path::PathBuf>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (sender, receiver) = async_channel::bounded(1);
        let wake = sender.clone();
        let session = DesktopSession::start(&mut model, preferences, cli, move || {
            let _ = wake.force_send(());
        })
        .expect("start desktop session");
        let model = cx.new(|_| slew_ui::CanvasModel::from(model));
        let view = cx.new(|cx| {
            let mut view = GpuiWorkspace::new(model, w, cx);
            view.use_host_generation();
            view
        });
        cx.observe_in(&view, w, |app, _, w, cx| {
            app.update(Trigger::Workspace, w, cx)
        })
        .detach();
        // The editor routes File → Exit and its configurable shortcut.
        // Veto native closes until the same transaction has finished.
        let weak = cx.weak_entity();
        w.on_window_should_close(cx, move |w, cx| {
            let _ = weak.update(cx, |app, cx| app.update(Trigger::Close, w, cx));
            false
        });
        cx.spawn_in(w, async move |weak, cx| {
            while receiver.recv().await.is_ok() {
                let Ok(Ok(())) = cx.update(|w, cx| {
                    weak.update(cx, |app, cx| app.refresh(false, Instant::now(), w, cx))
                }) else {
                    break;
                };
            }
        })
        .detach();
        cx.spawn_in(w, async move |weak, cx| {
            loop {
                cx.background_executor().timer(MAINTENANCE_INTERVAL).await;
                let Ok(Ok(())) = cx.update(|w, cx| {
                    weak.update(cx, |app, cx| app.refresh(true, Instant::now(), w, cx))
                }) else {
                    break;
                };
            }
        })
        .detach();
        cx.observe_window_display(w, Self::presentation).detach();
        cx.observe_window_activation(w, Self::presentation).detach();
        cx.observe_window_visibility(w, |app, _, w, cx| app.presentation(w, cx))
            .detach();
        let mut app = Self {
            view,
            session,
            previous_window: None,
            title: String::new(),
            wake: sender,
        };
        app.update(Trigger::Startup, w, cx);
        app
    }

    fn presentation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.session.presentation(
            self.view.read(cx).model.read(cx),
            w.refresh_interval(cx),
            w.is_window_active(),
            w.is_visible(),
        );
    }

    fn update(&mut self, trigger: Trigger, w: &mut Window, cx: &mut Context<Self>) {
        if self.session.closed() {
            return;
        }
        self.view.clone().update(cx, |view, cx| {
            with_language(view.settings(cx).language, || {
                self.synchronize(trigger, view, w, cx)
            })
        });
        if self.session.closed() {
            self.wake.close();
            w.remove_window();
            return;
        }
        self.presentation(w, cx);
    }

    /// The bounded wake carries no commands. Taking its latest snapshot
    /// must not notify the workspace observer and re-enter synchronization.
    fn refresh(&mut self, maintenance: bool, now: Instant, w: &mut Window, cx: &mut Context<Self>) {
        if self.session.closed() {
            return;
        }
        // The loader enqueues its result before waking us. Drain queued UI
        // intents first so cancellation and superseding opens win this turn.
        if self.session.load_ready() {
            self.update(Trigger::Workspace, w, cx);
            if self.session.closed() {
                return;
            }
        }
        let changed = self.view.clone().update(cx, |view, cx| {
            let frames = view.painted_frames(cx);
            let window = maintenance.then(|| {
                let mut state = self.session.window();
                window::update(&mut state, false, w, cx);
                state
            });
            let changed = view.model.update(cx, |m, cx| {
                let refresh = self
                    .session
                    .refresh(m, window, now, frames, view.document.dirty);
                if refresh.request_frame {
                    let release = self.session.frame_opportunity();
                    w.on_next_frame(move |_, _| release());
                }
                if refresh.notify {
                    cx.notify();
                }
                refresh.redraw
            });
            // The completion wake can race JoinHandle::is_finished. Retry
            // pending work on maintenance, including a panicked worker.
            if self.session.jobs_active() {
                with_language(view.settings(cx).language, || {
                    self.update_jobs(None, view, w, cx)
                });
            }
            changed
        });
        if changed {
            cx.notify();
        }
    }

    fn synchronize(
        &mut self,
        trigger: Trigger,
        view: &mut GpuiWorkspace,
        w: &mut Window,
        cx: &mut Context<GpuiWorkspace>,
    ) {
        if trigger == Trigger::Close {
            view.finish_edit(w, cx);
        }
        let requests = view.take_requests(cx);
        let mut window = self.session.window();
        let reset = requests
            .preferences
            .contains(&PreferenceRequest::ResetLayout);
        let restore = requests
            .preferences
            .contains(&PreferenceRequest::UndoLayout);
        if reset {
            self.previous_window.get_or_insert(window);
        }
        if restore && let Some(previous) = self.previous_window.take() {
            window = previous.bounded(w.display(cx).map(|d| d.bounds()));
            if w.is_maximized() != previous.maximized {
                w.zoom_window()
            }
            if !previous.maximized {
                w.resize(window.size())
            }
        } else {
            window::update(&mut window, reset, w, cx)
        }
        let layout = Layout {
            window,
            panels: view.layout(),
            recovery_settings_open: view.recovery_settings_open(),
        };
        let Some(update) = view.model.update(cx, |m, cx| {
            let update = self.session.synchronize(m, trigger, requests, layout)?;
            if update.notify {
                cx.notify();
            }
            Some(update)
        }) else {
            return;
        };
        view.set_loading(self.session.loading(), w, cx);
        if update.replaced {
            view.document_replaced(w, cx);
        }
        if update.title != self.title {
            w.set_window_title(&update.title);
            self.title = update.title;
        }
        view.set_document(update.document, cx);
        if view.host_dialog().is_none()
            && let Some(dialog) = self.session.dialog(|| view.export_preview(cx))
        {
            view.present_host(dialog, w, cx);
        }
        self.update_jobs(update.analysis, view, w, cx);
    }

    fn update_jobs(
        &mut self,
        analysis: Option<slew_ui::dialogs::AnalysisRequest>,
        view: &mut GpuiWorkspace,
        w: &mut Window,
        cx: &mut Context<GpuiWorkspace>,
    ) {
        if let Some((serial, result)) =
            self.session
                .update_analysis(view.model.read(cx), analysis, |s| view.analysis_pending(s))
        {
            view.receive_analysis(serial, result, w, cx);
        }
        let task = view.take_generation_request();
        if let Some((serial, result)) =
            self.session
                .update_generation(view.model.read(cx), task, |s| view.generation_pending(s))
        {
            view.receive_generation(serial, result, w, cx);
        }
    }
}
impl Render for DesktopApp {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.view.clone()
    }
}
