//! Schema shared by GUI preferences and headless settings transactions.
use crate::{
    host::{WindowState, WorkspaceLayout},
    model::*,
    shortcuts::Shortcuts,
};
use serde::{Deserialize, Serialize};
use slew_core::{GateSize, Radix};
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(bound(deserialize = "R: Deserialize<'de>, W: Deserialize<'de>, P: Deserialize<'de>"))]
pub struct File<R = Vec<String>, W = WindowState, P = WorkspaceLayout> {
    pub version: u32,
    #[serde(default)]
    pub shortcuts: Shortcuts,
    #[serde(default)]
    pub files: FileSettings,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub workspace: Option<WorkspaceSettings>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub recent: Option<R>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub window: Option<W>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub panels: Option<P>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugins: Option<PluginFields>,
    #[serde(
        default,
        deserialize_with = "libraries",
        skip_serializing_if = "Option::is_none"
    )]
    pub libraries: Option<LibraryFields>,
    #[serde(default)]
    pub general: General,
    #[serde(default)]
    pub appearance: Appearance,
    #[serde(default)]
    pub editor: Editor,
    #[serde(default)]
    pub simulation: Simulation,
    #[serde(default)]
    pub generation: Generation,
}

impl Default for File {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            shortcuts: Shortcuts::default(),
            files: FileSettings::default(),
            workspace: None,
            recent: None,
            window: None,
            panels: None,
            plugins: None,
            libraries: Some(Libraries::default().into()),
            general: General::default(),
            appearance: Appearance::default(),
            editor: Editor::default(),
            simulation: Simulation::default(),
            generation: Generation::default(),
        }
    }
}

/// Retain field presence until the file version is known. Even an explicit
/// empty repository list is an unknown field in a v22 preferences file.
#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct LibraryFields {
    pub directories: Vec<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub repositories: Option<Vec<String>>,
}

