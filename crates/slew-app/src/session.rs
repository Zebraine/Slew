use crate::{
    Preferences, WindowState, analysis,
    dialogs::{AnalysisRequest, ExportPreview, HostDialog, PreferenceRequest},
    files::Files,
    generation,
    runtime_rates::RuntimeRates,
    simulation::{
        Host,
        worker::{Presentation, Worker},
    },
    workspace::{Requests, WorkspaceExt, WorkspaceLayout, WorkspaceState},
};
use slew_core::generation::{Analysis, Error};
use slew_editor::{
    DocumentView, FileAction, MaxFrameRate,
    generation::{Reply, Request},
    i18n::{tr, with_language},
    pacing::Cadence,
};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Workspace,
    Startup,
    Close,
}

/// Observed shell state after applying any layout reset or undo.
#[derive(Clone, Copy, Default)]
pub struct Layout {
    pub window: WindowState,
    pub panels: WorkspaceLayout,
    pub recovery_settings_open: bool,
}

/// Foreground changes to install before presenting dialogs and running jobs.
pub struct Update {
    pub document: DocumentView,
    pub title: String,
    pub replaced: bool,
    pub notify: bool,
    pub analysis: Option<AnalysisRequest>,
}

#[derive(Default)]
pub struct Refresh {
    /// This refresh installed a new simulation view.
    pub snapshot_applied: bool,
    /// Session-wide revision after this refresh, even if no snapshot arrived.
    pub snapshot_revision: u64,
    pub redraw: bool,
    pub notify: bool,
    pub request_frame: bool,
}

/// Foreground controller for a single desktop document.
///
/// Load [Preferences] into a [WorkspaceState] before opening the window. Start
/// the session with a coalescing wake callback, then [synchronize](DesktopSession::synchronize)
/// on startup and after each batch of shell requests. On wake and maintenance,
/// dispatch queued input first if [DesktopSession::load_ready] is true. Then
/// [refresh](DesktopSession::refresh) without notifying the request observer
/// unless the result explicitly requests it.
pub struct DesktopSession {
    images: crate::files::image::Service,
    analysis: analysis::Service,
    generation: generation::Service,
    preferences: Preferences,
    simulator: Worker,
    snapshot_revision: u64,
    rates: RuntimeRates,
    files: Files,
    window: WindowState,
    wake: Arc<dyn Fn() + Send + Sync>,
}

fn wake(callback: &Arc<dyn Fn() + Send + Sync>) -> impl Fn() + Send + 'static {
    let callback = callback.clone();
    move || callback()
}

impl DesktopSession {
    /// Start without audio output. The callback may run on any worker and
    /// must only signal the foreground.
    pub fn start(
        model: &mut WorkspaceState,
        preferences: Preferences,
        cli: Option<PathBuf>,
        callback: impl Fn() + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        Self::start_with_audio(model, preferences, cli, crate::audio::Silent, callback)
    }

    /// Start with a host audio sink. The callback has the same constraints as
    /// [Self::start].
    pub fn start_with_audio(
        model: &mut WorkspaceState,
        preferences: Preferences,
        cli: Option<PathBuf>,
        audio: impl crate::AudioSink + Send + 'static,
        callback: impl Fn() + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let window = preferences.initial_window(model);
        let callback: Arc<dyn Fn() + Send + Sync> = Arc::new(callback);
        let mut simulator = Worker::with_audio(wake(&callback), audio, model.settings.tick_hz);
        let mut files = Files::for_desktop(preferences.recovery_directory(), model);
        files.enable_loading(wake(&callback))?;
        files.set_repository_wake(callback.clone());
        with_language(model.language(), || {
            files.startup(cli, model, &mut simulator)
        });
        model.simulation_mut().awaiting_snapshot = true;
        Ok(Self {
            images: crate::files::image::Service::new(wake(&callback))?,
            analysis: Default::default(),
            generation: Default::default(),
            preferences,
            simulator,
            snapshot_revision: 0,
            rates: Default::default(),
            files,
            window,
            wake: callback,
        })
    }

