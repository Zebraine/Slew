#[cfg(any(test, feature = "verify"))]
use crate::bench::Probe;
use crate::{MAC, popup::Popup};
use rune::{Ime, Key, KeyEvent, Mods, Tx, WakeKey};
use slew_app::{
    DesktopSession, Layout, MAINTENANCE_INTERVAL, Preferences, Trigger, WorkspaceState,
    dialogs::{DialogState, ExportPreview, HostDialog, Response, settings::Op},
    input::{self, Composition, HoverState, KeyAction, KeyModifiers, Pointer, PointerButton},
    inspector::Number,
    menus,
    workspace::{
        Action, ActionContext, ActionEffect as Effect, WorkspaceExt, Zoom, dispatch_action,
        drain_requests,
    },
};
use slew_editor::{
    DocumentView, PointF, RectF, Vec2F, drawing::Viewport, editor::HoverIndex, i18n::with_language,
};
use std::{
    path::PathBuf,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq)]
pub enum Edit {
    Search,
    Panel(slew_app::dialogs::Input),
    Catalogue,
    Ports,
    Modal,
    Color(usize, usize),
    Channel(usize),
    Argument(slew_core::Id, usize),
    Text(usize, usize, bool),
    Number(usize, Number),
}
/// The editor has unpublished previews and private gesture state which do not
/// advance the document revision. Count every foreground mutable borrow,
/// including those from widget handlers. Only session refresh has a separate
/// revision for accepted simulation deliveries and rate-only updates.
pub struct Model {
    workspace: WorkspaceState,
    pub version: u64,
}

impl std::ops::Deref for Model {
    type Target = WorkspaceState;
    fn deref(&self) -> &WorkspaceState {
        &self.workspace
    }
}

impl std::ops::DerefMut for Model {
    fn deref_mut(&mut self) -> &mut WorkspaceState {
        self.version += 1;
        &mut self.workspace
    }
}

