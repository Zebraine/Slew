use super::bindings::Bindings;
use super::*;
use logisim_core::{GateSize, Radix, plugin::PluginSource};
use logisim_editor::{
    Accent, DefaultZoom, Density, FontPreset, Language, RecoveryView, Settings, SettingsFileAction,
    SignalPalette, SignalTone, SimulationMode, SnapshotState, ThemeMode, TickHz, UiScale,
    WasmEnginePreference,
    settings::{
        recovery::utc_time,
        registry::{Category, Control, Entry, REGISTRY},
    },
    shortcuts::Command,
};
use std::path::PathBuf;

/// Host-local status. Never written to the project or undo history.
pub struct HostInfo {
    pub recovery: RecoveryView,
    pub config_path: Option<String>,
    pub config_error: Option<String>,
    pub fallback_directory: Option<PathBuf>,
    pub fallback_sources: Vec<PluginSource>,
    pub requested_engine: WasmEnginePreference,
    pub active_engine: WasmEnginePreference,
    pub wasmtime_available: bool,
}
impl Default for HostInfo {
    fn default() -> Self {
        Self {
            recovery: Default::default(),
            config_path: None,
            config_error: None,
            fallback_directory: None,
            fallback_sources: vec![],
            requested_engine: Default::default(),
            active_engine: Default::default(),
            wasmtime_available: true,
        }
    }
}
impl HostInfo {
    fn restart(&self, s: Settings) -> bool {
        self.wasmtime_available && self.active_engine != s.wasm_engine
    }
}
pub(super) fn engine(e: WasmEnginePreference) -> &'static str {
    match e {
        WasmEnginePreference::Wasmi => "wasmi",
        WasmEnginePreference::Wasmtime => "wasmtime",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreferenceRequest {
    Retry,
    ResetLayout,
    ClearPluginFallback,
}
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Confirm {
    Defaults,
    Shortcuts,
    Recovery,
}
#[derive(Default)]
pub(super) struct Page {
    pub category: Category,
    pub query: String,
    pub bindings: Bindings,
    confirm: Option<Confirm>,
    recovery: Option<RecoveryView>,
}
impl Page {
    pub fn at(category: Category) -> Self {
        Self {
            category,
            ..Self::default()
        }
    }
    pub fn search(&mut self, text: &str) {
        self.query = text.into();
        self.bindings = Default::default();
        self.confirm = None
    }
    pub fn escape(&mut self) -> bool {
        if self.confirm.take().is_some() {
            true
        } else if !self.query.is_empty() {
            self.search("");
            true
        } else {
            false
        }
    }
}
#[derive(Clone)]
pub(crate) enum Op {
    Category(Category),
    Set(usize, Box<Settings>),
    Step(usize, i32),
    ToggleTicks,
    Capture(Command),
    Restore(Command),
    Confirm(Option<Confirm>),
    Apply(Confirm),
    Host(PreferenceRequest),
    Copy(String),
}
fn setting(op: Op) -> Action {
    Action::Panel(Event::Settings(op))
}
pub(crate) fn spin(i: usize, s: Settings) -> Option<crate::inspector::Number> {
    number(&REGISTRY[i], s).map(|(value, min, max)| crate::inspector::Number {
        value: value.into(),
        min: min.into(),
        max: max.into(),
        hex: false,
        step: 1,
    })
}
pub(crate) fn unit(i: usize) -> Option<&'static str> {
    matches!(REGISTRY[i].control, Control::Frequency).then_some("Hz")
}
fn number(entry: &Entry, mut s: Settings) -> Option<(u32, u32, u32)> {
    Some(match &entry.control {
        Control::Integer(field, r) => (*field(&mut s) as u32, *r.start() as u32, *r.end() as u32),
        Control::Frequency => (s.tick_hz.get(), 1, logisim_editor::MAX_TICK_HZ),
        Control::FontSize => (s.default_font_size.unwrap_or(14) as u32, 8, 32),
        Control::AutosaveMinutes => (s.files.autosave_minutes as u32, 1, 30),
        Control::RecentLimit => (s.workspace.recent_limit as u32, 1, 20),
        _ => return None,
    })
}
fn assign_number(entry: &Entry, s: &mut Settings, n: u32) {
    let Some((_, min, max)) = number(entry, *s) else {
        return;
    };
    let n = n.clamp(min, max);
    match entry.control {
        Control::Integer(field, _) => *field(s) = n as u8,
        Control::Frequency => s.tick_hz = TickHz::new(n).unwrap(),
        Control::FontSize => s.default_font_size = Some(n as u8),
        Control::AutosaveMinutes => s.files.autosave_minutes = n as u8,
        Control::RecentLimit => s.workspace.recent_limit = n as usize,
        _ => {}
    }
}
impl GpuiWorkspace {
    pub fn recovery_settings_open(&self) -> bool {
        self.panels.page == Some(Dialog::Settings)
            && self.panels.settings.category == Category::Files
            && self.panels.settings.query.trim().is_empty()
    }
    pub fn select_settings_category(&mut self, c: Category, cx: &mut Context<Self>) {
        self.edit = None;
        self.panels.settings = Page::at(c);
        cx.notify()
    }
    pub(super) fn set_number(&mut self, i: usize, value: &str, cx: &mut Context<Self>) {
        if let Ok(n) = value.trim().parse() {
            let mut s = self.settings(cx);
            assign_number(&REGISTRY[i], &mut s, n);
            self.set_settings(s, cx)
        }
    }
    pub(super) fn setting(&mut self, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        let mut s = self.settings(cx);
        let page = &mut self.panels.settings;
        if !matches!(op, Op::Capture(_)) {
            page.bindings = Default::default()
        }
        match op {
            Op::Category(c) => *page = Page::at(c),
            Op::Set(i, value) => REGISTRY[i].copy(&mut s, *value),
            Op::Step(i, delta) => {
                if let Some((n, ..)) = number(&REGISTRY[i], s) {
                    assign_number(&REGISTRY[i], &mut s, n.saturating_add_signed(delta))
                }
            }
            Op::ToggleTicks => self.model.update(cx, |m, _| {
                let sim = &mut m.editor.simulation;
                if sim.view.has_clocks {
                    sim.actions
                        .push(logisim_editor::SimulationAction::ToggleTicks)
                }
            }),
            Op::Capture(c) => {
                page.bindings = Bindings {
                    capture: Some(c),
                    error: None,
                };
                page.confirm = None;
                w.focus(&self.focus, cx)
            }
            Op::Restore(c) => page
                .bindings
                .bind(&mut s.shortcuts, c, Some(c.default_chord())),
            Op::Confirm(c) => {
                page.confirm = c;
                page.recovery = (c == Some(Confirm::Recovery))
                    .then(|| self.model.read(cx).host.recovery.clone())
            }
            Op::Apply(c) if page.confirm.take() == Some(c) => match c {
                Confirm::Defaults => s = Settings::default(),
                Confirm::Shortcuts => s.shortcuts = Default::default(),
                Confirm::Recovery => {
                    if self.model.read(cx).host.recovery.can_clear()
                        && page.recovery.as_ref() == Some(&self.model.read(cx).host.recovery)
                    {
                        let disabled_autosave = self.document.dirty && s.files.autosave;
                        if disabled_autosave {
                            s.files.autosave = false
                        }
                        self.model.update(cx, |m, _| {
                            m.file_actions
                                .push(FileAction::ClearRecovery { disabled_autosave })
                        });
                    }
                }
            },
            Op::Apply(_) => {}
            Op::Host(request) => {
                match request {
                    PreferenceRequest::ResetLayout => self.set_layout(Default::default(), cx),
                    PreferenceRequest::ClearPluginFallback => self
                        .model
                        .update(cx, |m, _| m.host.fallback_directory = None),
                    PreferenceRequest::Retry => {}
                }
                self.panels.preferences.push(request)
            }
            Op::Copy(path) => cx.write_to_clipboard(gpui::ClipboardItem::new_string(path)),
        }
        self.set_settings(s, cx)
    }
}
impl Ui<'_> {
    pub(super) fn settings_view(&self) -> Div {
        let page = &self.ws.panels.settings;
        let h = &self.model.host;
        let q = page.query.trim().to_lowercase();
        let s = self.skin;
        let compact = self.panel_width() < 660.;
        let mut sidebar = if compact {
            self.line()
        } else {
            column().w(s.px(160.)).flex_shrink_0().gap(s.gap())
        };
        for c in Category::ALL {
            sidebar = sidebar.child(
                self.toggle(
                    c.label(),
                    page.category == c && q.is_empty(),
                    setting(Op::Category(c)),
                )
                .justify_start(),
            )
        }
        let mut content = column().gap(s.gap()).flex_1();
        if let Some(error) = &h.config_error {
            content = content.child(
                self.section(tr("Settings need attention."))
                    .child(self.warning(tr(error)))
                    .child(self.line().child(self.btn(
                        "Retry",
                        true,
                        Event::Settings(Op::Host(PreferenceRequest::Retry)),
                    ))),
            )
        }
        let mut found = false;
        if !q.is_empty() {
            content = content.child(tr("Search results"))
        }
        for c in Category::ALL {
            if c == Category::Shortcuts
                && (page.category == c || !q.is_empty())
                && let Some(bindings) = self.shortcuts(&q)
            {
                found = true;
                content = content.child(bindings);
            }
            let mut entries = REGISTRY
                .iter()
                .enumerate()
                .filter(|(_, e)| e.category == c && e.visible(page.category, &q))
                .peekable();
            if entries.peek().is_some() {
                found = true;
                let mut section = self.section(c.label());
                for (i, e) in entries {
                    section = section.child(self.setting_row(i, e))
                }
                content = content.child(section)
            }
        }
        if q.is_empty() {
            match page.category {
                Category::Advanced => {
                    found = true;
                    content = content.child(self.advanced())
                }
                Category::Workspace => content = content.child(self.recent_projects()),
                Category::Files => content = content.child(self.recovery_card()),
                _ => {}
            }
        }
        if (q.is_empty() && page.category == Category::Advanced)
            || (!q.is_empty()
                && [
                    "plugins.fallback_directory",
                    "Plugin fallback directory",
                    tr("Plugin fallback directory"),
                ]
                .iter()
                .any(|label| label.to_lowercase().contains(&q)))
        {
            found = true;
            let help = "When both project paths fail, try the same .wasm file name in this folder. Subfolders are skipped. Confirm in Project Options to update the project path.";
            let mut card = self
                .section(tr("Plugin fallback directory"))
                .child(self.note(tr(help)));
            if let Some(path) = &h.fallback_directory {
                card = card.child(self.copy_line(&path.to_string_lossy()))
            } else {
                card = card.child(tr("Not set"))
            }
            content = content.child(
                card.child(
                    self.line()
                        .child(self.btn(
                            "Choose…",
                            true,
                            Event::File(FileAction::ChoosePluginFallback),
                        ))
                        .child(self.btn(
                            "Clear",
                            h.fallback_directory.is_some(),
                            Event::Settings(Op::Host(PreferenceRequest::ClearPluginFallback)),
                        )),
                ),
            )
        }
        if !found {
            content = content.child(tr("No settings match"))
        }
        let search = self
            .line()
            .child(self.field(Input::Query, &page.query, 256))
            .child(self.btn(
                "Clear search",
                !page.query.is_empty(),
                Event::Settings(Op::Category(page.category)),
            ));
        let pane = if compact {
            column()
        } else {
            row().items_start()
        };
        let pane = pane
            .gap(s.gap())
            .flex_1()
            .child(sidebar.id("settings-nav").max_h_full().overflow_y_scroll())
            .child(
                content
                    .h_full()
                    .id((
                        "settings-list",
                        if q.is_empty() {
                            page.category as usize
                        } else {
                            99
                        },
                    ))
                    .overflow_y_scroll(),
            );
        let body = column()
            .gap(s.gap())
            .h(s.px((self.panel_height() - 132.).max(140.)))
            .child(search)
            .child(pane);
        self.frame(
            tr("Settings"),
            body,
            self.line()
                .child(self.note(tr(if h.config_error.is_some() {
                    "Settings need attention."
                } else {
                    "Saved automatically"
                })))
                .child(self.btn("Close", true, Event::Close)),
        )
    }
    fn setting_row(&self, i: usize, entry: &Entry) -> Div {
        let s = self.model.settings;
        let enabled = !matches!(entry.control, Control::AutosaveMinutes) || s.files.autosave;
        let mut heading = self.line().child(
            label(tr(entry.label))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .flex_1(),
        );
        if entry.changed(s, Settings::default()) {
            heading = heading.child(hint(
                self.button(
                    "↺",
                    Button::Icon,
                    enabled,
                    setting(Op::Set(i, Box::default())),
                ),
                self.skin,
                tr("Reset to default").into(),
            ))
        }
        let mut b = self
            .stack()
            .pt(self.skin.gap())
            .border_t_1()
            .border_color(color(self.skin.p.hairline))
            .child(heading)
            .child(self.setting_control(i, entry, s, enabled))
            .child(self.note(tr(entry.help)));
        if matches!(entry.control, Control::WasmEngine) {
            let h = &self.model.host;
            b = b.child(tf!(
                "Requested: {} · Active: {}",
                engine(h.requested_engine),
                engine(h.active_engine)
            ));
            if !h.wasmtime_available {
                b = b.child(tr(
                    "Using wasmi because this build does not include Wasmtime.",
                ))
            } else if h.restart(s) {
                b = b.child(
                    self.line()
                        .child(tr("Takes effect after restart."))
                        .child(self.primary("Restart now", true, Event::File(FileAction::Restart))),
                )
            }
        }
        b
    }
    fn setting_control(&self, i: usize, e: &Entry, mut s: Settings, enabled: bool) -> Div {
        let mut line = self.line();
        let set = |value| setting(Op::Set(i, Box::new(value)));
        if let Some((value, min, max)) = number(e, s) {
            if matches!(e.control, Control::FontSize) {
                let auto = s.default_font_size.is_none();
                let mut next = s;
                next.default_font_size = auto.then_some(14);
                line = line.child(self.checkbox(tr("Auto"), auto, set(next)));
                if auto {
                    return line;
                }
            }
            return line
                .child(self.button(
                    "−",
                    Button::Secondary,
                    enabled && value > min,
                    setting(Op::Step(i, -1)),
                ))
                .child(row().w(self.skin.px(88.)).child(if enabled {
                    self.field(Input::Number(i), value.to_string(), 10)
                } else {
                    self.note(value.to_string())
                }))
                .child(self.button(
                    "+",
                    Button::Secondary,
                    enabled && value < max,
                    setting(Op::Step(i, 1)),
                ));
        }
        macro_rules! choices {
            ($field:ident, $options:expr, $v:ident, $label:expr) => {{
                for $v in $options {
                    let mut next = s;
                    next.$field = $v;
                    line = line.child(self.toggle($label, s.$field == $v, set(next)));
                }
            }};
        }
        match e.control {
            Control::Language => choices!(language, Language::ALL, v, v.name()),
            Control::Theme => {
                choices!(
                    theme,
                    [ThemeMode::Light, ThemeMode::Dark],
                    v,
                    tr(if v == ThemeMode::Dark {
                        "Dark"
                    } else {
                        "Light"
                    })
                )
            }
            Control::Density => choices!(density, Density::ALL, v, v.label()),
            Control::Accent => choices!(accent, Accent::ALL, v, v.label()),
            Control::Scale => {
                let items = UiScale::ALL
                    .into_iter()
                    .map(|v| {
                        crate::workspace::Item::new(
                            format!("{}%", v.percent()),
                            set(Settings { ui_scale: v, ..s }),
                        )
                        .selected(s.ui_scale == v)
                    })
                    .collect();
                line = line.child(row().w(self.skin.px(120.)).child(self.select(
                    crate::workspace::Trigger::Setting(i),
                    format!("{}%", s.ui_scale.percent()),
                    items,
                )));
            }
            Control::SignalPalette => {
                choices!(signal_palette, SignalPalette::ALL, v, v.name());
                use SignalTone::*;
                for tone in [Low, High, Bus, Unknown, Error, WidthMismatch] {
                    line = line.child(
                        div()
                            .size(self.skin.px(10.))
                            .rounded_full()
                            .bg(color(s.signal_palette.ink(s.theme, tone))),
                    )
                }
            }
            Control::Mode => {
                // In v17 stable mode selects propagation automatically during preflight.
                choices!(simulation_mode, SimulationMode::ALL, v, v.name());
                let view = &self.model.editor.simulation.view;
                line = line.child(self.switch(
                    i,
                    tr("Automatic ticks"),
                    view.automatic_ticks,
                    view.has_clocks,
                    setting(Op::ToggleTicks),
                ))
            }
            Control::Zoom => {
                choices!(
                    default_zoom,
                    [DefaultZoom::Fit, DefaultZoom::Actual],
                    v,
                    if v == DefaultZoom::Fit {
                        tr("Fit to canvas")
                    } else {
                        "100%"
                    }
                )
            }
            Control::ProbeRadix => choices!(default_probe_radix, Radix::ALL, v, tr(v.name())),
            Control::GateSize => {
                choices!(
                    default_gate_size,
                    [GateSize::Narrow, GateSize::Medium, GateSize::Wide],
                    v,
                    tr(v.name())
                )
            }
            Control::FontFamily => {
                choices!(
                    default_font_family,
                    [FontPreset::Dialog, FontPreset::Monospace, FontPreset::Serif],
                    v,
                    tr(v.family())
                )
            }
            Control::WasmEngine => {
                use WasmEnginePreference::{Wasmi, Wasmtime};
                for v in [Wasmtime, Wasmi] {
                    line = line.child(self.button(
                        if v == Wasmi {
                            "wasmi"
                        } else {
                            tr("Wasmtime (default)")
                        },
                        if s.wasm_engine == v {
                            Button::Selected
                        } else {
                            Button::Secondary
                        },
                        v == Wasmi || self.model.host.wasmtime_available,
                        set(Settings {
                            wasm_engine: v,
                            ..s
                        }),
                    ))
                }
            }
            Control::Toggle(f) => {
                let on = *f(&mut s);
                *f(&mut s) = !on;
                line = line.child(self.switch(
                    i,
                    tr(if on { "On" } else { "Off" }),
                    on,
                    enabled,
                    set(s),
                ))
            }
            Control::FontStyle => {
                line = line
                    .child(self.checkbox(
                        tr("Bold"),
                        s.default_font_bold,
                        set(Settings {
                            default_font_bold: !s.default_font_bold,
                            ..s
                        }),
                    ))
                    .child(self.checkbox(
                        tr("Italic"),
                        s.default_font_italic,
                        set(Settings {
                            default_font_italic: !s.default_font_italic,
                            ..s
                        }),
                    ))
            }
            Control::FontSize
            | Control::RecentLimit
            | Control::AutosaveMinutes
            | Control::Frequency
            | Control::Integer(..) => unreachable!("numeric setting"),
        }
        line
    }
    pub(super) fn copy_line(&self, text: &str) -> Div {
        self.line().child(label(text).flex_1()).child(hint(
            self.btn("Copy path", true, Event::Settings(Op::Copy(text.into()))),
            self.skin,
            text.into(),
        ))
    }
    fn advanced(&self) -> Div {
        let mut b = self.section(tr("Configuration")).child(tf!(
            "Configuration version {}",
            logisim_editor::CONFIG_VERSION
        ));
        if let Some(p) = &self.model.host.config_path {
            b = b.child(self.copy_line(p))
        } else {
            b = b.child(tr("User configuration directory is unavailable."))
        }
        let transfer = "Transfer preferences as JSON. Recent projects, window geometry and panel layout stay on this computer.";
        let reset =
            "Restore default preferences. Your current circuit and workspace layout are preserved.";
        b.child(
            self.line()
                .child(self.btn(
                    "Export settings…",
                    true,
                    Event::File(FileAction::Settings(SettingsFileAction::Export)),
                ))
                .child(self.btn(
                    "Import settings…",
                    true,
                    Event::File(FileAction::Settings(SettingsFileAction::Import)),
                )),
        )
        .child(self.note(tr(transfer)))
        .child(self.confirm(
            Confirm::Defaults,
            "Reset all",
            "Reset all settings to their defaults?",
        ))
        .child(self.note(tr(reset)))
    }
    fn recent_projects(&self) -> Div {
        let mut b = self.section(tr("Recent Projects"));
        if self.model.recent.is_empty() {
            b = b.child(tr("No recent projects"))
        }
        for (i, path) in self
            .model
            .recent
            .iter()
            .take(self.model.settings.workspace.recent_limit)
            .enumerate()
        {
            b = b.child(hint(
                self.button(
                    path,
                    Button::Ghost,
                    true,
                    Action::Panel(Event::File(FileAction::OpenRecent(i))),
                )
                .justify_start()
                .max_w_full(),
                self.skin,
                path.clone(),
            ))
        }
        b.child(
            self.line()
                .child(self.btn(
                    "Clear recent",
                    !self.model.recent.is_empty(),
                    Event::File(FileAction::ClearRecent),
                ))
                .child(self.btn(
                    "Reset workspace layout",
                    true,
                    Event::Settings(Op::Host(PreferenceRequest::ResetLayout)),
                )),
        )
    }
    pub(super) fn recovery_details(&self, r: &RecoveryView) -> Div {
        let mut b = self.stack();
        b = match &r.state {
            SnapshotState::Empty => b.child(tr("No recovery snapshot")),
            SnapshotState::Available { source, saved_at } => b
                .child(source.clone().unwrap_or_else(|| tr("Untitled").into()))
                .child(self.note(tf!("Saved at {}", utc_time(*saved_at)))),
            SnapshotState::Damaged => b.child(tr("Damaged recovery snapshot")),
            SnapshotState::Unavailable { .. } => b.child(tr("Recovery storage unavailable")),
        };
        if let Some(error) = &r.error {
            b = b.child(self.warning(tr(error)));
            if let Some(path) = &r.directory {
                b = b.child(self.note(path))
            }
        }
        b
    }
    fn recovery_card(&self) -> Div {
        let r = &self.model.host.recovery;
        let mut b = self
            .section(tr("Recovery snapshot"))
            .child(self.recovery_details(r));
        if r.can_clear() {
            let retry = r.error.as_deref() == Some(RecoveryView::FOREIGN_OWNER);
            b = b.child(self.confirm(
                Confirm::Recovery,
                if retry { "Retry" } else { "Clear recovery" },
                "Delete this recovery copy?",
            ))
        } else if matches!(r.state, SnapshotState::Available { .. }) && r.error.is_none() {
            b = b.child(tr(RecoveryView::FOREIGN_OWNER))
        }
        b
    }
    pub(super) fn confirm(&self, c: Confirm, label: &str, question: &str) -> Div {
        let p = &self.ws.panels.settings;
        if p.confirm != Some(c)
            || (c == Confirm::Recovery && p.recovery.as_ref() != Some(&self.model.host.recovery))
        {
            return self
                .line()
                .child(self.btn(label, true, Event::Settings(Op::Confirm(Some(c)))));
        }
        let mut b = self.stack().child(tr(question).to_owned());
        if c == Confirm::Recovery && self.ws.document.dirty && self.model.settings.files.autosave {
            b = b.child(self.warning(tr(
                "Autosave is on. Clearing will also turn Autosave off so this copy stays removed.",
            )))
        }
        b.child(
            self.line()
                .child(self.btn("Cancel", true, Event::Settings(Op::Confirm(None))))
                .child(self.primary(
                    if c == Confirm::Recovery {
                        "Confirm clear"
                    } else {
                        "Confirm reset"
                    },
                    true,
                    Event::Settings(Op::Apply(c)),
                )),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn live_search_crosses_categories_and_escapes_in_order() {
        let mut page = Page::at(Category::Files);
        page.bindings.capture = Some(Command::New);
        page.search("plugins.wasm_engine");
        assert!(page.bindings.capture.is_none());
        let keys: Vec<_> = REGISTRY
            .iter()
            .filter(|e| e.visible(page.category, &page.query))
            .map(|e| e.key)
            .collect();
        assert_eq!(keys, ["plugins.wasm_engine"]);
        page.confirm = Some(Confirm::Defaults);
        assert!(page.escape());
        assert!(!page.query.is_empty());
        assert!(page.escape());
        assert!(page.query.is_empty());
        assert!(!page.escape());
        assert_eq!(page.category, Category::Files);
    }
    #[test]
    fn v17_stepper_and_typing_share_the_same_limits_and_reset() {
        assert_eq!(logisim_editor::CONFIG_VERSION, 17);
        let mut s = Settings::default();
        for e in REGISTRY {
            if let Some((_, min, max)) = number(e, s) {
                assign_number(e, &mut s, 0);
                assert_eq!(number(e, s).unwrap().0, min);
                assign_number(e, &mut s, u32::MAX);
                assert_eq!(number(e, s).unwrap().0, max);
                e.copy(&mut s, Settings::default());
                assert_eq!(s, Settings::default())
            }
        }
    }
    #[test]
    fn restart_is_relative_to_the_active_engine_and_build() {
        let mut h = HostInfo::default();
        let mut s = Settings::default();
        assert!(!h.restart(s));
        s.wasm_engine = WasmEnginePreference::Wasmi;
        assert!(h.restart(s));
        assert_eq!(engine(h.active_engine), "wasmtime");
        h.active_engine = WasmEnginePreference::Wasmi;
        h.wasmtime_available = false;
        assert!(!h.restart(Settings::default()));
        assert_eq!(engine(h.active_engine), "wasmi")
    }
}
