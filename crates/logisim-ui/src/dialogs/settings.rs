use super::bindings::Bindings;
use super::*;
use crate::workspace::{Item, Trigger, WorkspaceLayout};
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
use std::{cell::Cell, path::PathBuf};
fn indexed(q: &str, keys: &[&str]) -> bool {
    Language::ALL.into_iter().any(|lang| {
        keys.iter()
            .any(|k| lang.translate(k).to_lowercase().contains(q))
    })
}
fn visible(entry: &Entry, category: Category, q: &str, settings: Settings) -> bool {
    if q.is_empty() {
        return entry.category == category;
    }
    if entry.matches(q) {
        return true;
    }
    Language::ALL.into_iter().any(|lang| {
        logisim_editor::i18n::with_language(lang, || {
            let text = match entry.control {
                Control::Language => settings.language.name(),
                Control::Theme => tr(if settings.theme == ThemeMode::Dark {
                    "Dark"
                } else {
                    "Light"
                }),
                Control::Accent => settings.accent.label(),
                Control::Density => settings.density.label(),
                Control::SignalPalette => settings.signal_palette.name(),
                Control::Mode => settings.simulation_mode.name(),
                Control::Zoom => {
                    if settings.default_zoom == DefaultZoom::Fit {
                        tr("Fit to canvas")
                    } else {
                        "100%"
                    }
                }
                Control::GateSize => tr(settings.default_gate_size.name()),
                Control::ProbeRadix => tr(settings.default_probe_radix.name()),
                Control::FontFamily => tr(settings.default_font_family.family()),
                Control::WasmEngine => engine(settings.wasm_engine),
                Control::Scale => return format!("{}%", settings.ui_scale.percent()).contains(q),
                _ => "",
            };
            text.to_lowercase().contains(q) || entry.category.label().to_lowercase().contains(q)
        })
    })
}
pub(super) fn middle(s: &str, n: usize) -> String {
    let len = s.chars().count();
    if len <= n {
        return s.into();
    }
    format!(
        "{}…{}",
        s.chars().take(n / 3).collect::<String>(),
        s.chars().skip(len - (n - n / 3 - 1)).collect::<String>()
    )
}
fn recovery_visible(category: Category, q: &str) -> bool {
    if q.is_empty() {
        category == Category::Files
    } else {
        indexed(
            q,
            &["Recovery snapshot", "Clear recovery", "Files & Recovery"],
        )
    }
}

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
    UndoLayout,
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
    pub reveal_command: Cell<Option<Command>>,
    pub reveal_number: Cell<Option<usize>>,
    pub rows: Vec<gpui::FocusHandle>,
    scrolls: [gpui::ScrollHandle; 10],
    nav: gpui::ScrollHandle,
    layout: Option<WorkspaceLayout>,
    copied: Option<String>,
    manual: Option<u8>,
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
    pub fn scroll(&self) -> &gpui::ScrollHandle {
        &self.scrolls[if self.query.trim().is_empty() {
            self.category as usize
        } else {
            9
        }]
    }
    pub fn category(&mut self, c: Category) {
        self.category = c;
        self.reveal_number.set(None);
        self.nav.scroll_to_item(c as usize);
        self.search("");
    }
    pub fn search(&mut self, text: &str) {
        if self.query != text {
            self.scrolls[9].set_offset(Default::default())
        }
        self.copied = None;
        self.reveal_command.set(None);
        self.reveal_number.set(None);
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
    CancelCapture,
    Jump(Command),
    Swap(Command, Command),
    UndoLayout,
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
    pub(super) fn focus_setting(&self, w: &Window, cx: &App) {
        let page = &self.panels.settings;
        if let Some(i) = page.rows.iter().position(|row| row.contains_focused(w, cx)) {
            page.reveal_number.set(Some(i));
        }
    }
    pub fn recovery_settings_open(&self) -> bool {
        self.panels.page == Some(Dialog::Settings)
            && recovery_visible(
                self.panels.settings.category,
                &self.panels.settings.query.trim().to_lowercase(),
            )
    }
    pub fn select_settings_category(&mut self, c: Category, cx: &mut Context<Self>) {
        self.edit = None;
        self.panels.settings.category(c);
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
        page.copied = None;
        if let Some(size) = s.default_font_size {
            page.manual = Some(size)
        }
        if !matches!(op, Op::Capture(_) | Op::Swap(..)) {
            page.bindings = Default::default()
        }
        match op {
            Op::Category(c) => {
                page.category(c);
                w.focus(&self.focus, cx)
            }
            Op::CancelCapture => {}
            Op::Jump(c) => {
                page.category(Category::Shortcuts);
                page.bindings.highlight = Some(c);
                page.reveal_command.set(Some(c));
            }
            Op::Swap(a, b) => {
                if page.bindings.error == Some((a, logisim_editor::shortcuts::Conflict::Command(b)))
                    && page
                        .bindings
                        .attempted
                        .is_some_and(|k| k.matches(s.shortcuts.get(b), false))
                    && let Ok(next) = s.shortcuts.swapped(a, b)
                {
                    s.shortcuts = next;
                    page.bindings = Default::default()
                }
            }
            Op::UndoLayout => {
                if let Some(layout) = page.layout.take() {
                    self.set_layout(layout, cx);
                    self.panels.preferences.push(PreferenceRequest::UndoLayout)
                }
            }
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
                    ..Default::default()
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
                    PreferenceRequest::ResetLayout => {
                        page.layout.get_or_insert(self.layout);
                        self.set_layout(Default::default(), cx)
                    }
                    PreferenceRequest::ClearPluginFallback => self
                        .model
                        .update(cx, |m, _| m.host.fallback_directory = None),
                    PreferenceRequest::Retry | PreferenceRequest::UndoLayout => {}
                }
                self.panels.preferences.push(request)
            }
            Op::Copy(path) => {
                page.copied = Some(path.clone());
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(path))
            }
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
        let sidebar = if compact {
            row().flex_shrink_0().child(
                self.select(
                    Trigger::Category,
                    page.category.label().into(),
                    Category::ALL
                        .into_iter()
                        .map(|c| {
                            Item::new(c.label(), setting(Op::Category(c)))
                                .selected(c == page.category)
                        })
                        .collect(),
                )
                .debug_selector(|| "settings-category".into()),
            )
        } else {
            column()
                .w(s.px(160.))
                .flex_shrink_0()
                .gap(s.gap())
                .children(Category::ALL.into_iter().map(|c| {
                    self.toggle(c.label(), page.category == c, setting(Op::Category(c)))
                        .justify_start()
                        .border_l_2()
                        .border_color(color(if page.category == c {
                            s.a.base
                        } else {
                            s.p.elevated
                        }))
                }))
        };
        let mut content = column().gap(s.gap()).flex_1();
        let mut index = usize::from(h.config_error.is_some());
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
        let mut count = 0;
        for c in Category::ALL {
            if c == Category::Shortcuts && (page.category == c || !q.is_empty()) {
                let n;
                (content, index, n) = self.shortcuts(&q, content, index);
                count += n;
            }
            let mut first = true;
            for (i, e) in REGISTRY.iter().enumerate().filter(|(_, e)| {
                e.category == c && visible(e, page.category, &q, self.model.settings)
            }) {
                if first {
                    content = content.child(
                        label(c.label())
                            .font_weight(gpui::FontWeight::BOLD)
                            .flex_shrink_0(),
                    );
                    index += 1;
                    first = false
                }
                if q.is_empty()
                    && c == Category::Editor
                    && let Some(title) = match e.key {
                        "editor.show_grid" => Some("Viewport"),
                        "editor.highlight_net" => Some("Connection feedback"),
                        "editor.default_probe_radix" => Some("Placement defaults"),
                        "editor.default_font_family" => Some("Label & typography"),
                        _ => None,
                    }
                {
                    content = content.child(
                        label(tr(title))
                            .text_color(color(s.a.selected_fg))
                            .flex_shrink_0(),
                    );
                    index += 1
                }
                if page.reveal_number.get() == Some(i) {
                    page.scroll().scroll_to_item(index);
                    page.reveal_number.set(None)
                }
                content = content.child(
                    self.setting_row(i, e)
                        .when_some(page.rows.get(i), |row, handle| row.track_focus(handle)),
                );
                index += 1;
                count += 1;
            }
        }
        let card = |c, keys: &[&str]| {
            if q.is_empty() {
                page.category == c
            } else {
                indexed(&q, keys)
            }
        };
        if card(
            Category::Advanced,
            &[
                "Configuration",
                "Copy path",
                "Reset all",
                "Export settings…",
                "Import settings…",
            ],
        ) {
            count += 1;
            content = content.child(self.advanced())
        }
        if card(
            Category::Workspace,
            &["Recent Projects", "Clear recent", "Reset workspace layout"],
        ) {
            count += 1;
            content = content.child(self.recent_projects())
        }
        if recovery_visible(page.category, &q) {
            count += 1;
            content = content.child(self.recovery_card())
        }
        if card(
            Category::Advanced,
            &[
                "plugins.fallback_directory",
                "Plugin fallback directory",
                "Clear fallback directory",
            ],
        ) {
            count += 1;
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
                            "Clear fallback directory",
                            h.fallback_directory.is_some(),
                            Event::Settings(Op::Host(PreferenceRequest::ClearPluginFallback)),
                        )),
                ),
            )
        }
        if count == 0 {
            content = content.child(tr("No settings match"))
        }
        let search = row()
            .flex_shrink_0()
            .gap(s.gap())
            .child(self.field(Input::Query, &page.query, 256))
            .child(keycap(s, if self.mac { "Cmd+F" } else { "Ctrl+F" }.into()))
            .when(!page.query.is_empty(), |r| {
                r.child(label(tf!("{} results", count))).child(hint(
                    self.button(
                        "×",
                        Button::Icon,
                        true,
                        setting(Op::Category(page.category)),
                    ),
                    s,
                    tr("Clear search").into(),
                ))
            });
        let pane = if compact {
            column()
        } else {
            row().items_start()
        };
        let pane = pane
            .gap(s.gap())
            .flex_1()
            .min_h_0()
            .child(
                sidebar
                    .id("settings-nav")
                    .track_scroll(&page.nav)
                    .max_h_full()
                    .overflow_y_scroll(),
            )
            .child(
                content
                    .min_h_0()
                    .min_w_0()
                    .when(!compact, |d| d.h_full())
                    .id((
                        "settings-list",
                        if q.is_empty() {
                            page.category as usize
                        } else {
                            99
                        },
                    ))
                    .track_scroll(page.scroll())
                    .overflow_y_scroll(),
            );
        let body = column().gap(s.gap()).flex_1().child(search).child(pane);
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
        let skin = self.skin;
        let changed = entry.changed(s, Settings::default());
        let heading = self
            .stack()
            .flex_1()
            .min_w_0()
            .child(
                row()
                    .gap(skin.gap())
                    .when(changed, |r| {
                        r.child(
                            div()
                                .size(skin.px(6.))
                                .rounded_full()
                                .bg(color(skin.a.base)),
                        )
                    })
                    .child(
                        div()
                            .text_size(skin.px(13.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .debug_selector(|| entry.label.into())
                            .child(tr(entry.label)),
                    ),
            )
            .child(self.note(tr(entry.help)).text_size(skin.px(12.)));
        let reset = hint(
            self.button(
                if changed { "↺" } else { "" },
                Button::Icon,
                enabled && changed,
                setting(Op::Set(i, Box::default())),
            ),
            skin,
            tr("Reset to default").into(),
        );
        let narrow = self.panel_width() < 760.;
        let controls = row()
            .gap(skin.gap())
            .when(narrow, |r| r.w_full())
            .when(!narrow, |r| r.w(skin.px(328.)))
            .child(
                column()
                    .flex_1()
                    .child(self.setting_control(i, entry, s, enabled)),
            )
            .child(reset);
        let mut b = self
            .stack()
            .py(skin.gap())
            .border_t_1()
            .border_color(color(skin.p.hairline))
            .when(matches!(entry.control, Control::AutosaveMinutes), |r| {
                r.pl(skin.px(20.))
            })
            .child(
                (if narrow { column() } else { row() })
                    .gap(skin.gap())
                    .child(heading)
                    .child(controls),
            );
        if !enabled {
            b = b.child(self.note(tr("Enable autosave to edit the interval.")))
        }
        if matches!(entry.control, Control::Mode) {
            let view = &self.model.editor.simulation.view;
            b = b.child(
                self.line()
                    .bg(color(skin.p.sunken))
                    .p(skin.gap())
                    .child(label(tr("Live")))
                    .child(self.note(view.status()))
                    .child(self.switch(
                        i,
                        tr("Automatic ticks"),
                        view.automatic_ticks,
                        view.has_clocks,
                        setting(Op::ToggleTicks),
                    ))
                    .when(!view.has_clocks, |d| {
                        d.child(self.note(tr("No clock in this circuit")))
                    }),
            );
        }
        if matches!(entry.control, Control::FontStyle) {
            b = b.child(
                label(tr("Input 输入  ·  0xA5"))
                    .font_family(s.default_font_family.family())
                    .bg(color(skin.p.sunken))
                    .p(skin.gap())
                    .text_size(skin.px(s.default_font_size.unwrap_or(14) as f32))
                    .line_height(skin.px(38.))
                    .when(s.default_font_bold, |l| {
                        l.font_weight(gpui::FontWeight::BOLD)
                    })
                    .when(s.default_font_italic, |l| l.italic()),
            );
        }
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
                        .child(keycap(skin, tr("Restart required").into()))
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
                next.default_font_size =
                    auto.then_some(self.ws.panels.settings.manual.unwrap_or(14));
                line = line.child(self.segmented(
                    "font-size-mode",
                    [
                        (tr("Auto").into(), auto, set(if auto { s } else { next })),
                        (tr("Manual").into(), !auto, set(if auto { next } else { s })),
                    ],
                ));
                if auto {
                    return line;
                }
            }
            if matches!(e.control, Control::Frequency) {
                let items = logisim_editor::simulation::frequency::PRESETS
                    .into_iter()
                    .map(|hz| {
                        Item::new(
                            format!("{hz} Hz"),
                            set(Settings {
                                tick_hz: TickHz::new(hz).unwrap(),
                                ..s
                            }),
                        )
                        .selected(value == hz)
                    })
                    .collect();
                line = line.child(row().w(self.skin.px(96.)).child(self.select(
                    Trigger::Setting(i),
                    tr("Presets").into(),
                    items,
                )));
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
                for theme in [ThemeMode::Light, ThemeMode::Dark] {
                    let p = theme.palette();
                    let name = tr(if theme == ThemeMode::Light {
                        "Light"
                    } else {
                        "Dark"
                    });
                    let signal = color(s.signal_palette.ink(theme, SignalTone::High));
                    let wire = || div().w(self.skin.px(18.)).h(gpui::px(2.)).bg(signal);
                    let pin = || div().size(self.skin.px(7.)).rounded_full().bg(signal);
                    let sample = row()
                        .rounded(self.skin.small())
                        .bg(color(p.canvas))
                        .p(self.skin.gap())
                        .child(pin())
                        .child(wire())
                        .child(
                            label("&")
                                .px(self.skin.gap())
                                .bg(color(p.surface))
                                .text_color(color(p.ink))
                                .border_1()
                                .border_color(color(p.outline)),
                        )
                        .child(wire())
                        .child(pin());
                    line = line.child(
                        self.toggle("", theme == s.theme, set(Settings { theme, ..s }))
                            .h(self.skin.px(66.))
                            .child(column().items_center().child(sample).child(label(name))),
                    );
                }
            }
            Control::Density => {
                for density in Density::ALL {
                    let metrics = density.metrics();
                    let sample =
                        column()
                            .gap(self.skin.px(metrics.gap.into()))
                            .children((0..2).map(|_| {
                                row()
                                    .w(self.skin.px(24.))
                                    .h(self.skin.px(metrics.row * 0.22))
                                    .rounded(self.skin.small())
                                    .bg(color(self.skin.p.muted))
                            }));
                    line = line.child(
                        self.toggle(
                            density.label(),
                            s.density == density,
                            set(Settings { density, ..s }),
                        )
                        .h(self.skin.px(40.))
                        .child(sample),
                    )
                }
            }
            Control::Accent => {
                for accent in Accent::ALL {
                    let a = accent.tones(s.theme);
                    line = line.child(
                        self.toggle(
                            accent.label(),
                            s.accent == accent,
                            set(Settings { accent, ..s }),
                        )
                        .child(
                            row()
                                .justify_center()
                                .rounded_full()
                                .size(self.skin.px(18.))
                                .bg(color(a.base))
                                .text_color(color(a.on_primary))
                                .when(s.accent == accent, |r| r.child("✓")),
                        ),
                    );
                }
            }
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
                line = line
                    .child(row().w(self.skin.px(120.)).child(self.select(
                        crate::workspace::Trigger::Setting(i),
                        format!("{}%", s.ui_scale.percent()),
                        items,
                    )))
                    .when(s.ui_scale.percent() != 100, |r| {
                        r.child(self.button(
                            "100%",
                            Button::Ghost,
                            true,
                            setting(Op::Set(i, Box::default())),
                        ))
                    });
            }
            Control::SignalPalette => {
                choices!(signal_palette, SignalPalette::ALL, v, v.name());
                use SignalTone::*;
                line = line.child(
                    row().w_full().gap(self.skin.gap()).children(
                        [
                            ("0", Low),
                            ("1", High),
                            ("bus", Bus),
                            ("X", Unknown),
                            ("E", Error),
                            ("mismatch", WidthMismatch),
                        ]
                        .map(|(key, tone)| {
                            column()
                                .items_center()
                                .flex_1()
                                .min_w(self.skin.px(if key == "mismatch" { 62. } else { 18. }))
                                .child(
                                    div()
                                        .h(self.skin.px(6.))
                                        .rounded_full()
                                        .w_full()
                                        .bg(color(s.signal_palette.ink(s.theme, tone))),
                                )
                                .child(label(tr(key)).text_size(self.skin.px(11.)))
                        }),
                    ),
                );
            }
            Control::Mode => choices!(simulation_mode, SimulationMode::ALL, v, v.name()),
            Control::Zoom => {
                line = line.child(self.segmented(
                    "default-zoom",
                    [DefaultZoom::Fit, DefaultZoom::Actual].map(|v| {
                        (
                            (if v == DefaultZoom::Fit {
                                tr("Fit to canvas")
                            } else {
                                "100%"
                            })
                            .into(),
                            s.default_zoom == v,
                            set(Settings {
                                default_zoom: v,
                                ..s
                            }),
                        )
                    }),
                ));
            }
            Control::ProbeRadix => {
                let radix = s.default_probe_radix;
                let sample = match radix {
                    Radix::Binary => "10100101",
                    Radix::Octal => "245",
                    Radix::Hex => "A5",
                    Radix::Signed => "-91",
                    Radix::Unsigned => "165",
                };
                let items = Radix::ALL
                    .into_iter()
                    .map(|v| {
                        Item::new(
                            tr(v.name()),
                            set(Settings {
                                default_probe_radix: v,
                                ..s
                            }),
                        )
                        .selected(radix == v)
                    })
                    .collect();
                line = line
                    .child(row().w(self.skin.px(172.)).child(self.select(
                        Trigger::Setting(i),
                        tr(radix.name()).into(),
                        items,
                    )))
                    .child(keycap(self.skin, sample.into()))
            }
            Control::GateSize => {
                line = line.child(self.segmented(
                    "gate-size",
                    [GateSize::Narrow, GateSize::Medium, GateSize::Wide].map(|v| {
                        (
                            tr(v.name()).into(),
                            s.default_gate_size == v,
                            set(Settings {
                                default_gate_size: v,
                                ..s
                            }),
                        )
                    }),
                ));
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
                    .child(hint(
                        self.toggle(
                            "B",
                            s.default_font_bold,
                            set(Settings {
                                default_font_bold: !s.default_font_bold,
                                ..s
                            }),
                        )
                        .font_weight(gpui::FontWeight::BOLD),
                        self.skin,
                        tr("Bold").into(),
                    ))
                    .child(hint(
                        self.toggle(
                            "I",
                            s.default_font_italic,
                            set(Settings {
                                default_font_italic: !s.default_font_italic,
                                ..s
                            }),
                        )
                        .italic(),
                        self.skin,
                        tr("Italic").into(),
                    ));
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
        self.line()
            .child(
                label(middle(
                    text,
                    ((self.panel_width().min(if self.ws.panels.host.is_some() {
                        480.
                    } else {
                        940.
                    }) - 190.)
                        / 8.)
                        .max(12.) as usize,
                ))
                .flex_1(),
            )
            .child(hint(
                self.btn(
                    if self.ws.panels.settings.copied.as_deref() == Some(text) {
                        "Copied"
                    } else {
                        "Copy path"
                    },
                    true,
                    Event::Settings(Op::Copy(text.into())),
                ),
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
            let file = std::path::Path::new(path);
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            let dir = file.parent().unwrap_or(file).to_string_lossy();
            b = b.child(hint(
                self.button(
                    "",
                    Button::Ghost,
                    true,
                    Action::Panel(Event::File(FileAction::OpenRecent(i))),
                )
                .justify_start()
                .h(self.skin.px(46.))
                .child(
                    column()
                        .child(label(name.as_ref()))
                        .child(self.note(middle(&dir, 56)).text_size(self.skin.px(11.))),
                )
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
                ))
                .when(self.ws.panels.settings.layout.is_some(), |r| {
                    r.child(self.btn("Undo layout reset", true, Event::Settings(Op::UndoLayout)))
                }),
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
                .child(self.button(
                    tr(match c {
                        Confirm::Recovery => "Clear recovery",
                        Confirm::Defaults => "Reset all settings",
                        Confirm::Shortcuts => "Reset all shortcuts",
                    }),
                    Button::Danger,
                    true,
                    setting(Op::Apply(c)),
                )),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bilingual_search_indexes_dynamic_cards_and_current_choices() {
        let zh = Language::SimplifiedChinese;
        for key in ["Clear recovery", "Recovery snapshot"] {
            assert!(recovery_visible(Category::General, zh.translate(key)))
        }
        let entry = REGISTRY
            .iter()
            .find(|e| matches!(e.control, Control::Theme))
            .unwrap();
        assert!(visible(
            entry,
            Category::General,
            zh.translate(entry.label),
            Settings::default()
        ));
        assert!(visible(
            entry,
            Category::General,
            "dark",
            Settings {
                theme: ThemeMode::Dark,
                ..Default::default()
            }
        ));
        assert_eq!(
            middle("用户/我的文件夹/logisim.conf", 12).chars().count(),
            12
        );
    }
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
