//! Single-window GPUI desktop host.
#![forbid(unsafe_code)]

mod analysis;
mod background;
mod clocks;
mod files;
mod generation;
mod library_import;
mod memory_import;
mod plugins;
mod preferences;
mod recovery;
mod runtime_rates;
mod simulation;
mod storage;
#[cfg(test)]
mod tests;
mod window;
mod workspace;

use gpui::{Context, Entity, Window, prelude::*};
use logisim_editor::{
    FileAction,
    i18n::{tr, with_language},
};
use logisim_ui::{GpuiWorkspace, dialogs::PreferenceRequest};
use simulation::Host;
use std::time::{Duration, Instant};
use window::WindowGeometry as _;
use workspace::{Workspace, WorkspaceExt};

fn main() -> std::io::Result<()> {
    let argument = std::env::args_os().nth(1);
    if argument.as_deref() == Some(std::ffi::OsStr::new("--print-plugin-runtime")) {
        // Packaging queries the actual executable before any preferences or window are opened.
        println!(
            "{}",
            serde_json::json!({
                "engine": "wasmtime",
                "abi": logisim_core::plugin::api::ABI_VERSION,
                "private_disk_cache": cfg!(target_os = "linux"),
            })
        );
        return Ok(());
    }

    let mut model = Workspace::default();
    let preferences = preferences::Preferences::load(&mut model);
    let initial = preferences.initial_window(&model);
    logisim_ui::application().run(move |cx| {
        cx.set_app_identity(window::APP_ID, "Logisim rs");
        let open = cx.open_window(initial.options(cx), move |w, cx| {
            cx.new(|cx| {
                DesktopApp::new(model, preferences, initial, argument.map(Into::into), w, cx)
            })
        });
        cx.spawn(async move |_| {
            open.await.expect("open desktop window");
        })
        .detach();
        cx.activate(true);
    });
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Trigger {
    Workspace,
    Startup,
    Close,
}

struct DesktopApp {
    view: Entity<GpuiWorkspace>,
    analysis: analysis::Service,
    generation: generation::Service,
    preferences: preferences::Preferences,
    simulator: simulation::worker::Worker,
    rates: runtime_rates::RuntimeRates,
    files: files::Files,
    window: window::WindowState,
    previous_window: Option<window::WindowState>,
    title: String,
    wake: async_channel::Sender<()>,
}

fn wake(sender: &async_channel::Sender<()>) -> impl Fn() + Send + 'static {
    let sender = sender.clone();
    move || {
        let _ = sender.force_send(());
    }
}