    /// Number of simulation views installed since this desktop session started.
    /// Live hosts can read this or [Refresh::snapshot_revision] without consuming
    /// a pending snapshot, replacing the publisher or resetting the simulation.
    pub fn snapshot_revision(&self) -> u64 {
        self.snapshot_revision
    }

    pub fn loading(&self) -> bool {
        self.files.loading()
    }
    pub fn load_ready(&self) -> bool {
        self.files.load_ready()
    }
    pub fn closed(&self) -> bool {
        self.files.allow_close
    }
    pub fn window(&self) -> WindowState {
        self.window
    }

    /// Configure periodic publication from native window and display signals.
    pub fn presentation(
        &self,
        model: &WorkspaceState,
        interval: Option<Duration>,
        active: bool,
        visible: bool,
    ) {
        let rate = model.settings.max_frame_rate;
        let interval = interval.filter(|v| !v.is_zero());
        let mut cadence = Cadence::new(rate, interval);
        if !active {
            cadence = Cadence::new(
                MaxFrameRate::Vsync,
                Some(cadence.period().max(Duration::from_nanos(33_333_334))),
            );
        }
        self.simulator.presentation(Presentation {
            cadence,
            origin: model.presentation_origin,
            visible,
            native_opportunities: rate == MaxFrameRate::Vsync && interval.is_none() && active,
        });
    }

    /// Invoke the returned callback on the next native frame.
    pub fn frame_opportunity(&self) -> impl FnOnce() + use<> {
        self.simulator.frame_opportunity()
    }

