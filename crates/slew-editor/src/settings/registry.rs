//! Stable setting identities and their bindings, shared by search, controls and reset.
use super::Settings;
use crate::i18n::tr;
#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
pub enum Category {
    #[default]
    General,
    Workspace,
    Appearance,
    Editor,
    Shortcuts,
    Simulation,
    Generation,
    Files,
    Advanced,
    Libraries,
}
impl Category {
    pub const ALL: [Self; 10] = [
        Self::General,
        Self::Workspace,
        Self::Appearance,
        Self::Editor,
        Self::Shortcuts,
        Self::Simulation,
        Self::Generation,
        Self::Files,
        Self::Advanced,
        Self::Libraries,
    ];
    pub fn label(self) -> &'static str {
        tr(match self {
            Self::General => "General",
            Self::Workspace => "Workspace",
            Self::Appearance => "Appearance",
            Self::Editor => "Editor",
            Self::Shortcuts => "Shortcuts",
            Self::Simulation => "Simulation",
            Self::Generation => "Circuit generation",
            Self::Files => "Files & Recovery",
            Self::Advanced => "Advanced",
            Self::Libraries => "Libraries",
        })
    }
}
/// Host-only cards stay outside the portable Settings bindings below.
pub struct HostList {
    pub key: &'static str,
    pub label: &'static str,
    pub default: &'static [&'static str],
}

pub const REPOSITORIES: HostList = HostList {
    key: "libraries.repositories",
    label: "Plugin repositories",
    default: &[slew_preferences::model::OFFICIAL_REPOSITORY],
};

