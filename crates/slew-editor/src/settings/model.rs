//! Application preferences, independent of documents, cameras and runtime snapshots.
use super::SignalPalette;
use crate::{Accent, Density, Language};
use slew_core::{GateSize, Radix};

pub use slew_preferences::model::{
    DefaultZoom, FileDialogMode, FileSettings, FontPreset, MaxFrameRate, TickHz, UiScale,
    WorkspaceSettings,
};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub shortcuts: crate::shortcuts::Shortcuts,
    pub files: FileSettings,
    pub workspace: WorkspaceSettings,
    pub language: Language,
    pub density: Density,
    pub theme: crate::ThemeMode,
    pub color_scheme: crate::ColorScheme,
    pub custom_colors: crate::CustomThemeColors,
    pub dark_artwork_contrast: bool,
    pub accent: Accent,
    pub ui_scale: UiScale,
    pub reduce_motion: bool,
    pub show_telemetry: bool,
    pub max_frame_rate: MaxFrameRate,
    pub signal_palette: SignalPalette,
    pub show_wire_values: bool,
    pub show_origin_marker: bool,
    pub show_grid: bool,
    pub default_zoom: DefaultZoom,
    pub highlight_net: bool,
    pub show_connection_markers: bool,
    pub wire_overlapping_ports: bool,
    pub invert_wheel_zoom: bool,
    pub default_probe_radix: Radix,
    pub default_pin_bits: u8,
    pub default_gate_size: GateSize,
    pub default_font_family: FontPreset,
    pub default_font_bold: bool,
    pub default_font_italic: bool,
    pub default_font_size: Option<u8>,
    pub default_gate_inputs: u8,
    pub default_tunnel_width: u8,
    pub remember_last_properties: bool,
    pub tick_hz: TickHz,
    pub truth_table: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            shortcuts: Default::default(),
            files: FileSettings::default(),
            workspace: WorkspaceSettings::default(),
            language: Language::default(),
            density: Density::default(),
            theme: crate::ThemeMode::default(),
            color_scheme: Default::default(),
            custom_colors: Default::default(),
            dark_artwork_contrast: true,
            accent: Accent::default(),
            ui_scale: UiScale::default(),
            reduce_motion: false,
            show_telemetry: true,
            max_frame_rate: MaxFrameRate::default(),
            signal_palette: SignalPalette::default(),
            show_wire_values: true,
            show_origin_marker: true,
            show_grid: true,
            default_zoom: DefaultZoom::default(),
            highlight_net: true,
            show_connection_markers: true,
            wire_overlapping_ports: true,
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
            tick_hz: TickHz::default(),
            truth_table: false,
        }
    }
}

#[derive(Clone, Copy)]
pub struct EditorDisplay {
    /// Per-view override for runtime annotations, independent of saved preferences.
    pub show_live_values: bool,
    pub dark_artwork_contrast: bool,
    pub show_wire_values: bool,
    pub highlight_net: bool,
    pub show_connection_markers: bool,
}

impl Default for EditorDisplay {
    fn default() -> Self {
        Settings::default().editor_display()
    }
}

#[derive(Clone)]
pub struct PlacementDefaults {
    pub probe_radix: Radix,
    pub pin_bits: u8,
    pub gate_size: GateSize,
    pub font_family: FontPreset,
    pub font_bold: bool,
    pub font_italic: bool,
    pub font_size: Option<u8>,
    pub gate_inputs: u8,
    pub tunnel_bits: u8,
}

impl Settings {
    pub const DEFAULT_FONT_SIZE_RANGE: std::ops::RangeInclusive<u8> =
        slew_preferences::model::FONT_SIZES;
    pub const DEFAULT_GATE_INPUTS_RANGE: std::ops::RangeInclusive<u8> =
        slew_preferences::model::GATE_INPUTS;

    pub fn colors(&self) -> &crate::ThemeColorOverrides {
        match self.theme {
            crate::ThemeMode::Light => &self.custom_colors.light,
            crate::ThemeMode::Dark => &self.custom_colors.dark,
        }
    }
    pub fn colors_mut(&mut self) -> &mut crate::ThemeColorOverrides {
        match self.theme {
            crate::ThemeMode::Light => &mut self.custom_colors.light,
            crate::ThemeMode::Dark => &mut self.custom_colors.dark,
        }
    }

    pub fn placement_defaults(&self) -> PlacementDefaults {
        PlacementDefaults {
            probe_radix: self.default_probe_radix,
            pin_bits: self.default_pin_bits.clamp(1, 32),
            gate_size: self.default_gate_size,
            font_family: self.default_font_family.clone(),
            font_bold: self.default_font_bold,
            font_italic: self.default_font_italic,
            font_size: self.default_font_size.map(|size| size.clamp(8, 32)),
            gate_inputs: self.default_gate_inputs.clamp(2, 32),
            tunnel_bits: self.default_tunnel_width.clamp(1, 32),
        }
    }

    /// Keep persisted limits consistent with the effective placement defaults.
    pub fn normalized(mut self) -> Self {
        let defaults = self.placement_defaults();
        self.default_pin_bits = defaults.pin_bits;
        self.default_font_size = defaults.font_size;
        self.default_gate_inputs = defaults.gate_inputs;
        self.default_tunnel_width = defaults.tunnel_bits;
        self.workspace.recent_limit = self.workspace.bounded_recent_limit();
        self
    }

    pub fn editor_display(&self) -> EditorDisplay {
        EditorDisplay {
            show_live_values: true,
            dark_artwork_contrast: self.dark_artwork_contrast,
            show_wire_values: self.show_wire_values,
            highlight_net: self.highlight_net,
            show_connection_markers: self.show_connection_markers,
        }
    }

    /// Apply presentation preferences through the frontend that owns this context.
    pub fn apply_appearance<Backend>(&self, context: &impl AppearanceTarget<Backend>) {
        context.apply(self);
    }
    /// Replay only local edits when Retry loads a configuration repaired on disk.
    pub fn with_changes(
        mut self,
        before: Self,
        after: Self,
    ) -> Result<Self, crate::shortcuts::Conflict> {
        if before.shortcuts != after.shortcuts {
            self.shortcuts = self
                .shortcuts
                .with_changes(before.shortcuts, after.shortcuts)?;
        }
        for entry in super::registry::REGISTRY {
            entry.merge(&mut self, &before, &after);
        }
        Ok(self)
    }
}

/// The backend parameter lets frontends adapt external context types directly.
pub trait AppearanceTarget<Backend> {
    fn apply(&self, settings: &Settings);
}
