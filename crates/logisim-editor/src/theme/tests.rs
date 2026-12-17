use super::resolve::contrast;
use super::*;

#[test]
fn artwork_ink_keeps_straight_alpha_and_authored_colors() {
    let light = ThemeMode::Light.palette();
    let dark = ThemeMode::Dark.palette();
    let ink = Rgba8::new(dark.ink.r, dark.ink.g, dark.ink.b, 91);
    assert_eq!(dark.component_ink([0; 3], 91), ink);
    assert_eq!(dark.component_ink([51, 65, 85], 91), ink);
    assert_eq!(light.component_ink([0; 3], 91), Rgba8::new(0, 0, 0, 91));
    assert_eq!(
        dark.component_ink([218, 27, 38], 91),
        Rgba8::new(218, 27, 38, 91)
    );
}

#[test]
fn workbench_contrast_in_all_button_states() {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let p = mode.palette();
        for accent in Accent::ALL {
            let a = accent.tones(mode);
            let mut ratios = [a.base, a.hover, a.primary_pressed]
                .map(|bg| contrast(bg, a.on_primary))
                .to_vec();
            ratios.push(contrast(a.selected_fg, a.selected));
            let planes = [
                p.chrome, p.panel, p.inset, p.elevated, p.surface, p.sunken, p.canvas, a.selected,
                a.soft,
            ];
            for bg in planes {
                for fg in [p.ink, p.muted, a.selected_fg, p.danger] {
                    assert!(
                        contrast(fg, bg) >= 4.5,
                        "{mode:?} {accent:?} {fg:?} on {bg:?}"
                    );
                }
            }
            assert!(ratios.iter().all(|v| *v >= 4.5));
            for fg in [a.focus_ring, p.outline, a.base] {
                let min = planes
                    .map(|bg| contrast(fg, bg))
                    .into_iter()
                    .fold(f64::INFINITY, f64::min);
                assert!(min >= 3.0, "{mode:?} {accent:?} {fg:?}: {min}");
                ratios.push(min)
            }
            println!("{mode:?} {accent:?} {ratios:.2?}");
        }
    }
}

#[test]
fn built_in_schemes_have_readable_text_and_controls_in_each_mode() {
    for color_scheme in ColorScheme::ALL {
        for theme in [ThemeMode::Light, ThemeMode::Dark] {
            let s = crate::Settings {
                theme,
                color_scheme,
                ..Default::default()
            };
            let ResolvedTheme {
                palette: p,
                accent: a,
                signals,
            } = ResolvedTheme::from(&s);
            for bg in [p.canvas, p.surface, p.chrome, p.panel] {
                assert!(
                    contrast(p.ink, bg) >= 4.5,
                    "{color_scheme:?} {theme:?} ink on {bg:?}"
                );
            }
            for bg in [a.base, a.hover, a.primary_pressed] {
                assert!(
                    contrast(a.on_primary, bg) >= 4.5,
                    "{color_scheme:?} {theme:?} button"
                );
            }
            assert!(contrast(a.selected_fg, a.selected) >= 4.5);
            assert!(contrast(p.grid, p.canvas) > 1.3);
            use crate::SignalTone::*;
            for tone in [Low, High, Bus, Unknown, Error, WidthMismatch] {
                let color = signals.text_ink(tone);
                assert!(
                    contrast(color, p.canvas) >= 4.5 && contrast(color, p.surface) >= 4.5,
                    "{color_scheme:?} {theme:?} signal text {color:?}"
                );
            }
        }
    }
}

#[test]
fn mode_overrides_preserve_accessibility_choices_and_derive_readable_ink() {
    use crate::SignalTone::*;
    let mut s = crate::Settings {
        color_scheme: ColorScheme::Nord,
        accent: Accent::Teal,
        signal_palette: SignalPalette::ColorblindSafe,
        ..Default::default()
    };
    let light = ResolvedTheme::from(&s);
    assert_eq!(light.accent.base, rgb(0x5E81AC));
    s.theme = ThemeMode::Dark;
    let original = ResolvedTheme::from(&s);
    *s.colors_mut() = ThemeColorOverrides {
        canvas: Some([5; 3]),
        surface: Some([6; 3]),
        text: Some([225; 3]),
        accent: Some([255, 231, 22]),
        signal_high: Some([7; 3]),
        grid: Some([66; 3]),
        ..Default::default()
    };
    let ResolvedTheme {
        palette: p,
        accent: a,
        signals,
    } = ResolvedTheme::from(&s);
    assert_eq!(p.component_ink([0; 3], 255), p.ink);
    assert_eq!(p.grid, rgb(0x424242));
    assert_eq!(a.base, rgb(0xFFE716));
    assert!(contrast(a.on_primary, a.base) >= 4.5);
    assert_eq!(signals.ink(High), rgb(0x070707));
    assert!(contrast(signals.text_ink(High), p.surface) >= 4.5);
    assert_eq!(signals.ink(Low), s.signal_palette.ink(s.theme, Low));
    s.theme = ThemeMode::Light;
    assert_eq!(light, ResolvedTheme::from(&s));
    s.theme = ThemeMode::Dark;
    *s.colors_mut() = Default::default();
    assert_eq!(original, ResolvedTheme::from(&s));
}
