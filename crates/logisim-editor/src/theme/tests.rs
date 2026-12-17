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

fn contrast(a: Rgba8, b: Rgba8) -> f64 {
    let luminance = |c: Rgba8| {
        assert_eq!(c.a, 255);
        let [r, g, b] = [c.r, c.g, c.b].map(|n| {
            let x = f64::from(n) / 255.;
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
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