pub struct State {
    pub chrome_tip: Option<(String, crate::ui::hints::Hint)>,
    pub placement: Option<crate::placement::Placement>,
    pub fonts: slew_render::text::Fonts,
    pub font_search: String,
    pub symbols: std::cell::RefCell<crate::symbols::Symbols>,
    pub shell: crate::shell::Shell,
    pub revision: u64,
    pub m: Model,
    pub session: DesktopSession,
    pub doc: DocumentView,
    pub panels: DialogState,
    pub view: Viewport,
    pub pointer: Pointer,
    pub hover: HoverState,
    index: HoverIndex,
    pub edit: Option<Edit>,
    pub fields: crate::fields::Fields,
    pub ime: Composition,
    pub popup: Option<Popup>,
    pub window: (f32, f32),
    pub slot: [f32; 2],
    pub canvas_pixels: [u32; 2],
    pub device_scale: f32,
    pub generation: u64,
    pub frames: u64,
    pub performance: Option<crate::ui::performance::Performance>,
    #[cfg(any(test, feature = "verify"))]
    pub probe: Option<Probe>,
    #[cfg(any(test, feature = "verify"))]
    pub live: Option<crate::live::Live>,
    pub active: bool,
    pub visible: bool,
    pub host: crate::window::Host,
    pub interval: Option<Duration>,
    pub wake: Arc<OnceLock<rune::Waker>>,
    pending: Arc<AtomicBool>,
    last: Instant,
    maintenance: f64,
    pub fit: bool,
    pub closed_notified: bool,
}
pub fn mods(m: Mods) -> KeyModifiers {
    KeyModifiers {
        control: m.ctrl || (!MAC && m.cmd),
        platform: m.logo || (MAC && m.cmd),
        shift: m.shift,
        alt: m.alt,
        function: false,
    }
}
impl State {
    #[cfg(test)]
    pub fn new(path: Option<PathBuf>, mode: Option<String>) -> Self {
        let mut m = WorkspaceState::default();
        let prefs = Preferences::at(None, &mut m);
        Self::start(path, mode, m, prefs, Default::default())
    }
    pub(crate) fn start(
        path: Option<PathBuf>,
        mode: Option<String>,
        mut m: WorkspaceState,
        prefs: Preferences,
        host: crate::window::Host,
    ) -> Self {
        #[cfg(not(any(test, feature = "verify")))]
        debug_assert!(mode.is_none());
        let wake = Arc::new(OnceLock::<rune::Waker>::new());
        let signal = wake.clone();
        let pending = Arc::new(AtomicBool::new(false));
        let ready = pending.clone();
        m.presentation_origin = Some(Instant::now());
        let callback = move || {
            if !ready.swap(true, Ordering::AcqRel)
                && let Some(w) = signal.get()
            {
                w()
            }
        };
        let audio = crate::audio::AudioOutput::for_session(
            cfg!(test),
            mode.as_deref(),
            std::env::var_os("SLEW_NO_AUDIO").as_deref(),
        );
        let session = if let Some(audio) = audio {
            DesktopSession::start_with_audio(&mut m, prefs, path, audio, callback)
        } else {
            DesktopSession::start(&mut m, prefs, path, callback)
        }
        .expect("desktop startup");
        let fonts = slew_render::text::Fonts::default();
        let mut s = Self {
            font_search: fonts.families().join("\n").to_lowercase(),
            chrome_tip: None,
            placement: None,
            fonts,
            symbols: Default::default(),
            shell: Default::default(),
            revision: session.snapshot_revision(),
            m: Model {
                workspace: m,
                version: 0,
            },
            session,
            doc: Default::default(),
            panels: Default::default(),
            view: Default::default(),
            pointer: Default::default(),
            hover: Default::default(),
            index: Default::default(),
            edit: None,
            fields: Default::default(),
            ime: Default::default(),
            popup: None,
            window: host.size(),
            slot: [0.; 2],
            canvas_pixels: [0; 2],
            device_scale: 1.,
            generation: 0,
            frames: 0,
            performance: None,
            #[cfg(any(test, feature = "verify"))]
            probe: (mode.as_deref() == Some("probe")).then(Probe::new),
            #[cfg(any(test, feature = "verify"))]
            live: mode.filter(|m| m != "probe").map(crate::live::Live::new),
            active: true,
            visible: true,
            host,
            interval: None,
            wake,
            pending,
            last: Instant::now(),
            maintenance: 0.,
            fit: true,
            closed_notified: false,
        };
        s.sync(Trigger::Startup);
        s
    }
    pub fn art(&self) -> bool {
        self.m.editor.session.context.appearance_mode
    }
    pub fn present(&self) {
        self.session
            .presentation(&self.m, self.interval, self.active, self.visible)
    }
    pub fn recovery_settings_open(&self) -> bool {
        let page = &self.panels.settings;
        self.panels.page == Some(slew_app::workspace::Dialog::Settings)
            && slew_app::dialogs::settings::recovery_visible(
                page.category,
                &page.query.trim().to_lowercase(),
            )
    }
    pub fn sync(&mut self, trigger: Trigger) {
        if self.session.closed() {
            return;
        }
        if trigger == Trigger::Close {
            self.popup = None;
            self.finish_field();
            self.edit = None;
            self.ime.unmark();
            self.shell.number_preview = None;
            self.m.commands().finish_edit();
        }
        let was_loading = self.session.loading();
        let req = drain_requests(
            &mut self.m,
            &mut self.panels,
            &mut self.shell.opened,
            &mut self.shell.cancel,
        );
        let returning = req.responses.last().and_then(|(dialog, _)| {
            let row = match dialog {
                HostDialog::PluginPicker { index, .. } => Some(*index),
                _ => None,
            };
            dialog.picker().map(|picker| (picker.mode, row))
        });
        let layout = Layout {
            window: self.host.update(self.visible, &req.preferences),
            panels: self.shell.layout.take().unwrap_or(self.m.layout),
            recovery_settings_open: self.recovery_settings_open(),
        };
        if let Some(u) = self.session.synchronize(&mut self.m, trigger, req, layout) {
            self.host.set_title(u.title);
            self.doc = u.document;
            // Catalogue drags use indices into the current tool shelves.
            if self
                .placement
                .is_some_and(|drag| drag.revision != self.m.document_revision())
            {
                self.placement = None;
                self.shell.reset_pointer = true;
            }
            if u.replaced {
                self.edit = None;
                self.ime.unmark();
                self.pointer = Default::default();
                self.panels.reset();
                self.shell.reset();
                self.shell.reset_pointer = true;
                self.recenter();
            }
            self.jobs(u.analysis);
            // A library scan or mutation completes behind its own dialog.
            // Merge the last keystroke and scroll, even if typed after submit.
            let update_library = was_loading
                && u.notify
                && matches!(self.panels.host, Some(HostDialog::Libraries(_)));
            if self.panels.host.is_none() || update_library {
                let host = self.session.dialog(|| {
                    ExportPreview::capture(
                        &self.m,
                        self.view,
                        self.canvas_pixels,
                        self.device_scale,
                        self.revision,
                    )
                });
                match (host, &self.panels.host) {
                    (
                        Some(HostDialog::Libraries(mut next)),
                        Some(HostDialog::Libraries(current)),
                    ) if next.stamp.session_id == current.stamp.session_id => {
                        next.retain_view(current);
                        if next.list_key().is_some() && next.list_key() == current.list_key() {
                            self.panels.host = Some(HostDialog::Libraries(next));
                            self.restore_library_view();
                        } else {
                            self.present_host(HostDialog::Libraries(next));
                        }
                    }
                    (Some(host), _) => {
                        self.present_host(host);
                        if let Some((mode, row)) = returning {
                            self.restore_picker_focus(mode, row);
                        }
                    }
                    (None, Some(_)) => {
                        self.panels.host = None;
                        self.edit = None;
                    }
                    (None, None) => {}
                }
            }
            if !was_loading
                && self.session.loading()
                && !self.panels.open()
                && self.shell.modal.is_none()
            {
                self.shell.initial_focus = Some("dismiss".into());
                self.shell.reset_pointer = true;
            }
            if std::mem::take(&mut self.m.appearance.fit_requested) {
                self.fit = true;
            }
            let blocked = self.blocked();
            self.m.set_blocked(blocked);
            self.present();
        } else if self.session.closed() {
            self.shell.join_scans();
            eprintln!("session closed, workers joined, frames={}", self.frames);
        }
    }
    pub fn answer(&mut self, r: Response) {
        if self.panels.respond(r) {
            if self.panels.picker().is_none() {
                self.shell.clear_native_dialog();
            }
            self.edit = None;
            self.sync(Trigger::Workspace);
        }
    }
    pub fn refresh(&mut self) -> bool {
        let now = Instant::now();
        let due = now.duration_since(self.last) >= MAINTENANCE_INTERVAL;
        let load = self.session.load_ready();
        if load {
            self.sync(Trigger::Workspace)
        }
        let first_frame = self.frames == 0 && self.interval.is_none();
        if !self.pending.swap(false, Ordering::AcqRel) && !due && !load && !first_frame {
            return false;
        }
        if due || first_frame {
            self.last = now;
            self.maintenance = 0.;
            // Display has no refresh field. The pinned Rune host exposes a doc-hidden
            // safe native window. Re-query after monitor moves and mode changes.
            let rate = self
                .host
                .handle
                .borrow()
                .as_ref()
                .and_then(rune::WindowHandle::native_window)
                .and_then(|window| window.current_monitor())
                .and_then(|monitor| monitor.refresh_rate_millihertz())
                .filter(|&hz| hz > 0);
            let interval = rate.map(|hz| Duration::from_secs_f64(1000. / f64::from(hz)));
            if interval != self.interval {
                self.interval = interval;
                eprintln!("monitor refresh_millihertz={rate:?} interval={interval:?}");
                self.present();
            }
        }
        if due && self.m.retry_settings {
            // Maintenance may merge externally edited preferences on retry.
            self.m.version += 1;
        }
        let r = self.session.refresh(
            &mut self.m.workspace,
            due.then(|| self.host.update(self.visible, &[])),
            now,
            self.frames,
            self.doc.dirty,
        );
        if r.snapshot_applied {
            self.revision = r.snapshot_revision;
            // RAM imports arrive in a later simulation snapshot. Follow the
            // selected word until the user starts composing a replacement.
            if let Some(slew_app::workspace::Dialog::Memory { id, .. }) = self.panels.page
                && self.edit.is_none()
                && self.panels.hex.word == self.m.memory.value
                && let Some(data) = self.m.editor.simulation.view.memories.get(&id)
            {
                let word = format!("{:X}", data.get(self.m.memory.address));
                self.panels.hex.word.clone_from(&word);
                self.m.memory.value = word;
            }
        }
        debug_assert_eq!(self.revision, self.session.snapshot_revision());
        let jobs = self.session.jobs_active();
        if jobs || r.notify {
            self.sync(Trigger::Workspace)
        }
        if r.redraw || load {
            #[cfg(any(test, feature = "verify"))]
            let start = self
                .live
                .as_ref()
                .filter(|l| l.metrics())
                .map(|_| Instant::now());
            self.update_hover();
            #[cfg(any(test, feature = "verify"))]
            if let (Some(start), Some(live)) = (start, &mut self.live) {
                live.hover += start.elapsed();
            }
        }
        #[cfg(any(test, feature = "verify"))]
        if let Some(live) = &mut self.live {
            live.refresh += now.elapsed();
        }
        r.redraw || jobs || load
    }
    pub fn poll(&mut self, _: f64, tx: &mut Tx) -> bool {
        let scanned = self.scans(tx);
        if self.session.closed() {
            if !self.closed_notified {
                self.closed_notified = true;
                tx.quit();
            }
            return false;
        }
        self.launch_native_dialog(tx);
        self.shell.flush(tx);
        self.analysis_effects(tx);
        if std::mem::take(&mut self.shell.reset_pointer) {
            tx.cancel_pointer();
        }
        let library_scroll = self.shell.library_scroll.take();
        if let Some((list, offset)) = library_scroll
            && matches!(self.panels.host, Some(HostDialog::Libraries(_)))
        {
            tx.scroll_to_instant(list, 0., offset);
        }
        if std::mem::take(&mut self.shell.library_focus)
            && matches!(&self.panels.host, Some(HostDialog::Libraries(m)) if m.list_key().is_some() && m.busy.is_none())
            && self.edit.is_none()
        {
            if let Some((scope, key)) = self.panels.ring.target() {
                tx.focus_in_and_reveal(scope, key, true);
            } else if library_scroll.is_some() {
                // A fast scan can complete before the replacement list registers
                // its controls. Retry once after the scroll restoration frame.
                self.shell.library_focus = true;
            }
        }
        if let Some(id) = self.shell.initial_focus.take()
            && self.blocked()
            && self.edit.is_none()
            && !self.native_dialog_active()
        {
            tx.focus_in_and_reveal("dialog", id, true);
        }
        // Home, End and repeated issue jumps can target the same row after
        // a wheel scroll. Rune's selection reveal only fires on a key change.
        if let Some(row) = self.panels.grid.reveal.take() {
            use slew_app::workspace::Dialog;
            let scope = match self.panels.page {
                Some(Dialog::Pla { .. }) => Some("matrix"),
                Some(Dialog::Analysis(_) | Dialog::Generator) => Some("truth"),
                _ => None,
            };
            if let Some(scope) = scope {
                tx.scroll_into_view_in(scope, format!("row{row}"));
            }
        }
        let page = &self.panels.settings;
        if self.panels.page == Some(slew_app::workspace::Dialog::Settings)
            && self.panels.host.is_none()
        {
            let category = page.reveal_category.take();
            if let Some(i) = category {
                tx.scroll_into_view_in("categories", format!("category{i}"));
            }
            if page.reset_search_scroll.take() || category.is_some() {
                tx.scroll_to_instant("settingsList", 0., 0.);
            }
            if let Some(cmd) = page.reveal_command.take() {
                tx.scroll_center_unless_visible_in_instant(
                    "settingsList",
                    format!("bind-{}", cmd.id()),
                );
            }
        }
        let mut redraw = self.refresh() || scanned || self.shell.library_focus;
        if let Some(HostDialog::ExportPreview(v)) = &mut self.panels.host {
            v.follow(&self.m, self.revision);
        }
        if with_language(self.m.language(), || {
            self.session.update_image(&mut self.panels, &self.fonts)
        }) {
            if !self.panels.responses.is_empty() {
                self.edit = None;
                self.sync(Trigger::Workspace);
            }
            redraw = true;
        }
        self.host.flush_title(tx);
        redraw |= self.poll_menu(tx);
        if self.visible
            && let Some(overlay) = self.performance.as_mut()
        {
            redraw |= overlay.sample(self.frames, Instant::now());
        }
        #[cfg(any(test, feature = "verify"))]
        if let Some(mut live) = self.live.take() {
            redraw |= live.poll(self, tx);
            self.live = Some(live);
        }
        #[cfg(any(test, feature = "verify"))]
        if let Some(mut probe) = self.probe.take() {
            redraw |= probe.step(self, tx);
            self.probe = Some(probe);
            tx.wake_after_key(WakeKey::new(2), std::time::Duration::from_millis(12));
        }
        // Input may also commit this poll. Keep overlay and field removal immediate.
        tx.instant();
        // A keyed wake survives intervening worker and input polls. Rearm it
        // only for the initial deadline and after each maintenance pass.
        if self.maintenance <= tx.clock() {
            self.maintenance = tx.clock()
                + MAINTENANCE_INTERVAL
                    .saturating_sub(self.last.elapsed())
                    .as_secs_f64();
            tx.wake_at_key(WakeKey::new(1), self.maintenance);
        }
        redraw
    }
    pub fn recenter(&mut self) {
        self.chrome_tip = None;
        self.placement = None;
        self.popup = None;
        self.generation += 1;
        self.fit = true;
        self.index = Default::default();
        self.pointer = Default::default();
        self.hover = Default::default();
        self.edit = None;
        self.ime.unmark();
    }
    pub fn size(&mut self, w: f32, h: f32) {
        self.view.rect = RectF::from_min_size(PointF::ZERO, Vec2F::new(w, h));
        if self.fit {
            self.zoom(Zoom::Fit);
            self.fit = false;
        }
    }
    pub fn zoom(&mut self, z: Zoom) {
        if let Some(camera) = z.camera(self.view) {
            self.view.camera = camera;
        } else {
            self.m.editor.fit(
                &mut self.view.camera,
                self.view.rect.size() - Vec2F::splat(44.),
            );
            self.view.camera.pan(Vec2F::splat(22.));
        }
        self.update_hover();
    }
    pub fn update_hover(&mut self) {
        if self.pointer.at.is_none()
            && !self.pointer.captured()
            && self.hover == HoverState::default()
        {
            return;
        }
        let sample = self.pointer.sample(self.view.camera, self.view.rect);
        self.hover = with_language(self.m.language(), || {
            let mut hover = if self.art() {
                HoverState::at::<true>(&self.m, &mut self.index, &sample)
            } else {
                HoverState::at::<false>(&self.m, &mut self.index, &sample)
            };
            if let Some(title) = crate::ui::hints::describe(&self.m, &mut self.index, &sample) {
                hover.tooltip = Some(match hover.tooltip {
                    Some(details) => format!("{title}\n{details}"),
                    None => title,
                });
            }
            hover
        });
    }
    pub fn act(&mut self, a: Action, at: [f32; 2]) {
        if self.native_dialog_active() || matches!(&a, Action::Panel(e) if !self.panels.enabled(e))
        {
            return;
        }
        if matches!(
            a,
            Action::Open(..) | Action::Tool(_) | Action::Plugin(..) | Action::Issue(_)
        ) {
            self.shell.nav.focused = None
        }
        let locate = match &a {
            Action::Issue(ids) => Some(ids.clone()),
            _ => None,
        };
        let old = (self.m.active_circuit(), self.art());
        let mut layout = self.m.layout;
        let effect = with_language(self.m.language(), || {
            dispatch_action(
                ActionContext {
                    model: &mut self.m,
                    layout: &mut layout,
                    navigation: &mut self.shell.nav,
                    modal: &mut self.shell.modal,
                    collapsed: &mut self.shell.collapsed,
                    host_blocked: self.panels.host.is_some()
                        && !matches!(a, Action::Panel(_) | Action::Close),
                    loading: self.session.loading(),
                    cancel_load: &mut self.shell.cancel,
                },
                a,
            )
        });
        if layout != self.m.layout {
            self.shell.layout = Some(layout);
        }
        if effect.dismisses_popup() {
            self.popup = None;
            self.edit = None;
            self.ime.unmark();
        }
        match effect {
            Effect::Ignored => return,
            Effect::CancelLoad => {}
            Effect::Applied { clipboard, modal } => {
                if let Some(v) = clipboard {
                    self.shell.copy = Some(v)
                }
                if let Some(v) = modal {
                    self.show(v)
                }
            }
            Effect::OpenPopup { trigger, mut items } => {
                if items.is_empty()
                    && let Some(t) = trigger
                {
                    items = with_language(self.m.language(), || {
                        menus::menu_items(&self.m, &self.doc, MAC, t)
                    })
                }
                self.popup = Some(Popup::new(trigger, items, at))
            }
            Effect::ActivateMenuRow { depth, index } => return self.menu_row(depth, index, true),
            Effect::PanelEvent(e) => self.panel(e),
            Effect::OpenDialog(d) => {
                if self.panels.open_page(&mut self.m, d, self.doc.partial) {
                    self.shell.reset_pointer = true;
                    self.shell.opened.push(d)
                }
            }
            Effect::CloseOverlay => return self.dismiss(),
            Effect::AcceptModal => self.accept(),
            Effect::ShowModal(m) => self.show(m),
            Effect::FocusModal => self.focus_modal(),
            Effect::RenameCircuit(id) => self.rename(id),
            Effect::MinimizeWindow => self.host.minimize(),
            Effect::MaximizeWindow => self.host.toggle_maximized(),
            Effect::Zoom(z) => self.zoom(z),
            Effect::RevealIssues => self.shell.issues = true,
        }
        if old != (self.m.active_circuit(), self.art()) {
            self.recenter();
        }
        self.collect_effects();
        self.sync(Trigger::Workspace);
        // Switching from appearance normally schedules a full fit on the next frame.
        if let Some(ids) = locate
            && let Some(bounds) = self.m.editor.bounds_for(&ids)
        {
            self.fit = false;
            let size = self.view.rect.size();
            self.view.camera.offset = size * 0.5 - bounds.center().to_vec() * self.view.camera.zoom;
        }
        self.update_hover();
    }
    pub fn setting(&mut self, op: Op) {
        if matches!(op, Op::Confirm(Some(_))) {
            self.shell.initial_focus = Some("keepSettings".into());
        }
        self.shell.reassign = None;
        self.edit = None;
        let layout = self.m.layout;
        let (s, effects) = self.panels.setting(op, &mut self.m, self.doc.dirty, layout);
        if let Some(layout) = effects.layout {
            self.shell.layout = Some(layout)
        }
        if let Some(v) = effects.copy {
            self.shell.copy = Some(v)
        }
        self.m.apply_settings(s);
        self.sync(Trigger::Workspace);
    }
    /// The header is an explicit choice. Escape deliberately has no
    /// equivalent for the unowned startup recovery copy.
    pub fn dismiss_dialog(&mut self) {
        if matches!(self.panels.host, Some(HostDialog::Recovery(_))) {
            self.sync(Trigger::Close);
        } else if !self.panels.open() && self.shell.modal.is_none() && self.session.loading() {
            self.act(Action::CancelLoad, [0.; 2]);
        } else {
            self.dismiss();
        }
    }
    pub fn dismiss(&mut self) {
        if self.popup.take().is_some() {
            return;
        }
        self.ime.unmark();
        self.edit = None;
        if let Some(h) = &self.panels.host {
            if let Some(r) = h.escape() {
                self.answer(r)
            }
        } else if self.shell.modal.take().is_some() {
            self.sync(Trigger::Workspace)
        } else if let Some(page) = self.panels.page {
            if self.panels.request_close() {
                self.panels.close_page(&mut self.m);
                self.sync(Trigger::Workspace);
            } else {
                let key = match page {
                    slew_app::workspace::Dialog::Memory { .. } => "clear",
                    _ if self.panels.discard => "keep",
                    _ => "dismiss",
                };
                self.shell.initial_focus = Some(key.into());
            }
        }
    }
    fn text(&mut self, text: &str) -> bool {
        if self.m.text(text) {
            self.sync(Trigger::Workspace);
            true
        } else {
            false
        }
    }
    pub fn composition(&mut self, evt: &Ime) -> bool {
        if let Some(edit) = self.edit {
            // Rune delivers lifecycle events to the window even with a native
            // field focused. Drop a pending preedit if the IME goes away.
            if matches!(evt, Ime::Disabled)
                && let Some(field) = self.fields.model(edit)
            {
                field.cancel_composition();
                return true;
            }
            return false;
        }
        if self.blocked() || !input::accepts_text_input::<false>(&self.m, true) {
            return false;
        }
        match evt {
            Ime::Preedit(t, r, _) => {
                let units = |n| t.get(..n).map(|s| s.encode_utf16().count());
                self.ime
                    .replace(None, t, r.and_then(|(a, b)| Some(units(a)?..units(b)?)))
            }
            Ime::Commit(t) => self.ime.commit(None, t).is_some_and(|s| self.text(&s)),
            Ime::Disabled => {
                self.ime.unmark();
                true
            }
            _ => false,
        }
    }
    pub fn key(&mut self, e: &KeyEvent, down: bool, tx: &mut Tx) -> bool {
        if self.native_dialog_active() {
            return true;
        }
        let repeat = down && tx.key_repeat();
        if self.edit.is_some() {
            return true;
        }
        let k = match &e.key {
            Key::Text(t) if t == " " => "Space".to_owned(),
            Key::Text(t) => t.clone(),
            Key::Function(n) => format!("F{n}"),
            Key::Command(c) => c.to_string(),
            other => format!("{other:?}"),
        };
        let km = mods(e.mods);
        if down && self.panels.settings.bindings.capture.is_some() {
            let page = &mut self.panels.settings;
            let mut keys = self.m.settings.shortcuts;
            let b = &mut page.bindings;
            let key = k.to_lowercase();
            let capture = b.capture;
            b.handle_key(&mut keys, &key, km, repeat, MAC);
            // A command cannot be unbound. Reassign its owner first on a copy
            // and publish both chords together only after validation succeeds.
            if b.capture.is_none() {
                if let Some((cmd, chord)) = self.shell.reassign.take()
                    && key != "escape"
                    && key != "esc"
                    && let Err(conflict) = keys.bind(cmd, chord)
                {
                    b.error = Some((cmd, conflict));
                    b.attempted = Some(chord);
                    b.capture = Some(cmd);
                    page.reveal_command.set(Some(cmd));
                    return true;
                }
                self.m.settings.shortcuts = keys;
            }
            page.reveal_command.set(capture);
            self.sync(Trigger::Workspace);
            return true;
        }
        if e.key == Key::Tab && self.blocked() && !self.panels.trap_buttons() {
            return false;
        }
        if down && self.blocked() && self.panel_key(&k.to_lowercase(), e.mods) {
            return true;
        }
        if down && matches!(e.key, Key::Escape) {
            if let Some(HostDialog::Libraries(manager)) = &self.panels.host
                && matches!(
                    manager.page,
                    slew_app::dialogs::libraries::Page::Preview { .. }
                )
            {
                self.answer(Response::Library(slew_app::dialogs::libraries::Op::Project));
                return true;
            }
            if self.session.loading() && !self.panels.open() && self.shell.modal.is_none() {
                self.act(Action::CancelLoad, [0.; 2]);
                return true;
            }
            if self.panels.host.is_none()
                && self.shell.modal.is_none()
                && self.panels.page == Some(slew_app::workspace::Dialog::Settings)
                && self.panels.settings.escape()
            {
                self.sync(Trigger::Workspace);
                return true;
            }
            if self.blocked() || self.popup.is_some() {
                self.dismiss();
                return true;
            }
        }
        if self.blocked() || self.popup.is_some() {
            return true;
        }
        if down
            && !e.mods.cmd
            && !e.mods.ctrl
            && !e.mods.alt
            && (self.shell.nav.focused.is_some() || k == "F2")
        {
            use slew_app::workspace::catalogue::Key as Nav;
            match self
                .shell
                .nav
                .key(&self.m, self.m.layout.tab, &k.to_lowercase(), true, MAC)
            {
                Nav::Dispatch(a) => {
                    self.act(a, [0.; 2]);
                    return true;
                }
                Nav::Rename(id) => {
                    self.rename(id);
                    self.sync(Trigger::Workspace);
                    return true;
                }
                Nav::Ignore => {}
                _ => return true,
            }
        }
        let text = matches!(e.key, Key::Text(_)) && !e.mods.cmd && !e.mods.alt;
        if down
            && text
            && input::accepts_text_input::<false>(&self.m, true)
            && !input::captures_plugin_text(&self.m)
            && let Key::Text(t) = &e.key
        {
            return self.text(t);
        }
        if down && self.ime.marked_text_range().is_some() {
            return true;
        }
        if let Some(event) = input::key_event(&k, km, MAC, down, repeat) {
            let action = if self.art() {
                self.pointer.key::<true>(&self.m, event, true)
            } else {
                self.pointer.key::<false>(&self.m, event, true)
            };
            match action {
                KeyAction::Pan => {
                    self.update_hover();
                    return true;
                }
                KeyAction::ResetCamera => {
                    self.zoom(Zoom::Reset);
                    return true;
                }
                KeyAction::Paste => {
                    let generation = self.generation;
                    let focus = self.m.editor.simulation.keyboard_focus;
                    tx.read_clipboard(move |s: &mut State, c, _| {
                        if s.edit.is_none()
                            && !s.blocked()
                            && generation == s.generation
                            && focus == s.m.editor.simulation.keyboard_focus
                        {
                            s.text(c.text());
                        }
                    });
                    return true;
                }
                KeyAction::Dispatch => {
                    let old = (self.m.active_circuit(), self.art());
                    let used = self.m.key(event, MAC);
                    self.collect_effects();
                    if old != (self.m.active_circuit(), self.art()) {
                        self.recenter();
                    }
                    self.sync(Trigger::Workspace);
                    if used {
                        return true;
                    }
                }
                _ => {}
            }
        }
        down && text && matches!(&e.key,Key::Text(t) if self.text(t))
    }
    pub fn drag(&mut self, phase: rune::Phase, b: PointerButton, at: PointF, clicks: usize) {
        if b != PointerButton::Right {
            self.edit = None;
            self.ime.unmark();
            self.shell.nav.focused = None;
        }
        let v = &mut self.view;
        let sample = match phase {
            rune::Phase::Down => self.pointer.press(b, at, v.camera, v.rect),
            rune::Phase::Move => self.pointer.motion(at, &mut v.camera, v.rect),
            rune::Phase::Up => match self.pointer.release(b, clicks, at, &mut v.camera, v.rect) {
                Some(i) => i,
                None => return,
            },
        };
        // A middle drag has already cancelled any editor gesture on press.
        // Avoid synchronizing the whole document for each camera sample.
        // Release still applies the last displacement and refreshes hover.
        if phase == rune::Phase::Move && b == PointerButton::Middle && sample.panning {
            return;
        }
        let old = self.m.active_circuit();
        self.m.interact(&sample);
        if old != self.m.active_circuit() {
            self.recenter();
        }
        if sample.secondary_clicked {
            self.popup = Some(Popup::new(
                None,
                with_language(self.m.language(), || {
                    menus::context_menu_items(&self.m, MAC)
                }),
                [self.slot[0] + at.x, self.slot[1] + at.y],
            ));
        }
        self.update_hover();
        self.sync(Trigger::Workspace);
    }
}
