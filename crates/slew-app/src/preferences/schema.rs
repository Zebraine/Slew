//! Versioned disk representation. The UI owns the validated preference types.
use slew_editor::{Accent, Density, Language, Settings, SignalPalette, ThemeMode};

use super::{MIN_WINDOW_SIZE, WindowState};
use slew_editor::CONFIG_VERSION;
use slew_preferences::host::WorkspaceLayout;
use slew_preferences::schema::{
    self as wire, AccentCode, Appearance, DensityCode, Editor, General, Generation, LanguageCode,
    SignalPaletteCode, Simulation, ThemeCode,
};
type File<R = Vec<String>, W = WindowState, P = WorkspaceLayout> = wire::File<R, W, P>;

macro_rules! bridge {
    ($read:ident,$write:ident,$ui:ident,$disk:ident; $($v:ident),+) => {
        fn $read(value:$disk)->$ui {match value {$($disk::$v=>$ui::$v),+}}
        fn $write(value:$ui)->$disk {match value {$($ui::$v=>$disk::$v),+}}
    }
}
bridge!(language_from_disk,language_to_disk,Language,LanguageCode; English,SimplifiedChinese);
bridge!(theme_from_disk,theme_to_disk,ThemeMode,ThemeCode; Light,Dark);
bridge!(accent_from_disk,accent_to_disk,Accent,AccentCode; Indigo,Blue,Teal);
bridge!(density_from_disk,density_to_disk,Density,DensityCode; Comfortable,Compact);
bridge!(signal_palette_from_disk,signal_palette_to_disk,SignalPalette,SignalPaletteCode; Default,HighContrast,ColorblindSafe);
#[derive(Default, Clone)]
pub(super) struct PluginSettings {
    pub fallback_directory: Option<String>,
}

fn fallback_directory(value: &serde_json::Value) -> Option<String> {
    let text = value.as_str()?;
    let path = std::path::Path::new(text);
    match super::canonical_plugin_directory(path) {
        Ok(path) => path.into_os_string().into_string().ok(),
        // A configured directory can be temporarily inaccessible (for example a network mount).
        Err(e) if path.is_absolute() && e.kind() == std::io::ErrorKind::PermissionDenied => {
            Some(text.to_owned())
        }
        Err(_) => None,
    }
}

#[derive(Default)]
pub(super) struct Config {
    pub plugins: PluginSettings,
    pub libraries: slew_preferences::model::Libraries,
    pub settings: Settings,
    pub recent: Vec<String>,
    pub window: WindowState,
    pub panels: WorkspaceLayout,
}

pub(super) fn decode(bytes: &[u8]) -> Result<Config, &'static str> {
    let file: File = serde_json::from_slice(bytes).map_err(|_| "Unknown or invalid settings.")?;
    let settings = validated(&file)?;
    if file.version == 1
        && (file.recent.is_some() || file.panels.is_some() || file.window.is_some())
    {
        return Err("Unknown or invalid settings.");
    }
    let libraries = file.resolved_libraries();
    let recent = file.recent.unwrap_or_default();
    let panels = file.panels.unwrap_or_default();
    let window = file.window.unwrap_or_default();
    slew_preferences::host::validate(window, panels, &recent)?;
    Ok(Config {
        libraries,
        plugins: PluginSettings {
            fallback_directory: file
                .plugins
                .as_ref()
                .and_then(|p| fallback_directory(&p.fallback_directory)),
        },
        settings,
        recent,
        panels,
        window: WindowState {
            width: window.width.max(MIN_WINDOW_SIZE.0),
            height: window.height.max(MIN_WINDOW_SIZE.1),
            ..window
        },
    })
}

pub(super) fn decode_settings(bytes: &[u8]) -> Result<Settings, String> {
    use serde::de::IgnoredAny;
    if bytes.len() > slew_file::MAX_BYTES {
        return Err("File exceeds the 8 MiB limit.".into());
    }
    // Host history and geometry can occur in a local config copied by the user.
    // Validate host libraries too, but import only portable settings. Both
    // directories and repositories belong to the destination machine.
    let file: File<IgnoredAny, IgnoredAny, IgnoredAny> =
        serde_json::from_slice(bytes).map_err(|error| match error.classify() {
            serde_json::error::Category::Data => {
                slew_editor::tf!("Invalid preference: {}", error)
            }
            _ => slew_editor::tf!("Invalid settings JSON: {}", error),
        })?;
    validated(&file).map_err(str::to_owned)
}

