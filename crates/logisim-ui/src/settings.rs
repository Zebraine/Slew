mod page;
mod recovery;
mod registry;
use crate::theme::SignalPaletteUi as _;
use crate::{Language, Workspace, i18n::tr, theme};
pub use logisim_editor::settings::{
    CONFIG_VERSION, DefaultZoom, FileSettings, FontPreset, RecoveryView, Settings, SignalPalette,
    SimulationMode, SnapshotState, TickHz, UiScale, WasmEnginePreference, WorkspaceSettings,
};
pub(crate) use logisim_editor::settings::{EditorDisplay, PlacementDefaults};
pub(crate) use page::Page;

impl Workspace {
    pub fn set_plugin_runtime(&mut self, active: WasmEnginePreference, wasmtime_available: bool) {
        self.settings_page
            .set_runtime(self.preferences.wasm_engine, active, wasmtime_available);
    }

    pub fn set_recovery_view(&mut self, view: RecoveryView) {
        self.settings_page.set_recovery(view);
    }
    pub fn recovery_settings_open(&self) -> bool {
        self.settings_open && self.settings_page.showing_files()
    }
    pub fn preferences(&self) -> Settings {
        self.preferences
    }
    pub fn apply_settings(&mut self, settings: Settings) {
        if self.preferences.truth_table != settings.truth_table {
            self.set_truth_table_generation(settings.truth_table);
        }
        self.editor
            .simulation
            .set_tick_rate(&mut self.preferences.tick_hz, settings.tick_hz);
        self.editor.display = settings.editor_display();
        let defaults = settings.placement_defaults();
        self.editor
            .configure_placement(defaults, settings.remember_last_properties);
        self.preferences = settings.normalized();
    }
    pub fn set_config_path(&mut self, path: Option<String>) {
        self.config_path = path;
    }

    pub fn truth_table_generation(&self) -> bool {
        self.preferences.truth_table
    }
    pub fn set_truth_table_generation(&mut self, enabled: bool) {
        self.preferences.truth_table = enabled;
        if !enabled {
            self.generator.hide_truth_table();
        }
    }
    pub fn simulation_mode(&self) -> SimulationMode {
        self.preferences.simulation_mode
    }
    pub fn set_simulation_mode(&mut self, mode: SimulationMode) {
        self.preferences.simulation_mode = mode;
    }
    pub fn language(&self) -> Language {
        self.preferences.language
    }
    pub fn set_language(&mut self, language: Language) {
        self.preferences.language = language;
    }
    pub fn set_settings_error(&mut self, error: Option<String>) {
        self.settings_error = error;
    }
    pub fn take_window_reset(&mut self) -> bool {
        std::mem::take(&mut self.reset_window)
    }
    pub fn take_settings_retry(&mut self) -> bool {
        std::mem::take(&mut self.retry_settings)
    }
    pub(crate) fn settings(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let mut values = self.preferences;
        let action = self.settings_page.show(
            ctx,
            &mut self.settings_open,
            &mut values,
            page::PageInfo {
                document_dirty: self.document.dirty,
                plugin_fallback_directory: self.plugin_fallback_directory.as_deref(),
                path: self.config_path.as_deref(),
                error: self.settings_error.as_deref(),
                recent: &self.recent,
            },
        );
        if let Some(action) = action {
            match action {
                page::PageAction::SettingsFile(action) => {
                    self.file_actions.push(crate::FileAction::Settings(action))
                }
                page::PageAction::ChoosePluginFallback => self
                    .file_actions
                    .push(crate::FileAction::ChoosePluginFallback),
                page::PageAction::ClearPluginFallback => self.plugin_fallback_directory = None,
                page::PageAction::Retry => self.retry_settings = true,
                page::PageAction::Restart => {
                    self.settings_open = false;
                    self.file_actions.push(crate::FileAction::Restart);
                }
                page::PageAction::OpenRecent(index) => {
                    self.settings_open = false;
                    self.file_actions.push(crate::FileAction::OpenRecent(index));
                }
                page::PageAction::ClearRecovery { disabled_autosave } => self
                    .file_actions
                    .push(crate::FileAction::ClearRecovery { disabled_autosave }),
                page::PageAction::ClearRecent => {
                    self.file_actions.push(crate::FileAction::ClearRecent)
                }
                page::PageAction::ResetLayout => {
                    self.set_layout(crate::WorkspaceLayout::default());
                    self.reset_window = true;
                    ctx.request_repaint();
                }
            }
        }
        if !self.settings_open {
            self.settings_page.clear_transient();
        }
        if values != self.preferences {
            self.apply_settings(values);
            ctx.request_repaint();
        }
    }
}

impl logisim_editor::settings::model::AppearanceTarget<Workspace> for egui::Context {
    fn apply(&self, settings: &Settings) {
        crate::theme::apply_chrome(self, settings.theme, settings.density, settings.accent);
        settings.signal_palette.apply(self);
        self.set_zoom_factor(f32::from(settings.ui_scale.percent()) / 100.0);
        let animation = if settings.reduce_motion {
            0.0
        } else {
            crate::theme::ANIMATION_SECONDS
        };
        if self.global_style().animation_time != animation {
            self.global_style_mut(|style| style.animation_time = animation);
        }
    }
}
