use crate::{MAC, bench::Probe};
use rune::{Ime, Key, KeyEvent, Mods, Tx, WakeKey};
use slew_app::{
    DesktopSession, Layout, MAINTENANCE_INTERVAL, Preferences, Trigger, WorkspaceState,
    dialogs::{DialogState, ExportPreview, Response, settings::Op},
    input::{self, Composition, HoverState, KeyAction, KeyModifiers, Pointer, PointerButton},
    inspector::{Form, Number, Value},
    menus::{self, Item},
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
    Channel(usize),
    Argument(usize),
    Input(slew_core::Id, u8),
    Text(usize, usize),
    Number(usize, Number),
}
pub struct Popup {
    pub items: Vec<Item>,
    pub at: [f32; 2],
}
pub struct State {
    pub shell: crate::shell::Shell,
    pub revision: u64,
    paste: bool,
    pub m: WorkspaceState,
    pub session: DesktopSession,
    pub doc: DocumentView,
    pub panels: DialogState,
    pub view: Viewport,
    pub pointer: Pointer,
    pub hover: HoverState,
    index: HoverIndex,
    pub edit: Option<Edit>,
    pub draft: String,
    pub ime: Composition,
    pub popup: Option<Popup>,
    pub window: (f32, f32),
    pub slot: [f32; 2],
    pub generation: u64,
    pub frames: u64,
    pub probe: Option<Probe>,
    pub live: Option<crate::live::Live>,
    pub active: bool,
    pub visible: bool,
    pub native: std::rc::Rc<std::cell::RefCell<Option<rune::WindowHandle>>>,
    interval: Option<Duration>,
    pub wake: Arc<OnceLock<rune::Waker>>,
    pending: Arc<AtomicBool>,
    last: Instant,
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
    pub fn new(path: Option<PathBuf>, mode: Option<String>) -> Self {
        let mut m = WorkspaceState::default();
        let prefs = if cfg!(test) {
            Preferences::at(None, &mut m)
        } else {
            Preferences::load(&mut m)
        };
        let wake = Arc::new(OnceLock::<rune::Waker>::new());
        let signal = wake.clone();
        let pending = Arc::new(AtomicBool::new(false));
        let ready = pending.clone();
        let session = DesktopSession::start(&mut m, prefs, path, move || {
            if !ready.swap(true, Ordering::AcqRel)
                && let Some(w) = signal.get()
            {
                w()
            }
        })
        .expect("desktop startup");
        let mut s = Self {
            shell: Default::default(),
            revision: session.snapshot_revision(),
            paste: false,
            m,
            session,
            doc: Default::default(),
            panels: Default::default(),
            view: Default::default(),
            pointer: Default::default(),
            hover: Default::default(),
            index: Default::default(),
            edit: None,
            draft: String::new(),
            ime: Default::default(),
            popup: None,
            window: crate::SIZE,
            slot: [0.; 2],
            generation: 0,
            frames: 0,
            probe: (mode.as_deref() == Some("probe")).then(Probe::new),
            live: mode.filter(|m| m != "probe").map(crate::live::Live::new),
            active: true,
            visible: true,
            native: Default::default(),
            interval: None,
            wake,
            pending,
            last: Instant::now(),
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
    pub fn sync(&mut self, trigger: Trigger) {
        if self.session.closed() {
            return;
        }
        let req = drain_requests(
            &mut self.m,
            &mut self.panels,
            &mut self.shell.opened,
            &mut self.shell.cancel,
        );
        let mut window = self.session.window();
        (window.width, window.height) = self.window;
        let layout = Layout {
            window,
            panels: self.shell.layout.take().unwrap_or(self.m.layout),
            ..Default::default()
        };
        if let Some(u) = self.session.synchronize(&mut self.m, trigger, req, layout) {
            self.doc = u.document;
            if u.replaced {
                self.panels.reset();
                self.shell.reset();
                self.recenter();
            }
            self.jobs(u.analysis);
            if self.panels.host.is_none()
                && let Some(host) = self
                    .session
                    .dialog(|| ExportPreview::new(self.view.camera, self.m.settings.show_grid))
            {
                self.present_host(host);
            }
            if std::mem::take(&mut self.m.appearance.fit_requested) {
                self.fit = true;
            }
            self.m.set_blocked(self.blocked());
            self.present();
        } else if self.session.closed() {
            self.shell.join_scans();
            eprintln!("session closed, workers joined, frames={}", self.frames);
        }
    }
    pub fn answer(&mut self, r: Response) {
        if self.panels.respond(r) {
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
        if !self.pending.swap(false, Ordering::AcqRel) && !due && !load {
            return false;
        }
        if due {
            self.last = now;
            // Display has no refresh field. The pinned Rune host exposes a doc-hidden
            // safe native window. Re-query after monitor moves and mode changes.
            let rate = self
                .native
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
        let r = self.session.refresh(
            &mut self.m,
            due.then(|| {
                let mut window = self.session.window();
                (window.width, window.height) = self.window;
                window
            }),
            now,
            self.frames,
            self.doc.dirty,
        );
        if r.snapshot_applied {
            self.revision = r.snapshot_revision;
        }
        debug_assert_eq!(self.revision, self.session.snapshot_revision());
        let jobs = self.session.jobs_active();
        if jobs || r.notify {
            self.sync(Trigger::Workspace)
        }
        if r.redraw || load {
            self.update_hover()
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
        self.shell.flush(tx);
        if std::mem::take(&mut self.paste) {
            let edit = self.edit;
            tx.read_clipboard(move |s: &mut State, c, _| {
                if s.edit == edit && edit.is_some() {
                    s.text(c.text());
                }
            });
        }
        tx.instant();
        let mut redraw = self.refresh() || scanned;
        if let Some(mut live) = self.live.take() {
            redraw |= live.poll(self, tx);
            self.live = Some(live);
        }
        if let Some(mut probe) = self.probe.take() {
            redraw |= probe.step(self, tx);
            self.probe = Some(probe);
            tx.wake_after_key(WakeKey::new(2), std::time::Duration::from_millis(12));
        }
        tx.wake_after_key(
            WakeKey::new(1),
            MAINTENANCE_INTERVAL.saturating_sub(self.last.elapsed()),
        );
        redraw
    }
    pub fn recenter(&mut self) {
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
        let sample = self.pointer.sample(self.view.camera, self.view.rect);
        self.hover = with_language(self.m.language(), || {
            if self.art() {
                HoverState::at::<true>(&self.m, &mut self.index, &sample)
            } else {
                HoverState::at::<false>(&self.m, &mut self.index, &sample)
            }
        });
    }
    pub fn act(&mut self, a: Action, at: [f32; 2]) {
        if matches!(
            a,
            Action::Open(..) | Action::Tool(_) | Action::Plugin(..) | Action::Issue(_)
        ) {
            self.shell.nav.focused = None
        }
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
                self.popup = Some(Popup { items, at })
            }
            Effect::ActivateMenuRow { depth, index } => {
                if depth == 0
                    && let Some(i) = self.popup.as_ref().and_then(|p| p.items.get(index))
                    && i.enabled
                {
                    return self.act(i.action.clone(), at);
                }
            }
            Effect::PanelEvent(e) => self.panel(e),
            Effect::OpenDialog(d) => {
                if self.panels.open_page(&mut self.m, d, self.doc.partial) {
                    self.shell.opened.push(d)
                }
            }
            Effect::CloseOverlay => return self.dismiss(),
            Effect::AcceptModal => self.accept(),
            Effect::ShowModal(m) => self.show(m),
            Effect::FocusModal => self.focus_modal(),
            Effect::RenameCircuit(id) => self.rename(id),
            Effect::MinimizeWindow => self.shell.maximize = Some(false),
            Effect::MaximizeWindow => self.shell.maximize = Some(true),
            Effect::Zoom(z) => self.zoom(z),
            Effect::RevealIssues => self.shell.issues = true,
        }
        if old != (self.m.active_circuit(), self.art()) {
            self.recenter();
        }
        self.collect_effects();
        self.sync(Trigger::Workspace);
        self.update_hover();
    }
    pub fn setting(&mut self, op: Op) {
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
    pub fn dismiss(&mut self) {
        self.ime.unmark();
        self.edit = None;
        if self.popup.take().is_some() {
            return;
        }
        if let Some(h) = &self.panels.host {
            if let Some(r) = h.escape() {
                self.answer(r)
            }
        } else if self.shell.modal.take().is_some() {
            self.sync(Trigger::Workspace)
        } else if self.panels.page.is_some() && self.panels.request_close() {
            self.panels.close_page(&mut self.m);
            self.sync(Trigger::Workspace);
        }
    }
    pub fn begin(&mut self, edit: Edit, value: String) {
        self.edit = Some(edit);
        self.draft = value;
        self.ime.unmark();
    }
    fn finish(&mut self) {
        let (i, v) = match self.edit {
            Some(Edit::Panel(slew_app::dialogs::Input::ThemeColor(slot))) => {
                if let Some(rgb) = slew_app::workspace::interaction::parse_color(&self.draft, 3) {
                    self.m.preview_color(slot, rgb.try_into().unwrap());
                    self.m.finish_color(true);
                    self.edit = None;
                    self.sync(Trigger::Workspace)
                }
                return;
            }
            Some(Edit::Panel(slew_app::dialogs::Input::Number(i))) => {
                use slew_app::dialogs::settings;
                if let Some(value) =
                    settings::spin(i, self.m.settings).and_then(|n| n.parse(&self.draft))
                {
                    let mut prefs = self.m.settings;
                    settings::assign_number(
                        &slew_editor::settings::registry::REGISTRY[i],
                        &mut prefs,
                        value as u32,
                    );
                    self.setting(Op::Set(i, Box::new(prefs)))
                }
                return;
            }
            Some(Edit::Input(id, bits)) => {
                if let Some(value) = slew_editor::simulation::parse_input(&self.draft, bits) {
                    self.m
                        .editor
                        .simulation
                        .actions
                        .push(slew_editor::SimulationAction::SetInput { id, value });
                    self.edit = None;
                    self.sync(Trigger::Workspace)
                }
                return;
            }
            Some(Edit::Argument(n)) => {
                if let Some(slew_app::inspector::Row::Argument(id, key, _, _)) =
                    Form::build(&self.m).rows.into_iter().nth(n)
                {
                    self.m
                        .editor
                        .simulation
                        .plugin_arguments
                        .insert((id, key), self.draft.clone());
                }
                self.edit = None;
                return;
            }
            Some(Edit::Text(i, n)) => (i, Value::Text(self.draft.chars().take(n).collect())),
            Some(Edit::Number(i, n)) => {
                if let Some(v) = n.parse(&self.draft) {
                    (i, Value::Number(v))
                } else {
                    return;
                }
            }
            _ => {
                self.edit = None;
                return;
            }
        };
        Form::apply(&mut self.m, i, v, false);
        self.edit = None;
        self.sync(Trigger::Workspace)
    }
    fn text(&mut self, text: &str) -> bool {
        if let Some(e) = self.edit {
            self.draft.push_str(text);
            self.typed(e);
            return true;
        }
        if self.m.text(text) {
            self.sync(Trigger::Workspace);
            true
        } else {
            false
        }
    }
    pub fn composition(&mut self, evt: &Ime) -> bool {
        if self.edit.is_none() && !input::accepts_text_input::<false>(&self.m, true) {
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
    pub fn key(&mut self, e: &KeyEvent, down: bool, repeat: bool) -> bool {
        let k = match &e.key {
            Key::Text(t) if t == " " => "Space".to_owned(),
            Key::Text(t) => t.clone(),
            Key::Function(n) => format!("F{n}"),
            Key::Command(c) => c.to_string(),
            other => format!("{other:?}"),
        };
        let km = mods(e.mods);
        if down
            && self.panels.settings.bindings.handle_key(
                &mut self.m.settings.shortcuts,
                &k.to_lowercase(),
                km,
                repeat,
                MAC,
            )
        {
            self.sync(Trigger::Workspace);
            return true;
        }
        if down && self.blocked() && self.panel_key(&k.to_lowercase(), e.mods) {
            return true;
        }
        if down && matches!(e.key, Key::Escape) {
            if let Some(edit) = self.edit.take() {
                if let Edit::Panel(f) = edit {
                    self.panels.cancel_rename(f);
                }
                self.shell.invalid = false;
                self.ime.unmark();
                return true;
            }
            if self.session.loading() && self.panels.host.is_none() {
                self.act(Action::CancelLoad, [0.; 2]);
                return true;
            }
            if self.panels.host.is_none()
                && self.panels.page == Some(slew_app::workspace::Dialog::Settings)
                && self.panels.settings.escape()
            {
                return true;
            }
            if self.blocked() || self.popup.is_some() {
                self.dismiss();
                return true;
            }
        }
        if self.edit.is_some() {
            if down {
                match &e.key {
                    _ if e.mods.cmd || e.mods.ctrl => match k.to_lowercase().as_str() {
                        "c" | "x" => {
                            self.shell.copy = Some(self.draft.clone());
                            if k.eq_ignore_ascii_case("x") {
                                self.draft.clear();
                                self.text("");
                            }
                        }
                        "v" => self.paste = true,
                        _ => {}
                    },
                    Key::Enter => self.finish(),
                    Key::Backspace => {
                        self.draft.pop();
                        self.text("");
                    }
                    Key::Text(t) if !e.mods.cmd => {
                        self.text(t);
                    }
                    _ => {}
                }
            }
            return true;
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
        self.edit = None;
        self.ime.unmark();
        self.shell.nav.focused = None;
        let v = &mut self.view;
        let sample = match phase {
            rune::Phase::Down => self.pointer.press(b, at, v.camera, v.rect),
            rune::Phase::Move => self.pointer.motion(at, &mut v.camera, v.rect),
            rune::Phase::Up => match self.pointer.release(b, clicks, at, &mut v.camera, v.rect) {
                Some(i) => i,
                None => return,
            },
        };
        let old = self.m.active_circuit();
        self.m.interact(&sample);
        if old != self.m.active_circuit() {
            self.recenter();
        }
        if sample.secondary_clicked {
            self.popup = Some(Popup {
                at: [self.slot[0] + at.x, self.slot[1] + at.y],
                items: with_language(self.m.language(), || {
                    menus::context_menu_items(&self.m, MAC)
                }),
            });
        }
        self.update_hover();
        self.sync(Trigger::Workspace);
    }
}