pub enum Control {
    Language,
    Scale,
    Density,
    Theme,
    ColorScheme,
    CustomColors,
    Accent,
    MaxFrameRate,
    SignalPalette,
    Toggle(fn(&mut Settings) -> &mut bool),
    Zoom,
    Frequency,
    RecentLimit,
    AutosaveMinutes,
    FileDialog,
    ProbeRadix,
    Integer(fn(&mut Settings) -> &mut u8, std::ops::RangeInclusive<u8>),
    FontFamily,
    FontStyle,
    FontSize,
    GateSize,
}
pub struct Entry {
    pub key: &'static str,
    pub category: Category,
    pub label: &'static str,
    pub help: &'static str,
    pub control: Control,
}
macro_rules! registry {
    ($(($key:literal,$category:ident,$label:literal,$help:literal,$control:expr)),+ $(,)?)=>{
        pub const REGISTRY:&[Entry]=&[$(Entry{key:$key,category:Category::$category,label:$label,help:$help,control:$control}),+];
    }
}
registry![
    (
        "general.language",
        General,
        "Language",
        "Choose the language used by the workbench.",
        Control::Language
    ),
    (
        "workspace.reopen_last",
        Workspace,
        "Reopen last project",
        "Open the most recent project on startup.",
        Control::Toggle(|s| &mut s.workspace.reopen_last)
    ),
    (
        "workspace.recent_limit",
        Workspace,
        "Recent project limit",
        "Number of files to keep in the recent list.",
        Control::RecentLimit
    ),
    (
        "workspace.restore_window",
        Workspace,
        "Restore window geometry",
        "Remember the window size, position and maximized state.",
        Control::Toggle(|s| &mut s.workspace.restore_window)
    ),
    (
        "workspace.restore_panels",
        Workspace,
        "Restore inspector layout",
        "Remember both dividers and the selected catalogue tab.",
        Control::Toggle(|s| &mut s.workspace.restore_panels)
    ),
    (
        "appearance.theme",
        Appearance,
        "Theme",
        "Choose the theme for the workbench and canvas.",
        Control::Theme
    ),
    (
        "appearance.color_scheme",
        Appearance,
        "Color scheme",
        "Choose a palette for the workbench and signals.",
        Control::ColorScheme
    ),
    (
        "appearance.accent",
        Appearance,
        "Accent",
        "Applies to the Default scheme unless customized below.",
        Control::Accent
    ),
    (
        "appearance.signal_palette",
        Appearance,
        "Signal palette",
        "Choose colors for simulation signals.",
        Control::SignalPalette
    ),
    (
        "appearance.custom_colors",
        Appearance,
        "Custom colors",
        "Override colors for Light and Dark separately.",
        Control::CustomColors
    ),
    (
        "appearance.density",
        Appearance,
        "Density",
        "Adjust spacing and control sizes.",
        Control::Density
    ),
    (
        "appearance.ui_scale",
        Appearance,
        "Interface scale",
        "Resize text and controls throughout the app.",
        Control::Scale
    ),
    (
        "appearance.dark_artwork_contrast",
        Appearance,
        "Dark artwork outlines",
        "In Dark, outline low-contrast custom artwork and plugin bounds. Document colors and plugin interiors stay as drawn.",
        Control::Toggle(|s| &mut s.dark_artwork_contrast)
    ),
    (
        "appearance.reduce_motion",
        Appearance,
        "Reduce motion",
        "Turn off interface animations.",
        Control::Toggle(|s| &mut s.reduce_motion)
    ),
    (
        "appearance.show_telemetry",
        Appearance,
        "Show telemetry",
        "Show clock rates during automatic ticks and UI frame rate on wide screens.",
        Control::Toggle(|s| &mut s.show_telemetry)
    ),
    (
        "appearance.max_frame_rate",
        Appearance,
        "Max frame rate",
        "Limit live canvas updates and camera motion. VSync follows the display. Simulation clock speed is independent.",
        Control::MaxFrameRate
    ),
    (
        "appearance.show_wire_values",
        Appearance,
        "Show wire values",
        "Display value badges on buses.",
        Control::Toggle(|s| &mut s.show_wire_values)
    ),
    (
        "appearance.show_origin_marker",
        Appearance,
        "Show origin marker",
        "Mark the canvas origin with a cross.",
        Control::Toggle(|s| &mut s.show_origin_marker)
    ),
    (
        "editor.show_grid",
        Editor,
        "Show grid",
        "Display the dot grid on the canvas.",
        Control::Toggle(|s| &mut s.show_grid)
    ),
    (
        "editor.default_zoom",
        Editor,
        "Initial canvas zoom",
        "Set the zoom when opening a circuit or entering a subcircuit.",
        Control::Zoom
    ),
    (
        "editor.highlight_net",
        Editor,
        "Highlight connected net",
        "Highlight every wire connected to the selected wire.",
        Control::Toggle(|s| &mut s.highlight_net)
    ),
    (
        "editor.show_connection_markers",
        Editor,
        "Show connection markers",
        "Mark junctions and dangling wire ends.",
        Control::Toggle(|s| &mut s.show_connection_markers)
    ),
    (
        "editor.wire_overlapping_ports",
        Editor,
        "Wire overlapping ports",
        "Connect touching component ports with a wire when separating them.",
        Control::Toggle(|s| &mut s.wire_overlapping_ports)
    ),
    (
        "editor.invert_wheel_zoom",
        Editor,
        "Invert wheel zoom",
        "Reverse the mouse wheel direction for canvas zoom.",
        Control::Toggle(|s| &mut s.invert_wheel_zoom)
    ),
    (
        "editor.default_probe_radix",
        Editor,
        "Default probe radix",
        "Set the number format for new probes.",
        Control::ProbeRadix
    ),
    (
        "editor.default_pin_bits",
        Editor,
        "Default pin width",
        "Set the bit width for new pins.",
        Control::Integer(|s| &mut s.default_pin_bits, 1..=32)
    ),
    (
        "editor.default_gate_size",
        Editor,
        "Default gate size",
        "New logic and parity gates use this size. Buffer size is fixed. NOT supports Narrow and Wide. For NOT, Medium uses Narrow.",
        Control::GateSize
    ),
    (
        "editor.default_tunnel_width",
        Editor,
        "Default tunnel width",
        "Set the bit width for new tunnels.",
        Control::Integer(|s| &mut s.default_tunnel_width, 1..=32)
    ),
    (
        "editor.default_font_family",
        Editor,
        "Default font family",
        "Choose the label font for new components.",
        Control::FontFamily
    ),
    (
        "editor.default_font_bold",
        Editor,
        "Default font style",
        "Use bold or italic labels on new components.",
        Control::FontStyle
    ),
    (
        "editor.default_font_size",
        Editor,
        "Default label size",
        "Applies to new components with labels. Auto keeps their native size (12 for PLA ROM, usually 14).",
        Control::FontSize
    ),
    (
        "editor.default_gate_inputs",
        Editor,
        "Default gate inputs",
        "Multi-input logic gates use up to 8 inputs. Parity gates use up to 32.",
        Control::Integer(
            |s| &mut s.default_gate_inputs,
            Settings::DEFAULT_GATE_INPUTS_RANGE
        )
    ),
    (
        "editor.remember_last_properties",
        Editor,
        "Remember last component properties",
        "Reuse each built-in component’s placement properties for this session.",
        Control::Toggle(|s| &mut s.remember_last_properties)
    ),
    (
        "simulation.tick_hz",
        Simulation,
        "Tick frequency",
        "Set the automatic clock rate in Hz (0 = unlimited).",
        Control::Frequency
    ),
    (
        "generation.truth_table",
        Generation,
        "Enable truth table generation",
        "Show truth tables in circuit generation.",
        Control::Toggle(|s| &mut s.truth_table)
    ),
    (
        "files.file_dialog",
        Files,
        "File dialog",
        "Choose the system file dialog or Slew’s built-in file picker.",
        Control::FileDialog
    ),
    (
        "files.autosave",
        Files,
        "Autosave",
        "Save a recovery copy of unsaved changes.",
        Control::Toggle(|s| &mut s.files.autosave)
    ),
    (
        "files.autosave_minutes",
        Files,
        "Interval (minutes)",
        "Enable Autosave to change the interval.",
        Control::AutosaveMinutes
    ),
    (
        "files.backup_before_save",
        Files,
        "Back up before saving",
        "Before overwriting a file, keep its previous contents in <file>.bak. Only one backup is kept.",
        Control::Toggle(|s| &mut s.files.backup_before_save)
    ),
];
impl Entry {
    pub fn matches(&self, query: &str) -> bool {
        if matches!(self.control, Control::FontStyle)
            && "editor.default_font_italic".contains(query)
        {
            return true;
        }
        let localized = |key| {
            crate::Language::ALL
                .into_iter()
                .any(|lang| lang.translate(key).to_lowercase().contains(query))
        };
        if matches!(self.control, Control::ColorScheme)
            && crate::ColorScheme::ALL
                .into_iter()
                .any(|s| localized(s.name()))
        {
            return true;
        }
        if matches!(self.control, Control::CustomColors)
            && ([
                "Reset custom colors",
                "Workbench & Canvas",
                "Circuit signals",
                "RGB",
                "Hex",
            ]
            .into_iter()
            .any(localized)
                || crate::theme::ColorSlot::ALL.iter().any(|&slot| {
                    slot.key().contains(query) || localized(crate::theme::slot_label(slot))
                }))
        {
            return true;
        }
        self.key.contains(query) || localized(self.label) || localized(self.help)
    }
    pub fn visible(&self, category: Category, query: &str) -> bool {
        if query.is_empty() {
            self.category == category
        } else {
            self.matches(query)
        }
    }
    pub fn copy(&self, target: &mut Settings, mut source: Settings) {
        match self.control {
            Control::Language => target.language = source.language,
            Control::MaxFrameRate => target.max_frame_rate = source.max_frame_rate,
            Control::SignalPalette => target.signal_palette = source.signal_palette,
            Control::Density => target.density = source.density,
            Control::Theme => target.theme = source.theme,
            Control::ColorScheme => target.color_scheme = source.color_scheme,
            Control::CustomColors => target.custom_colors = source.custom_colors,
            Control::Accent => target.accent = source.accent,
            Control::Scale => target.ui_scale = source.ui_scale,
            Control::Toggle(field) => *field(target) = *field(&mut source),
            Control::ProbeRadix => target.default_probe_radix = source.default_probe_radix,
            Control::Integer(field, _) => *field(target) = *field(&mut source),
            Control::FontFamily => target.default_font_family = source.default_font_family,
            Control::FontStyle => {
                target.default_font_bold = source.default_font_bold;
                target.default_font_italic = source.default_font_italic;
            }
            Control::FontSize => target.default_font_size = source.default_font_size,
            Control::GateSize => target.default_gate_size = source.default_gate_size,
            Control::Zoom => target.default_zoom = source.default_zoom,
            Control::FileDialog => target.files.file_dialog = source.files.file_dialog,
            Control::AutosaveMinutes => {
                target.files.autosave_minutes = source.files.autosave_minutes
            }
            Control::RecentLimit => target.workspace.recent_limit = source.workspace.recent_limit,
            Control::Frequency => target.tick_hz = source.tick_hz,
        }
    }
    pub fn merge(&self, target: &mut Settings, before: &Settings, after: &Settings) {
        // The two checkboxes share a reset button, but Retry replays each edit separately.
        if matches!(self.control, Control::FontStyle) {
            if before.default_font_bold != after.default_font_bold {
                target.default_font_bold = after.default_font_bold;
            }
            if before.default_font_italic != after.default_font_italic {
                target.default_font_italic = after.default_font_italic;
            }
        } else if matches!(self.control, Control::CustomColors) {
            for (colors, old, new) in [
                (
                    &mut target.custom_colors.light,
                    before.custom_colors.light,
                    after.custom_colors.light,
                ),
                (
                    &mut target.custom_colors.dark,
                    before.custom_colors.dark,
                    after.custom_colors.dark,
                ),
            ] {
                for &slot in crate::theme::ColorSlot::ALL {
                    if old.get(slot) != new.get(slot) {
                        colors.set(slot, new.get(slot));
                    }
                }
            }
        } else if self.changed(after, before) {
            self.copy(target, after.clone());
        }
    }
    pub fn changed(&self, current: &Settings, baseline: &Settings) -> bool {
        let mut one = baseline.clone();
        self.copy(&mut one, current.clone());
        *baseline != one
    }
}

#[cfg(test)]
mod tests;