fn validated<R, W, P>(file: &File<R, W, P>) -> Result<Settings, &'static str> {
    let (ui_scale, tick_hz) = file.validate()?;
    let workspace = file.workspace.unwrap_or_default();
    Ok(Settings {
        shortcuts: file.shortcuts,
        files: file.files,
        workspace,
        language: language_from_disk(file.general.language),
        density: density_from_disk(file.appearance.density),
        theme: theme_from_disk(file.appearance.theme),
        color_scheme: file.appearance.color_scheme,
        custom_colors: file.appearance.custom_colors,
        dark_artwork_contrast: file.appearance.dark_artwork_contrast,
        accent: accent_from_disk(file.appearance.accent),
        ui_scale,
        reduce_motion: file.appearance.reduce_motion,
        show_telemetry: file.appearance.show_telemetry,
        max_frame_rate: file.appearance.max_frame_rate,
        signal_palette: signal_palette_from_disk(file.appearance.signal_palette),
        show_wire_values: file.appearance.show_wire_values,
        show_origin_marker: file.appearance.show_origin_marker,
        show_grid: file.editor.show_grid,
        default_zoom: file.editor.default_zoom,
        highlight_net: file.editor.highlight_net,
        show_connection_markers: file.editor.show_connection_markers,
        wire_overlapping_ports: file.editor.wire_overlapping_ports,
        invert_wheel_zoom: file.editor.invert_wheel_zoom,
        default_probe_radix: file.editor.default_probe_radix,
        default_pin_bits: file.editor.default_pin_bits,
        default_gate_size: file.editor.default_gate_size,
        default_font_family: file.editor.default_font_family.clone(),
        default_font_bold: file.editor.default_font_bold,
        default_font_italic: file.editor.default_font_italic,
        default_font_size: file.editor.default_font_size,
        default_gate_inputs: file.editor.default_gate_inputs,
        default_tunnel_width: file.editor.default_tunnel_width,
        remember_last_properties: file.editor.remember_last_properties,
        tick_hz,
        truth_table: file.generation.truth_table,
    })
}
pub(super) fn encode(config: &Config) -> Vec<u8> {
    bytes(&File {
        libraries: Some(config.libraries.clone().into()),
        plugins: Some(wire::PluginFields {
            fallback_directory: serde_json::Value::from(config.plugins.fallback_directory.clone()),
        }),
        panels: Some(config.panels),
        window: Some(config.window),
        recent: Some(config.recent.clone()),
        ..portable(&config.settings)
    })
}

pub(super) fn encode_settings(settings: &Settings) -> Vec<u8> {
    bytes(&portable(settings))
}

fn portable(s: &Settings) -> File {
    File {
        libraries: None,
        plugins: None,
        recent: None,
        window: None,
        panels: None,
        workspace: Some(s.workspace),
        version: CONFIG_VERSION,
        shortcuts: s.shortcuts,
        files: s.files,
        general: General {
            language: language_to_disk(s.language),
        },
        appearance: Appearance {
            density: density_to_disk(s.density),
            theme: theme_to_disk(s.theme),
            color_scheme: s.color_scheme,
            custom_colors: s.custom_colors,
            dark_artwork_contrast: s.dark_artwork_contrast,
            accent: accent_to_disk(s.accent),
            ui_scale: f64::from(s.ui_scale.percent()) / 100.0,
            reduce_motion: s.reduce_motion,
            show_telemetry: s.show_telemetry,
            max_frame_rate: s.max_frame_rate,
            signal_palette: signal_palette_to_disk(s.signal_palette),
            show_wire_values: s.show_wire_values,
            show_origin_marker: s.show_origin_marker,
        },
        editor: Editor {
            show_grid: s.show_grid,
            default_zoom: s.default_zoom,
            highlight_net: s.highlight_net,
            show_connection_markers: s.show_connection_markers,
            wire_overlapping_ports: s.wire_overlapping_ports,
            invert_wheel_zoom: s.invert_wheel_zoom,
            default_probe_radix: s.default_probe_radix,
            default_pin_bits: s.default_pin_bits,
            default_gate_size: s.default_gate_size,
            default_font_family: s.default_font_family.clone(),
            default_font_bold: s.default_font_bold,
            default_font_italic: s.default_font_italic,
            default_font_size: s.default_font_size,
            default_gate_inputs: s.default_gate_inputs,
            default_tunnel_width: s.default_tunnel_width,
            remember_last_properties: s.remember_last_properties,
        },
        simulation: Simulation {
            tick_hz: s.tick_hz.get(),
        },
        generation: Generation {
            truth_table: s.truth_table,
        },
    }
}

fn bytes(file: &File) -> Vec<u8> {
    let mut bytes =
        serde_json::to_vec_pretty(file).expect("typed preferences have a JSON representation");
    bytes.push(b'\n');
    bytes
}
