pub mod colors;

pub use slew_registry::OFFICIAL_REPOSITORY;

pub fn has_official_repository(repositories: &[String]) -> bool {
    use slew_preferences::repository::remote_reference;
    let official = remote_reference(OFFICIAL_REPOSITORY);
    repositories.iter().any(|r| remote_reference(r) == official)
}

use super::{Input, PreferenceRequest, bindings::Bindings};
use crate::{WorkspaceState, workspace::WorkspaceLayout};
use slew_editor::{
    DefaultZoom, FileAction, Language, RecoveryView, Settings, TickHz,
    i18n::tr,
    settings::registry::{Category, Control, Entry, REGISTRY},
    shortcuts::Command,
    theme::ColorSlot,
};
use std::cell::Cell;
pub fn indexed(q: &str, keys: &[&str]) -> bool {
    Language::ALL.into_iter().any(|lang| {
        keys.iter()
            .any(|k| lang.translate(k).to_lowercase().contains(q))
    })
}
pub fn visible(entry: &Entry, category: Category, q: &str, settings: &Settings) -> bool {
    if q.is_empty() {
        return entry.category == category;
    }
    if entry.matches(q)
        || (matches!(entry.control, Control::Theme) && indexed(q, &["Light", "Dark"]))
        || (matches!(entry.control, Control::Accent) && indexed(q, &["Indigo", "Blue", "Teal"]))
        || (matches!(entry.control, Control::Density) && indexed(q, &["Comfortable", "Compact"]))
        || (matches!(entry.control, Control::FontFamily)
            && (indexed(q, &["System default", "Dialog", "Monospace", "Serif"])
                || settings
                    .default_font_family
                    .family()
                    .to_lowercase()
                    .contains(q)))
        || (matches!(entry.control, Control::FileDialog) && indexed(q, &["Built-in", "System"]))
        || (matches!(entry.control, Control::FontStyle) && indexed(q, &["Bold", "Italic"]))
        || (matches!(entry.control, Control::FontSize) && indexed(q, &["Auto", "Manual"]))
        || (matches!(entry.control, Control::SignalPalette)
            && indexed(q, &["Default", "High contrast", "Colorblind-safe"]))
        || (matches!(entry.control, Control::MaxFrameRate)
            && indexed(q, &["60 Hz", "120 Hz", "VSync"]))
        || (matches!(entry.control, Control::Frequency)
            && indexed(q, &["Live", "Automatic ticks", "No clock in this circuit"]))
    {
        return true;
    }
    Language::ALL.into_iter().any(|lang| {
        slew_editor::i18n::with_language(lang, || {
            let text = match entry.control {
                Control::Language => settings.language.name(),
                Control::Theme => colors::mode_name(settings.theme),
                Control::Zoom => {
                    if settings.default_zoom == DefaultZoom::Fit {
                        tr("Fit to canvas")
                    } else {
                        "100%"
                    }
                }
                Control::GateSize => tr(settings.default_gate_size.name()),
                Control::ProbeRadix => tr(settings.default_probe_radix.name()),
                Control::Scale => return format!("{}%", settings.ui_scale.percent()).contains(q),
                _ => "",
            };
            text.to_lowercase().contains(q) || entry.category.label().to_lowercase().contains(q)
        })
    })
}
pub fn middle(s: &str, n: usize) -> String {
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
pub fn recovery_visible(category: Category, q: &str) -> bool {
    if q.is_empty() {
        category == Category::Files
    } else {
        indexed(
            q,
            &["Recovery snapshot", "Clear recovery", "Files & Recovery"],
        )
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Confirm {
    Defaults,
    Shortcuts,
    Recovery,
}
#[derive(Default)]
pub struct SettingsPage {
    pub category: Category,
    pub query: String,
    pub bindings: Bindings,
    pub reveal_command: Cell<Option<Command>>,
    pub reveal_entry: Cell<Option<usize>>,
    pub reset_search_scroll: Cell<bool>,
    pub reveal_category: Cell<Option<usize>>,
    pub layout: Option<WorkspaceLayout>,
    pub copied: Option<String>,
    pub repository: String,
    pub repository_error: Option<&'static str>,
    pub manual: Option<u8>,
    pub picker: Option<ColorSlot>,
    pub confirm: Option<Confirm>,
    pub recovery: Option<RecoveryView>,
}
impl SettingsPage {
    pub fn at(category: Category) -> Self {
        Self {
            category,
            ..Self::default()
        }
    }
    pub fn scroll_index(&self) -> usize {
        if self.query.trim().is_empty() {
            self.category as usize
        } else {
            Category::ALL.len()
        }
    }
    pub fn adjacent(&self, previous: bool) -> Category {
        let all = Category::ALL;
        all[(self.category as usize + if previous { all.len() - 1 } else { 1 }) % all.len()]
    }
    pub fn set_category(&mut self, c: Category) {
        self.category = c;
        self.reveal_entry.set(None);
        self.reveal_category.set(Some(c as usize));
        self.search("");
    }
    pub fn search(&mut self, text: &str) {
        if self.query != text {
            self.reset_search_scroll.set(true)
        }
        self.copied = None;
        self.reveal_command.set(None);
        self.reveal_entry.set(None);
        self.picker = None;
        self.query = text.into();
        self.bindings = Default::default();
        self.confirm = None
    }
    pub fn reveal_input(&self, key: Input) {
        self.reveal_entry.set(match key {
            Input::Number(i) => Some(i),
            Input::ThemeColor(_) => REGISTRY
                .iter()
                .position(|e| matches!(e.control, Control::CustomColors)),
            _ => None,
        });
    }
    pub fn escape(&mut self) -> bool {
        if self.confirm.take().is_some() || self.picker.take().is_some() {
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
pub enum Op {
    Category(Category),
    Set(usize, Box<Settings>),
    FontFamily(slew_editor::FontPreset),
    Step(usize, i32),
    Picker(ColorSlot),
    ResetColors(Option<ColorSlot>),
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
    AddRepository,
    AddOfficialRepository,
    RemoveRepository(usize),
    Copy(String),
}
pub fn spin(i: usize, s: Settings) -> Option<crate::inspector::Number> {
    number(&REGISTRY[i], s).map(|(value, min, max)| crate::inspector::Number {
        value: value.into(),
        min: min.into(),
        max: max.into(),
        hex: false,
        step: 1,
    })
}
pub fn unit(i: usize) -> Option<&'static str> {
    matches!(REGISTRY[i].control, Control::Frequency).then_some("Hz")
}
pub fn number(entry: &Entry, mut s: Settings) -> Option<(u32, u32, u32)> {
    Some(match &entry.control {
        Control::Integer(field, r) => (*field(&mut s) as u32, *r.start() as u32, *r.end() as u32),
        Control::Frequency => (s.tick_hz.get(), 0, slew_editor::MAX_TICK_HZ),
        Control::FontSize => (s.default_font_size.unwrap_or(14) as u32, 8, 32),
        Control::AutosaveMinutes => (s.files.autosave_minutes as u32, 1, 30),
        Control::RecentLimit => (s.workspace.recent_limit as u32, 1, 20),
        _ => return None,
    })
}
pub fn assign_number(entry: &Entry, s: &mut Settings, n: u32) {
    let Some((_, min, max)) = number(entry, s.clone()) else {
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
#[derive(Default)]
pub struct Effects {
    pub focus: bool,
    pub layout: Option<WorkspaceLayout>,
    pub copy: Option<String>,
}
impl super::DialogState {
    pub fn setting(
        &mut self,
        op: Op,
        m: &mut WorkspaceState,
        dirty: bool,
        layout: WorkspaceLayout,
    ) -> (Settings, Effects) {
        let mut effects = Effects::default();
        let mut s = m.settings.clone();
        let page = &mut self.settings;
        let preferences = &mut self.preferences;
        page.copied = None;
        if let Some(size) = s.default_font_size {
            page.manual = Some(size)
        }
        if !matches!(op, Op::Capture(_) | Op::Swap(..)) {
            page.bindings = Default::default()
        }
        match op {
            Op::Category(c) => {
                page.set_category(c);
                effects.focus = true
            }
            Op::CancelCapture => {}
            Op::Jump(c) => {
                page.set_category(Category::Shortcuts);
                page.bindings.highlight = Some(c);
                page.reveal_command.set(Some(c));
            }
            Op::Swap(a, b) => {
                if page.bindings.error == Some((a, slew_editor::shortcuts::Conflict::Command(b)))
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
                    effects.layout = Some(layout);
                    preferences.push(PreferenceRequest::UndoLayout)
                }
            }
            Op::FontFamily(family) => s.default_font_family = family,
            Op::Set(i, value) => REGISTRY[i].copy(&mut s, *value),
            Op::Picker(slot) => page.picker = (page.picker != Some(slot)).then_some(slot),
            Op::ResetColors(slot) => {
                if let Some(slot) = slot {
                    s.colors_mut().set(slot, None)
                } else {
                    *s.colors_mut() = Default::default();
                }
            }
            Op::Step(i, delta) => {
                if let Some((n, ..)) = number(&REGISTRY[i], s.clone()) {
                    assign_number(&REGISTRY[i], &mut s, n.saturating_add_signed(delta))
                }
            }
            Op::ToggleTicks => {
                let sim = &mut m.editor.simulation;
                if sim.view.has_clocks {
                    sim.actions.push(slew_editor::SimulationAction::ToggleTicks)
                }
            }
            Op::Capture(c) => {
                page.bindings = Bindings {
                    capture: Some(c),
                    ..Default::default()
                };
                page.confirm = None;
                effects.focus = true
            }
            Op::Restore(c) => page
                .bindings
                .bind(&mut s.shortcuts, c, Some(c.default_chord())),
            Op::Confirm(c) => {
                page.confirm = c;
                page.recovery = (c == Some(Confirm::Recovery)).then(|| m.host.recovery.clone())
            }
            Op::Apply(c) if page.confirm.take() == Some(c) => match c {
                Confirm::Defaults => s = Settings::default(),
                Confirm::Shortcuts => s.shortcuts = Default::default(),
                Confirm::Recovery => {
                    if m.host.recovery.can_clear()
                        && page.recovery.as_ref() == Some(&m.host.recovery)
                    {
                        let disabled_autosave = dirty && s.files.autosave;
                        if disabled_autosave {
                            s.files.autosave = false
                        }
                        m.file_actions
                            .push(FileAction::ClearRecovery { disabled_autosave });
                    }
                }
            },
            Op::Apply(_) => {}
            Op::Host(request) => {
                match request {
                    PreferenceRequest::ResetLayout => {
                        page.layout.get_or_insert(layout);
                        effects.layout = Some(Default::default())
                    }
                    PreferenceRequest::RemoveLibraryDirectory(i) => {
                        if i < m.host.libraries.directories.len() {
                            m.host.libraries.directories.remove(i);
                        }
                    }
                    PreferenceRequest::ClearPluginFallback => m.host.fallback_directory = None,
                    PreferenceRequest::Retry | PreferenceRequest::UndoLayout => {}
                }
                preferences.push(request)
            }
            Op::AddRepository | Op::AddOfficialRepository => {
                let reference = if matches!(op, Op::AddOfficialRepository) {
                    OFFICIAL_REPOSITORY
                } else {
                    &page.repository
                };
                page.repository_error = crate::preferences::add_repository(
                    &mut m.host.libraries.repositories,
                    reference,
                )
                .err();
                if page.repository_error.is_none() && matches!(op, Op::AddRepository) {
                    page.repository.clear();
                }
            }
            Op::RemoveRepository(i) => {
                if i < m.host.libraries.repositories.len() {
                    m.host.libraries.repositories.remove(i);
                    page.repository_error = None;
                }
            }
            Op::Copy(path) => {
                page.copied = Some(path.clone());
                effects.copy = Some(path)
            }
        }
        (s, effects)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use slew_editor::ThemeMode;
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
            &Settings::default()
        ));
        assert!(visible(
            entry,
            Category::General,
            "dark",
            &Settings {
                theme: ThemeMode::Dark,
                ..Default::default()
            }
        ));
        assert_eq!(middle("用户/我的文件夹/slew.conf", 12).chars().count(), 12);
    }
    #[test]
    fn live_search_crosses_categories_and_escapes_in_order() {
        let mut page = SettingsPage::at(Category::Files);
        page.bindings.capture = Some(Command::New);
        page.search("simulation.tick_hz");
        assert!(page.bindings.capture.is_none());
        let keys: Vec<_> = REGISTRY
            .iter()
            .filter(|e| e.visible(page.category, &page.query))
            .map(|e| e.key)
            .collect();
        assert_eq!(keys, ["simulation.tick_hz"]);
        page.confirm = Some(Confirm::Defaults);
        assert!(page.escape());
        assert!(!page.query.is_empty());
        assert!(page.escape());
        assert!(page.query.is_empty());
        assert!(!page.escape());
        assert_eq!(page.category, Category::Files);
    }
    #[test]
    fn search_offers_all_frame_rate_choices_in_both_languages() {
        let entry = REGISTRY
            .iter()
            .find(|e| e.key == "appearance.max_frame_rate")
            .unwrap();
        for q in [
            "最大帧率",
            "max frame rate",
            "60 hz",
            "120 hz",
            "vsync",
            "垂直同步",
        ] {
            assert!(
                visible(entry, Category::General, q, &Settings::default()),
                "{q}"
            );
        }
    }

    #[test]
    fn stepper_and_typing_share_the_same_limits_and_reset() {
        let mut s = Settings::default();
        for e in REGISTRY {
            if let Some((_, min, max)) = number(e, s.clone()) {
                assign_number(e, &mut s, 0);
                assert_eq!(number(e, s.clone()).unwrap().0, min);
                assign_number(e, &mut s, u32::MAX);
                assert_eq!(number(e, s.clone()).unwrap().0, max);
                e.copy(&mut s, Settings::default());
                assert_eq!(s, Settings::default())
            }
        }
    }

    #[test]
    fn category_search_reveal_and_frequency_stepper_share_registry_indices() {
        let mut page = SettingsPage::default();
        page.search("frequency");
        page.set_category(Category::Files);
        assert!(page.query.is_empty());
        assert_eq!(page.scroll_index(), Category::Files as usize);
        let i = REGISTRY
            .iter()
            .position(|e| matches!(e.control, Control::Frequency))
            .unwrap();
        page.reveal_input(Input::Number(i));
        assert_eq!(page.reveal_entry.get(), Some(i));
        let n = spin(i, Settings::default()).unwrap();
        assert_eq!(n.parse("0"), Some(0));
        assert_eq!(n.parse("-1"), None);
        assert_eq!(n.parse("32769"), None);
        let mut settings = Settings::default();
        assign_number(&REGISTRY[i], &mut settings, 1);
        assert_eq!(spin(i, settings.clone()).unwrap().offset(-1), 0);
        assign_number(&REGISTRY[i], &mut settings, 0);
        assert!(settings.tick_hz.is_unlimited());
        assert_eq!(spin(i, settings).unwrap().offset(1), 1);
        assert_eq!(n.offset(i64::MAX), i64::from(slew_editor::MAX_TICK_HZ));
        assert_eq!(unit(i), Some("Hz"));
        page.reveal_input(Input::ThemeColor(ColorSlot::ALL[0]));
        assert!(matches!(
            REGISTRY[page.reveal_entry.get().unwrap()].control,
            Control::CustomColors
        ));
        page.search("help");
        assert_eq!(page.reveal_entry.get(), None);
    }
}
