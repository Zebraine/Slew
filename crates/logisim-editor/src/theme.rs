//! Shared workbench and signal tokens. Color channels are straight sRGB, never premultiplied.
pub use logisim_preferences::colors::{
    ColorScheme, ColorSlot, CustomThemeColors, ThemeColorOverrides,
};
mod chrome;
pub(crate) mod resolve;
mod schemes;
pub use resolve::{ResolvedSignals, ResolvedTheme, slot_label};
mod signal;
pub use chrome::{Accent, AccentColors, Density, Metrics, SidebarWidths, ThemeMode};
pub use signal::SignalPalette;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}
impl Rgba8 {
    pub const TRANSPARENT: Self = Self::new(0, 0, 0, 0);
    pub const WHITE: Self = rgb(0xffffff);
    pub const fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Self::new(r, g, b, 255)
    }
    pub fn opacity(self, factor: f32) -> Self {
        Self {
            a: (self.a as f32 * factor).round() as u8,
            ..self
        }
    }

    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
}

pub const fn rgb(hex: u32) -> Rgba8 {
    let [_, r, g, b] = hex.to_be_bytes();
    Rgba8::new(r, g, b, 255)
}

pub const ANIMATION_SECONDS: f32 = 0.12;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Palette {
    pub mode: ThemeMode,
    pub canvas: Rgba8,
    pub grid: Rgba8,
    pub surface: Rgba8,
    pub panel: Rgba8,
    pub inset: Rgba8,
    pub elevated: Rgba8,
    pub hairline: Rgba8,
    pub outline: Rgba8,
    pub scrim: Rgba8,
    pub chrome: Rgba8,
    pub sunken: Rgba8,
    pub border: Rgba8,
    pub border_strong: Rgba8,
    pub ink: Rgba8,
    pub muted: Rgba8,
    pub faint: Rgba8,
    pub success: Rgba8,
    pub warning: Rgba8,
    pub danger: Rgba8,
}

impl ThemeMode {
    pub const fn palette(self) -> &'static Palette {
        match self {
            Self::Light => &LIGHT,
            Self::Dark => &DARK,
        }
    }
}

const LIGHT: Palette = Palette {
    mode: ThemeMode::Light,
    canvas: rgb(0xFFFFFF),
    grid: rgb(0xCBD5E1),
    surface: rgb(0xFFFFFF),
    chrome: rgb(0xEFF3F8),
    panel: rgb(0xF7F9FC),
    inset: rgb(0xE9EEF5),
    elevated: rgb(0xFFFFFF),
    hairline: rgb(0xD1D9E5),
    outline: rgb(0x66768D),
    scrim: Rgba8::new(15, 23, 42, 90),
    sunken: rgb(0xEEF2F7),
    border: rgb(0xE2E8F0),
    border_strong: rgb(0xCBD5E1),
    ink: rgb(0x0F172A),
    muted: rgb(0x47586D),
    faint: rgb(0x94A3B8),
    success: rgb(0x15803D),
    warning: rgb(0xB45309),
    danger: rgb(0xAE1420),
};

const DARK: Palette = Palette {
    mode: ThemeMode::Dark,
    canvas: rgb(0x0B1220),
    grid: rgb(0x334155),
    surface: rgb(0x111827),
    chrome: rgb(0x172135),
    panel: rgb(0x121B2B),
    inset: rgb(0x0D1524),
    elevated: rgb(0x202C40),
    hairline: rgb(0x35435B),
    outline: rgb(0x899AB3),
    scrim: Rgba8::new(2, 6, 16, 155),
    sunken: rgb(0x1E293B),
    border: rgb(0x334155),
    border_strong: rgb(0x475569),
    ink: rgb(0xE2E8F0),
    muted: rgb(0xB1BED2),
    faint: rgb(0x64748B),
    success: rgb(0x4ADE80),
    warning: rgb(0xFBBF24),
    danger: rgb(0xFFADB3),
};

impl Palette {
    pub fn button_shadow(&self) -> Rgba8 {
        match self.mode {
            ThemeMode::Light => rgb(0x8c8c8c),
            ThemeMode::Dark => self.border_strong,
        }
    }

    pub fn component_ink(&self, rgb: [u8; 3], alpha: u8) -> Rgba8 {
        let [r, g, b] = match (self.mode, rgb) {
            (ThemeMode::Dark, [51, 65, 85] | [0, 0, 0]) => [self.ink.r, self.ink.g, self.ink.b],
            _ => rgb,
        };
        Rgba8::new(r, g, b, alpha)
    }
}

#[cfg(test)]
mod tests;