impl DesktopApp {
    fn new(
        mut model: Workspace,
        preferences: preferences::Preferences,
        window: window::WindowState,
        cli: Option<std::path::PathBuf>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (sender, receiver) = async_channel::bounded(1);
        let mut simulator = simulation::worker::Worker::new(wake(&sender));
        let mut files = files::Files::for_desktop(preferences.recovery_directory(), &mut model);
        files
            .enable_loading(wake(&sender))
            .expect("start file worker");
        with_language(model.language(), || {
            files.startup(cli, &mut model, &mut simulator)
        });
        model.simulation_mut().awaiting_snapshot = true;
        let model = cx.new(|_| model);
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
                cx.background_executor()
                    .timer(runtime_rates::MAINTENANCE_INTERVAL)
                    .await;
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
            analysis: Default::default(),
            generation: Default::default(),
            preferences,
            simulator,
            rates: Default::default(),
            files,
            window,
            previous_window: None,
            title: String::new(),
            wake: sender,
        };
        app.update(Trigger::Startup, w, cx);
        app
    }

    fn presentation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        use logisim_editor::{MaxFrameRate, pacing::Cadence};
        let rate = self.view.read(cx).settings(cx).max_frame_rate;
        let interval = w.refresh_interval(cx).filter(|v| !v.is_zero());
        let mut cadence = Cadence::new(rate, interval);
        if !w.is_window_active() {
            cadence = Cadence::new(
                MaxFrameRate::Vsync,
                Some(cadence.period().max(Duration::from_nanos(33_333_334))),
            );
        }
        self.simulator
            .presentation(simulation::worker::Presentation {
                cadence,
                origin: self.view.read(cx).model.read(cx).presentation_origin,
                visible: w.is_visible(),
                native_opportunities: rate == MaxFrameRate::Vsync
                    && interval.is_none()
                    && w.is_window_active(),
            });
    }

    fn update(&mut self, trigger: Trigger, w: &mut Window, cx: &mut Context<Self>) {
        if self.files.allow_close {
            return;
        }
        let printing = self.files.printing();
        self.view.clone().update(cx, |view, cx| {
            with_language(view.settings(cx).language, || {
                self.synchronize(trigger, view, w, cx)
            })
        });
        if self.files.allow_close {
            self.files.shutdown_loading();
            self.simulator.stop();
            self.files.autosave = Default::default();
            self.wake.close();
            w.remove_window();
            return;
        }
        self.presentation(w, cx);
        if !printing && self.files.printing() {
            Self::poll_print(w, cx);
        }
    }

    /// The bounded wake carries no commands. Taking its latest snapshot
    /// must not notify the workspace observer and re-enter synchronization.
    fn refresh(&mut self, maintenance: bool, now: Instant, w: &mut Window, cx: &mut Context<Self>) {
        if self.files.allow_close {
            return;
        }
        // The loader enqueues its result before waking us. Drain queued UI
        // intents first so cancellation and superseding opens win this turn.
        if self.files.load_ready() {
            self.update(Trigger::Workspace, w, cx);
            if self.files.allow_close {
                return;
            }
        }
        let changed = self.view.clone().update(cx, |view, cx| {
            let frames = view.painted_frames(cx);
            let changed = view.model.update(cx, |m, cx| {
                with_language(m.language(), || {
                    let mut changed = false;
                    if maintenance {
                        let before = self.window;
                        window::update(&mut self.window, false, w, cx);
                        if m.settings.workspace.restore_window && before != self.window {
                            self.preferences
                                .observe_layout(Some(self.window), None, now);
                        }
                        if self.preferences.layout_due(now) {
                            let error = m.host.config_error.clone();
                            self.preferences.synchronize(m);
                            changed |= m.host.config_error != error;
                        }
                        self.files.autosave.update(
                            now,
                            m.settings.files,
                            view.document.dirty,
                            &self.files.storage,
                            m.project(),
                        );
                        changed |= self.files.autosave.publish(m);
                    }
                    let delivery = self.simulator.receive(m);
                    if delivery.changed {
                        let release = self.simulator.frame_opportunity();
                        w.on_next_frame(move |_, _| release());
                    }
                    if delivery.changed && !m.editor.simulation.actions.is_empty() {
                        // Focus loss can queue ReleaseAll. Route it through
                        // the normal ordered command and context boundary.
                        cx.notify();
                    }
                    let telemetry =
                        self.rates
                            .update(now, frames, delivery.ticks, m.simulation_mut());
                    changed || delivery.changed || (m.settings.show_telemetry && telemetry)
                })
            });
            // The completion wake can race JoinHandle::is_finished. Retry
            // pending work on maintenance, including a panicked worker.
            if self.analysis.active() || self.generation.active() {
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

    fn poll_print(w: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(w, async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let Ok(Ok(true)) = cx.update(|w, cx| {
                    weak.update(cx, |app, cx| {
                        if !app.files.printing() {
                            return false;
                        }
                        app.view
                            .update(cx, |view, cx| app.files.present_dialog(view, w, cx));
                        true
                    })
                }) else {
                    break;
                };
            }
        })
        .detach();
    }

    fn synchronize(
        &mut self,
        trigger: Trigger,
        view: &mut GpuiWorkspace,
        w: &mut Window,
        cx: &mut Context<GpuiWorkspace>,
    ) {
        let close = trigger == Trigger::Close;
        let startup = trigger == Trigger::Startup;
        if close {
            view.finish_edit(w, cx);
        }
        let requests = view.take_requests(cx);
        let reset = requests
            .preferences
            .contains(&PreferenceRequest::ResetLayout);
        let before = self.window;
        let restore = requests
            .preferences
            .contains(&PreferenceRequest::UndoLayout);
        if reset {
            self.previous_window.get_or_insert(before);
        }
        if restore && let Some(previous) = self.previous_window.take() {
            self.window = previous.bounded(w.display(cx).map(|d| d.bounds()));
            if w.is_maximized() != previous.maximized {
                w.zoom_window()
            }
            if !previous.maximized {
                w.resize(self.window.size())
            }
        } else {
            window::update(&mut self.window, reset, w, cx)
        }
        let reset = reset || restore;
        let now = Instant::now();
        let changed = close
            || !requests.files.is_empty()
            || !requests.responses.is_empty()
            || !requests.preferences.is_empty();
        let (doc, replaced) = view.model.update(cx, |m, cx| {
            let options = m.settings.workspace;
            self.preferences.observe_layout(
                (reset || options.restore_window && before != self.window).then_some(self.window),
                (reset || options.restore_panels && m.layout != view.layout())
                    .then_some(view.layout()),
                now,
            );
            m.layout = view.layout();
            m.retry_settings = requests.preferences.contains(&PreferenceRequest::Retry);
            if requests.cancel_load {
                self.files.cancel_load();
            }
            for response in requests.responses {
                self.files
                    .answer(response, m, &mut self.simulator, &mut self.preferences);
            }
            for action in requests
                .files
                .into_iter()
                .chain(close.then_some(FileAction::Close))
            {
                self.files.request(action, m, &mut self.simulator);
            }
            let completed = self.files.receive_load(m, &mut self.simulator);
            if self.files.allow_close {
                self.preferences.flush_layout()
            }
            self.preferences.synchronize(m);
            let doc = self.files.present(m);
            let replaced = self.files.take_replacement();
            if !self.files.allow_close {
                self.files.autosave.update(
                    now,
                    m.settings.files,
                    doc.dirty,
                    &self.files.storage,
                    m.project(),
                );
                self.files
                    .present_recovery(m, view.recovery_settings_open());
                // A startup shell has no signals to publish. During interactive
                // preparation the current document keeps running as usual.
                if !self.files.loading() || self.simulator.configured() {
                    self.simulator.set_plugins(self.files.plugins.clone());
                    self.simulator
                        .synchronize(m, self.files.suspends_simulation());
                }
                if replaced {
                    // Component IDs in queued input belong to the previous document.
                    self.simulator
                        .action(logisim_editor::SimulationAction::SetTickRate(
                            m.settings.tick_hz.get(),
                        ));
                } else {
                    for action in requests.simulation {
                        self.simulator.action(action)
                    }
                }
                if changed || startup || completed {
                    cx.notify()
                }
            }
            (doc, replaced)
        });
        if self.files.allow_close {
            return;
        }
        view.set_loading(self.files.loading(), w, cx);
        if replaced {
            view.document_replaced(w, cx)
        }
        self.set_title(&doc, w);
        view.set_document(doc, cx);
        self.files.capture_canvas(view, cx);
        self.files.present_dialog(view, w, cx);
        self.update_jobs(requests.analysis, view, w, cx);
    }

    fn set_title(&mut self, doc: &logisim_editor::DocumentView, w: &mut Window) {
        let title = format!(
            "Logisim rs — {} · {}{}{}{}",
            doc.circuit_name,
            doc.display_title(),
            match self.files.storage.bound_format() {
                logisim_file::ProjectFormat::Circ => tr(" · Legacy .circ"),
                logisim_file::ProjectFormat::Lrs if doc.untitled => ".lrs",
                _ => "",
            },
            if doc.dirty { " *" } else { "" },
            if doc.partial { tr(" (partial)") } else { "" }
        );
        if title != self.title {
            w.set_window_title(&title);
            self.title = title;
        }
    }

    fn update_jobs(
        &mut self,
        analysis: Option<logisim_ui::dialogs::AnalysisRequest>,
        view: &mut GpuiWorkspace,
        w: &mut Window,
        cx: &mut Context<GpuiWorkspace>,
    ) {
        if (analysis.is_some() || self.analysis.active())
            && let Some((serial, result)) = self.analysis.update(
                view.model.read(cx).project(),
                analysis.map(Into::into),
                |s| view.analysis_pending(s),
                wake(&self.wake),
            )
        {
            view.receive_analysis(serial, result, w, cx);
        }
        let task = view.take_generation_request();
        if (task.is_some() || self.generation.active())
            && let Some((serial, result)) = self.generation.update(
                view.model.read(cx),
                task,
                |s| view.generation_pending(s),
                wake(&self.wake),
            )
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
