use super::REGISTRY;
use crate::{Language, settings::*};

#[test]
fn registry_restores_each_field_without_changing_other_preferences() {
    let defaults = Settings::default();
    let alternative = Settings {
        wasm_engine: WasmEnginePreference::Wasmi,
        shortcuts: Default::default(),
        files: FileSettings {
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
        dark_artwork_contrast: false,
        accent: crate::Accent::Teal,
        ui_scale: UiScale::P150,
        reduce_motion: true,
        show_telemetry: false,
        signal_palette: SignalPalette::ColorblindSafe,
        show_wire_values: false,
        show_origin_marker: false,
        show_grid: false,
        default_zoom: DefaultZoom::Actual,
        highlight_net: false,
        show_connection_markers: false,
        invert_wheel_zoom: true,
        default_probe_radix: logisim_core::Radix::Hex,
        default_pin_bits: 8,
        default_gate_size: logisim_core::GateSize::Medium,
        default_font_family: crate::FontPreset::Serif,
        default_font_bold: true,
        default_font_italic: true,
        default_font_size: Some(24),
        default_gate_inputs: 4,
        default_tunnel_width: 13,
        remember_last_properties: true,
        simulation_mode: SimulationMode::Event,
        tick_hz: TickHz::new(1).unwrap(),
        truth_table: true,
    };
    let mut keys = std::collections::BTreeSet::new();
    let mut restored = alternative;
    for e in REGISTRY {
        assert!(keys.insert(e.key));
        assert!(e.changed(alternative, defaults), "{}", e.key);
        let mut changed = defaults;
        e.copy(&mut changed, alternative);
        assert_eq!(
            REGISTRY
                .iter()
                .filter(|f| f.changed(changed, defaults))
                .count(),
            1
        );
        e.copy(&mut changed, defaults);
        assert_eq!(changed, defaults);
        e.copy(&mut restored, defaults);
    }
    // Per-row resets leave the hidden v17 field intact.
    assert!(!keys.contains("simulation.mode"));
    assert_eq!(
        restored,
        Settings {
            simulation_mode: SimulationMode::Event,
            ..defaults
        }
    );
    assert_eq!(
        restored.with_changes(defaults, alternative).unwrap(),
        alternative
    );
    assert_eq!(
        restored.with_changes(alternative, defaults).unwrap(),
        defaults
    );
    let style = REGISTRY
        .iter()
        .find(|e| e.key == "editor.default_font_bold")
        .unwrap();
    assert!(style.matches("editor.default_font_italic"));
    let local = Settings {
        default_font_bold: true,
        ..defaults
    };
    let repaired = Settings {
        default_font_italic: true,
        ..defaults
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