impl From<Libraries> for LibraryFields {
    fn from(value: Libraries) -> Self {
        Self {
            directories: value.directories,
            repositories: Some(value.repositories),
        }
    }
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct General {
    pub language: LanguageCode,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub enum LanguageCode {
    #[serde(rename = "en")]
    #[default]
    English,
    #[serde(rename = "zh-CN")]
    SimplifiedChinese,
}

#[derive(Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Appearance {
    pub density: DensityCode,
    pub theme: ThemeCode,
    #[serde(deserialize_with = "crate::colors::ColorScheme::from_name")]
    pub color_scheme: crate::colors::ColorScheme,
    #[serde(deserialize_with = "crate::object")]
    pub custom_colors: crate::colors::CustomThemeColors,
    pub dark_artwork_contrast: bool,
    pub accent: AccentCode,
    pub ui_scale: f64,
    pub reduce_motion: bool,
    // Accepted for backward compatibility with older preferences files; omitted when saving.
    #[serde(skip_serializing)]
    pub show_telemetry: bool,
    pub max_frame_rate: MaxFrameRate,
    pub signal_palette: SignalPaletteCode,
    pub show_wire_values: bool,
    pub show_origin_marker: bool,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DensityCode {
    #[default]
    Comfortable,
    Compact,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeCode {
    #[default]
    Light,
    Dark,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AccentCode {
    #[default]
    Indigo,
    Blue,
    Teal,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SignalPaletteCode {
    #[default]
    Default,
    HighContrast,
    ColorblindSafe,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            density: DensityCode::default(),
            theme: ThemeCode::default(),
            color_scheme: Default::default(),
            custom_colors: Default::default(),
            dark_artwork_contrast: true,
            accent: AccentCode::default(),
            ui_scale: 1.0,
            reduce_motion: false,
            show_telemetry: true,
            max_frame_rate: MaxFrameRate::default(),
            signal_palette: SignalPaletteCode::default(),
            show_wire_values: true,
            show_origin_marker: true,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Editor {
    pub show_grid: bool,
    #[serde(with = "ZoomCode")]
    pub default_zoom: DefaultZoom,
    pub highlight_net: bool,
    pub show_connection_markers: bool,
    pub auto_wire: bool,
    pub invert_wheel_zoom: bool,
    #[serde(with = "RadixCode")]
    pub default_probe_radix: Radix,
    pub default_pin_bits: u8,
    #[serde(with = "GateSizeCode")]
    pub default_gate_size: GateSize,
    pub default_font_family: FontPreset,
    pub default_font_bold: bool,
    pub default_font_italic: bool,
    pub default_font_size: Option<u8>,
    pub default_gate_inputs: u8,
    pub default_tunnel_width: u8,
    pub remember_last_properties: bool,
}
#[derive(Serialize, Deserialize)]
#[serde(remote = "GateSize", rename_all = "lowercase")]
enum GateSizeCode {
    Narrow,
    Medium,
    Wide,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            show_grid: true,
            default_zoom: DefaultZoom::Fit,
            highlight_net: true,
            show_connection_markers: true,
            auto_wire: true,
            invert_wheel_zoom: false,
            default_probe_radix: Radix::Binary,
            default_pin_bits: 1,
            default_gate_size: GateSize::Narrow,
            default_font_family: FontPreset::Dialog,
            default_font_bold: false,
            default_font_italic: false,
            default_font_size: None,
            default_gate_inputs: 2,
            default_tunnel_width: 1,
            remember_last_properties: false,
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(remote = "Radix", rename_all = "lowercase")]
enum RadixCode {
    Binary,
    Octal,
    Signed,
    Unsigned,
    Hex,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "DefaultZoom")]
enum ZoomCode {
    #[serde(rename = "fit")]
    Fit,
    #[serde(rename = "100%")]
    Actual,
}

#[derive(Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Simulation {
    pub tick_hz: u32,
}
impl Default for Simulation {
    fn default() -> Self {
        Self {
            tick_hz: TickHz::default().get(),
        }
    }
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Generation {
    pub truth_table: bool,
}

// An omitted section receives defaults. An explicitly null section is invalid.
fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

fn libraries<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<LibraryFields>, D::Error> {
    crate::object(d).map(Some)
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PluginFields {
    #[serde(skip_serializing_if = "serde_json::Value::is_null")]
    pub fallback_directory: serde_json::Value,
}

impl<R, W, P> File<R, W, P> {
    pub fn resolved_libraries(&self) -> Libraries {
        let fields = self.libraries.as_ref();
        Libraries {
            directories: fields.map(|f| f.directories.clone()).unwrap_or_default(),
            repositories: fields
                .and_then(|f| f.repositories.clone())
                .unwrap_or_else(|| {
                    if self.version < 23 {
                        Vec::new()
                    } else {
                        Libraries::default_repositories()
                    }
                }),
        }
    }

    pub fn validate(&self) -> Result<(UiScale, TickHz), &'static str> {
        if !matches!(self.version, 1..=CONFIG_VERSION) {
            return Err("Unsupported configuration version.");
        }
        if (self.version == 1 && self.workspace.is_some())
            || (self.version < 22 && self.libraries.is_some())
        {
            return Err("Unknown or invalid settings.");
        }
        if let Some(libraries) = &self.libraries {
            if self.version < 23 && libraries.repositories.is_some() {
                return Err("Unknown or invalid settings.");
            }
            self.resolved_libraries().validate()?;
        }
        let workspace = self.workspace.unwrap_or_default();
        if let FontPreset::Named(name) = &self.editor.default_font_family
            && (self.version < 20 || !FontPreset::valid_name(name))
        {
            return Err("Unknown or invalid settings.");
        }
        if !self.files.valid_interval() {
            return Err("Invalid autosave interval.");
        }
        if !(1..=20).contains(&workspace.recent_limit) {
            return Err("Recent project limit must be between 1 and 20.");
        }
        if !(1..=32).contains(&self.editor.default_pin_bits)
            || !(1..=32).contains(&self.editor.default_tunnel_width)
        {
            return Err("Pin and tunnel widths must be between 1 and 32.");
        }
        if self
            .editor
            .default_font_size
            .is_some_and(|size| !FONT_SIZES.contains(&size))
        {
            return Err("Default label size must be Auto or between 8 and 32.");
        }
        if !GATE_INPUTS.contains(&self.editor.default_gate_inputs) {
            return Err("Default gate inputs must be between 2 and 32.");
        }
        let ui_scale = UiScale::ALL
            .into_iter()
            .find(|s| f64::from(s.percent()) / 100.0 == self.appearance.ui_scale)
            .ok_or("Invalid interface scale.")?;
        let tick_hz = TickHz::new(self.simulation.tick_hz)
            .filter(|rate| self.version >= 21 || !rate.is_unlimited())
            .ok_or("Invalid tick frequency.")?;
        Ok((ui_scale, tick_hz))
    }
}
impl File {
    pub fn validate_local(&self) -> Result<(), &'static str> {
        self.validate()?;
        if self.version == 1
            && (self.recent.is_some() || self.window.is_some() || self.panels.is_some())
        {
            return Err("Unknown or invalid settings.");
        }
        crate::host::validate(
            self.window.unwrap_or_default(),
            self.panels.unwrap_or_default(),
            self.recent.as_deref().unwrap_or(&[]),
        )
    }
    pub fn portable(mut self) -> Self {
        self.version = CONFIG_VERSION;
        self.workspace = Some(self.workspace.unwrap_or_default());
        self.recent = None;
        self.window = None;
        self.panels = None;
        self.plugins = None;
        self.libraries = None;
        self
    }
}

#[cfg(test)]
mod tests;
