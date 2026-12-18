use super::{ColorScheme, Rgba8, ThemeMode, rgb};

pub(super) struct Scheme {
    pub canvas: Rgba8,
    pub chrome: Rgba8,
    pub surface: Rgba8,
    pub panel: Rgba8,
    pub ink: Rgba8,
    pub grid: Rgba8,
    pub border: Rgba8,
    pub accent: Rgba8,
    pub signals: [Rgba8; 6],
}

pub(super) fn scheme(name: ColorScheme, mode: ThemeMode) -> Option<Scheme> {
    use ColorScheme::*;
    use ThemeMode::*;
    // Each pair uses its own neutral ramp and signal hues. Signal order is
    // low, high, bus, unknown, error, width mismatch.
    #[rustfmt::skip]
    let (planes, signals) = match (name, mode) {
        (Default, _) => return None,
        // canvas, chrome, surface, panel, ink, grid, border, accent
        (Ayu, Light) => (
            [0xFAFAFA, 0xF3F4F5, 0xFFFFFF, 0xF7F8F9, 0x5C6166, 0xBBC4CE, 0xD3D9E1, 0xE68A00],
            [0x397443, 0x72A300, 0x47748E, 0x8953B9, 0xD13F54, 0xC36B00]),
        (Ayu, Dark) => (
            [0x0B0E14, 0x11151C, 0x151A21, 0x10141A, 0xBFBDB6, 0x3D4653, 0x303947, 0xE6B450],
            [0x45A58D, 0xAAD94C, 0x59C2FF, 0xD2A6FF, 0xF07178, 0xFF8F40]),
        (Gruvbox, Light) => (
            [0xFBF1C7, 0xEBDBB2, 0xFFF8D9, 0xF2E5BC, 0x3C3836, 0xBDAE93, 0xCCB995, 0xAF3A03],
            [0x427B58, 0x79740E, 0x076678, 0x8F3F71, 0x9D0006, 0xB57614]),
        (Gruvbox, Dark) => (
            [0x282828, 0x1D2021, 0x32302F, 0x2D2B2A, 0xEBDBB2, 0x5C554E, 0x504945, 0xFE8019],
            [0x689D6A, 0xB8BB26, 0x83A598, 0xD3869B, 0xFB4934, 0xFABD2F]),
        (Nord, Light) => (
            [0xECEFF4, 0xE5E9F0, 0xF8FAFC, 0xECEFF4, 0x2E3440, 0xACBACC, 0xC4CFDE, 0x5E81AC],
            [0x366F70, 0x5F873D, 0x416A95, 0x906490, 0xAB4050, 0xB15F37]),
        (Nord, Dark) => (
            [0x2E3440, 0x242933, 0x3B4252, 0x303643, 0xECEFF4, 0x58667C, 0x4C566A, 0x88C0D0],
            [0x76AFA9, 0xA3BE8C, 0x81A1C1, 0xC5A3C9, 0xEB8792, 0xEBCB8B]),
        (Catppuccin, Light) => (
            [0xEFF1F5, 0xE6E9EF, 0xF9FAFC, 0xECEEF4, 0x4C4F69, 0xACB0BE, 0xCCD0DA, 0x8839EF],
            [0x147D78, 0x409B24, 0x1E66F5, 0x8839EF, 0xD20F39, 0xB7670A]),
        (Catppuccin, Dark) => (
            [0x1E1E2E, 0x181825, 0x252536, 0x1B1B29, 0xCDD6F4, 0x494961, 0x45475A, 0xCBA6F7],
            [0x55BBA9, 0xA6E3A1, 0x89B4FA, 0xCBA6F7, 0xF38BA8, 0xFAB387]),
        (Solarized, Light) => (
            [0xFDF6E3, 0xEEE8D5, 0xFFFBEF, 0xF7F0DC, 0x073642, 0xB2B8AB, 0xCBC9B7, 0x268BD2],
            [0x17756D, 0x859900, 0x2678B2, 0x6C71C4, 0xDC322F, 0xB58900]),
        (Solarized, Dark) => (
            [0x002B36, 0x073642, 0x06333D, 0x01303B, 0xEEE8D5, 0x305965, 0x26515D, 0x2AA198],
            [0x2AA198, 0xA5B900, 0x389FE8, 0x979BE9, 0xFF615E, 0xDBA800]),
    };
    let [canvas, chrome, surface, panel, ink, grid, border, accent] = planes.map(rgb);
    Some(Scheme {
        canvas,
        chrome,
        surface,
        panel,
        ink,
        grid,
        border,
        accent,
        signals: signals.map(rgb),
    })
}
