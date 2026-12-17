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
