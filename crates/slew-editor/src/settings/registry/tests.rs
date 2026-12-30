use super::REGISTRY;
use crate::{Language, settings::*};

#[test]
fn registry_restores_each_field_without_changing_other_preferences() {
    let defaults = Settings::default();
    let alternative = Settings {
        shortcuts: Default::default(),
        files: FileSettings {
            file_dialog: FileDialogMode::System,
            autosave: false,
            autosave_minutes: 30,
            backup_before_save: true,
        },
        workspace: WorkspaceSettings {
            recent_limit: 3,
            reopen_last: true,
            restore_window: false,
            restore_panels: false,
        },
        language: Language::SimplifiedChinese,
        density: crate::Density::Compact,
        theme: crate::ThemeMode::Dark,
        color_scheme: crate::ColorScheme::Nord,
        custom_colors: crate::CustomThemeColors {
            light: crate::ThemeColorOverrides {
                canvas: Some([1, 2, 3]),
                ..Default::default()
            },
            dark: crate::ThemeColorOverrides {
                signal_high: Some([12, 34, 56]),
                ..Default::default()
            },
        },
        dark_artwork_contrast: false,
        accent: crate::Accent::Teal,
        ui_scale: UiScale::P150,
        reduce_motion: true,
        show_telemetry: false,
        max_frame_rate: MaxFrameRate::Hz60,
        signal_palette: SignalPalette::ColorblindSafe,
        show_wire_values: false,
        show_origin_marker: false,
        show_grid: false,
        default_zoom: DefaultZoom::Actual,
        highlight_net: false,
        show_connection_markers: false,
        wire_overlapping_ports: false,
        invert_wheel_zoom: true,
        default_probe_radix: slew_core::Radix::Hex,
        default_pin_bits: 8,
        default_gate_size: slew_core::GateSize::Medium,
        default_font_family: crate::FontPreset::Serif,
        default_font_bold: true,
        default_font_italic: true,
        default_font_size: Some(24),
        default_gate_inputs: 4,
        default_tunnel_width: 13,
        remember_last_properties: true,
        tick_hz: TickHz::new(1).unwrap(),
        truth_table: true,
    };
    let mut keys = std::collections::BTreeSet::new();
    let mut restored = alternative.clone();
    for e in REGISTRY {
        assert!(keys.insert(e.key));
        assert!(e.changed(&alternative, &defaults), "{}", e.key);
        let mut changed = defaults.clone();
        e.copy(&mut changed, alternative.clone());
        assert_eq!(
            REGISTRY
                .iter()
                .filter(|f| f.changed(&changed, &defaults))
                .count(),
            1
        );
        e.copy(&mut changed, defaults.clone());
        assert_eq!(changed, defaults);
        e.copy(&mut restored, defaults.clone());
    }
    assert!(!keys.contains("simulation.mode"));
    assert!(!keys.contains("plugins.wasm_engine"));
    assert_eq!(restored, defaults);
    assert_eq!(
        restored
            .clone()
            .with_changes(defaults.clone(), alternative.clone())
            .unwrap(),
        alternative
    );
    assert_eq!(
        restored
            .with_changes(alternative.clone(), defaults.clone())
            .unwrap(),
        defaults
    );
    let mut repaired_colors = defaults.clone();
    repaired_colors.custom_colors.light.grid = Some([88; 3]);
    repaired_colors.custom_colors.dark.accent = Some([99; 3]);
    let merged = repaired_colors
        .with_changes(defaults.clone(), alternative)
        .unwrap();
    assert_eq!(merged.custom_colors.light.grid, Some([88; 3]));
    assert_eq!(merged.custom_colors.dark.accent, Some([99; 3]));
    assert_eq!(merged.custom_colors.light.canvas, Some([1, 2, 3]));
    let style = REGISTRY
        .iter()
        .find(|e| e.key == "editor.default_font_bold")
        .unwrap();
    assert!(style.matches("editor.default_font_italic"));
    let local = Settings {
        default_font_bold: true,
        ..defaults.clone()
    };
    let repaired = Settings {
        default_font_italic: true,
        ..defaults.clone()
    };
    let merged = repaired.with_changes(defaults, local).unwrap();
    assert!(merged.default_font_bold && merged.default_font_italic);
}

#[test]
fn search_finds_settings_by_key_and_localized_label_or_description_across_categories() {
    use crate::i18n::{tr, with_language};
    for language in Language::ALL {
        with_language(language, || {
            for entry in REGISTRY {
                let other = if entry.category == super::Category::General {
                    super::Category::Files
                } else {
                    super::Category::General
                };
                assert!(!entry.visible(other, ""));
                for term in [entry.key, tr(entry.label), tr(entry.help)] {
                    assert!(
                        entry.visible(other, &term.to_lowercase()),
                        "{language:?} / {term}"
                    );
                }
            }
        });
    }
}

#[test]
fn search_indexes_every_scheme_and_both_languages_for_color_slots() {
    let entry = |key| REGISTRY.iter().find(|e| e.key == key).unwrap();
    for scheme in crate::ColorScheme::ALL {
        assert!(entry("appearance.color_scheme").matches(&scheme.name().to_lowercase()));
    }
    for q in [
        "grid dots",
        "自定义颜色",
        "工作台与画布",
        "电路信号",
        "signal_mismatch",
        "网格点",
        "rgb",
        "hex",
    ] {
        assert!(entry("appearance.custom_colors").matches(q), "{q}");
    }
}