    /// Pass the observed window on maintenance ticks and None on worker wakes.
    pub fn refresh(
        &mut self,
        m: &mut WorkspaceState,
        maintenance: Option<WindowState>,
        now: Instant,
        frames: u64,
        dirty: bool,
    ) -> Refresh {
        if self.closed() {
            return Refresh {
                snapshot_revision: self.snapshot_revision,
                ..Refresh::default()
            };
        }
        with_language(m.language(), || {
            let mut changed = false;
            if let Some(window) = maintenance {
                let before = self.window;
                self.window = window;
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
                    dirty,
                    &self.files.storage,
                    m.project(),
                );
                changed |= self.files.autosave.publish(m);
            }
            let delivery = self.simulator.receive(m);
            if delivery.changed {
                self.snapshot_revision += 1;
            }
            let telemetry = self
                .rates
                .update(now, frames, delivery.ticks, m.simulation_mut());
            Refresh {
                snapshot_applied: delivery.changed,
                snapshot_revision: self.snapshot_revision,
                redraw: changed || delivery.changed || (m.settings.show_telemetry && telemetry),
                // A focus change can queue ReleaseAll. Route it through the normal command boundary.
                notify: delivery.changed && !m.editor.simulation.actions.is_empty(),
                request_frame: delivery.changed,
            }
        })
    }

    /// Apply a foreground batch in delivery order. None means the close guard
    /// accepted the request and all workers have been stopped.
    pub fn synchronize(
        &mut self,
        m: &mut WorkspaceState,
        trigger: Trigger,
        requests: Requests,
        layout: Layout,
    ) -> Option<Update> {
        if self.closed() {
            return None;
        }
        with_language(m.language(), || {
            let close = trigger == Trigger::Close;
            let startup = trigger == Trigger::Startup;
            let before = self.window;
            self.window = layout.window;
            let reset = requests.preferences.iter().any(|r| {
                matches!(
                    r,
                    PreferenceRequest::ResetLayout | PreferenceRequest::UndoLayout
                )
            });
            let now = Instant::now();
            let changed = close
                || requests.cancel_load
                || !requests.files.is_empty()
                || !requests.responses.is_empty()
                || !requests.preferences.is_empty();

            let options = m.settings.workspace;
            self.preferences.observe_layout(
                (reset || options.restore_window && before != self.window).then_some(self.window),
                (reset || options.restore_panels && m.layout != layout.panels)
                    .then_some(layout.panels),
                now,
            );
            m.layout = layout.panels;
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
            if self.files.needs_source_check(m) {
                self.files.sync_sources(m, &mut self.simulator);
            }
            if self.files.allow_close {
                self.preferences.flush_layout()
            }
            self.preferences.synchronize(m);
            if self.closed() {
                self.shutdown();
                return None;
            }
            let doc = self.files.present(m);
            let replaced = self.files.take_replacement();
            self.files.autosave.update(
                now,
                m.settings.files,
                doc.dirty,
                &self.files.storage,
                m.project(),
            );
            self.files
                .present_recovery(m, layout.recovery_settings_open);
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
                    .action(slew_editor::SimulationAction::SetTickRate(
                        m.settings.tick_hz,
                    ));
            } else {
                for action in requests.simulation {
                    self.simulator.action(action)
                }
            }
            Some(Update {
                title: self.title(&doc),
                document: doc,
                replaced,
                notify: changed || startup || completed,
                analysis: requests.analysis,
            })
        })
    }

    /// Present only when the shell has no active host dialog. The preview
    /// captures the current viewport lazily, after any document replacement.
    pub fn dialog(&mut self, preview: impl FnOnce() -> ExportPreview) -> Option<HostDialog> {
        self.files.present_dialog(preview)
    }

    /// Drive the one image worker from foreground poll. The mailbox is
    /// published before wake, even when simulation presentation is idle.
    pub fn update_image(
        &mut self,
        dialogs: &mut crate::dialogs::DialogState,
        fonts: &slew_render::text::Fonts,
    ) -> bool {
        !self.closed() && self.images.update(dialogs, fonts)
    }

    fn title(&self, doc: &DocumentView) -> String {
        format!(
            "Slew — {} · {}{}{}{}",
            doc.circuit_name,
            doc.display_title(),
            match self.files.storage.bound_format() {
                slew_file::ProjectFormat::Circ => tr(" · Legacy .circ"),
                slew_file::ProjectFormat::Lrs if doc.untitled => ".lrs",
                _ => "",
            },
            if doc.dirty { " *" } else { "" },
            if doc.partial { tr(" (partial)") } else { "" }
        )
    }

    pub fn jobs_active(&self) -> bool {
        self.analysis.active() || self.generation.active()
    }

    pub fn update_analysis(
        &mut self,
        model: &WorkspaceState,
        request: Option<AnalysisRequest>,
        pending: impl Fn(u64) -> bool,
    ) -> Option<(u64, Result<Analysis, Error>)> {
        if self.closed() || request.is_none() && !self.analysis.active() {
            return None;
        }
        // Analysis and synthesis share one worker slot. A stopped job must
        // finish draining before the other queue can launch its replacement.
        if self.generation.running() {
            self.analysis.queue(request.map(Into::into));
            return None;
        }
        self.analysis.update(
            model.project(),
            request.map(Into::into),
            pending,
            wake(&self.wake),
        )
    }
    pub fn update_generation(
        &mut self,
        model: &WorkspaceState,
        request: Option<Request>,
        pending: impl Fn(u64) -> bool,
    ) -> Option<(u64, Result<Reply, Error>)> {
        if self.closed() || request.is_none() && !self.generation.active() {
            return None;
        }
        if self.analysis.running() {
            self.generation
                .queue(request.map(|task| generation::Request::new(model, task)));
            return None;
        }
        self.generation
            .update(model, request, pending, wake(&self.wake))
    }

    /// Stop the preparation, simulation (including audio), and computation
    /// workers and release recovery ownership before the window disappears.
    fn shutdown(&mut self) {
        self.images.shutdown();
        self.files.shutdown_loading();
        self.simulator.stop();
        self.analysis = Default::default();
        self.generation = Default::default();
        self.files.autosave = Default::default();
    }
}

#[cfg(any(test, feature = "test-support"))]
impl DesktopSession {
    pub fn allow_loopback_repositories(&mut self) {
        self.files.allow_loopback_repositories();
    }
    pub fn stop_simulation(&mut self) {
        self.simulator.stop();
    }
    pub fn block_preparation(
        &mut self,
        model: &mut WorkspaceState,
        started: std::sync::mpsc::Sender<std::thread::ThreadId>,
        finished: std::sync::mpsc::Sender<()>,
    ) {
        self.files
            .block_preparation(model, &mut self.simulator, started, finished);
    }
    pub fn loader_stopped(&self) -> bool {
        self.files.loader_stopped()
    }
}
