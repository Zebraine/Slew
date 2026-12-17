use super::*;
use crate::{Settings, SignalTone};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ResolvedTheme {
    pub palette: Palette,
    pub accent: AccentColors,
    pub signals: ResolvedSignals,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ResolvedSignals {
    wires: [Rgba8; 6],
    text: [Rgba8; 6],
}

impl ResolvedSignals {
    pub fn ink(&self, tone: SignalTone) -> Rgba8 {
        self.wires[tone as usize]
    }
    pub fn text_ink(&self, tone: SignalTone) -> Rgba8 {
        self.text[tone as usize]
    }
}

pub fn slot_label(slot: ColorSlot) -> &'static str {
    use ColorSlot::*;
    match slot {
        Canvas => "Canvas",
        Grid => "Grid dots",
        Surface => "Surface",
        Chrome => "Chrome",
        Panel => "Panel",
        Border => "Border",
        Text => "Text",
        Accent => "Accent",
        SignalLow => "Low (0)",
        SignalHigh => "High (1)",
        SignalBus => "Bus",
        SignalUnknown => "Unknown (X)",
        SignalError => "Error (E)",
        SignalMismatch => "Mismatch",
    }
}

impl ResolvedTheme {
    /// The actual swatch, including inherited values for unedited slots.
    pub fn color(&self, slot: ColorSlot) -> Rgba8 {
        use ColorSlot::*;
        let p = &self.palette;
        match slot {
            Canvas => p.canvas,
            Grid => p.grid,
            Surface => p.surface,
            Chrome => p.chrome,
            Panel => p.panel,
            Border => p.border,
            Text => p.ink,
            Accent => self.accent.base,
            SignalLow => self.signals.ink(SignalTone::Low),
            SignalHigh => self.signals.ink(SignalTone::High),
            SignalBus => self.signals.ink(SignalTone::Bus),
            SignalUnknown => self.signals.ink(SignalTone::Unknown),
            SignalError => self.signals.ink(SignalTone::Error),
            SignalMismatch => self.signals.ink(SignalTone::WidthMismatch),
        }
    }
}

impl Rgba8 {
    pub fn channels(self) -> [u8; 3] {
        [self.r, self.g, self.b]
    }
    fn mix(self, other: Self, fraction: f64) -> Self {
        let blend =
            |a: u8, b: u8| (f64::from(a) * (1. - fraction) + f64::from(b) * fraction).round() as u8;
        Self::from_rgb(
            blend(self.r, other.r),
            blend(self.g, other.g),
            blend(self.b, other.b),
        )
    }
    fn luminance(self) -> f64 {
        let [r, g, b] = self.channels().map(|v| {
            let x = f64::from(v) / 255.;
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }
}

fn ratio(a: f64, b: f64) -> f64 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
pub(crate) fn contrast(a: Rgba8, b: Rgba8) -> f64 {
    ratio(a.luminance(), b.luminance())
}

// Keep the hue as close as possible to the chosen color. If the user mixes
// opposite-polarity surfaces, favor the first (primary) background.
fn readable<const N: usize>(ink: Rgba8, backgrounds: [Rgba8; N], min: f64) -> Rgba8 {
    let levels = backgrounds.map(Rgba8::luminance);
    let meets = |c: Rgba8| {
        let l = c.luminance();
        levels.iter().all(|&bg| ratio(l, bg) >= min)
    };
    if meets(ink) {
        return ink;
    }
    let pole = if ratio(0., levels[0]) >= ratio(1., levels[0]) {
        rgb(0)
    } else {
        Rgba8::WHITE
    };
    if !meets(pole) {
        return pole;
    }
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..9 {
        let mid = (lo + hi) / 2.;
        if meets(ink.mix(pole, mid)) {
            hi = mid
        } else {
            lo = mid
        }
    }
    ink.mix(pole, hi)
}

fn accent_colors(base: Rgba8, p: &Palette) -> AccentColors {
    let black = rgb(0);
    let (on_primary, away) = if contrast(base, black) >= contrast(base, Rgba8::WHITE) {
        (black, Rgba8::WHITE)
    } else {
        (Rgba8::WHITE, black)
    };
    // Prefer a visible change on pure black and white accents as well.
    let state = |amount| {
        let toward = base.mix(on_primary, amount);
        if contrast(toward, on_primary) >= 4.5 {
            toward
        } else {
            base.mix(away, amount)
        }
    };
    let soft = p.surface.mix(base, 0.10);
    let selected = p.surface.mix(base, 0.18);
    let planes = [p.surface, p.chrome, p.panel, soft, selected];
    AccentColors {
        base,
        on_primary,
        soft,
        selected,
        hover: state(0.10),
        primary_pressed: state(0.18),
        selected_fg: readable(base, planes, 4.5),
        focus_ring: readable(base, planes, 3.),
    }
}

impl From<&Settings> for ResolvedTheme {
    fn from(s: &Settings) -> Self {
        use SignalTone::*;
        let mode = s.theme;
        let c = s.colors();
        let apply = |custom: Option<[u8; 3]>, fallback| {
            custom.map_or(fallback, |[r, g, b]| Rgba8::from_rgb(r, g, b))
        };
        let tones = [Low, High, Bus, Unknown, Error, WidthMismatch];
        let mut p = *mode.palette();
        let mut accent = s.accent.tones(mode);
        let mut wires = tones.map(|tone| s.signal_palette.ink(mode, tone));
        let mut text = tones.map(|tone| s.signal_palette.text_ink(mode, tone));
        let named = schemes::scheme(s.color_scheme, mode);
        let scheme_signals = named.is_some() && s.signal_palette == SignalPalette::Default;
        if let Some(ref scheme) = named {
            p.canvas = scheme.canvas;
            p.chrome = scheme.chrome;
            p.surface = scheme.surface;
            p.panel = scheme.panel;
            p.ink = scheme.ink;
            p.grid = scheme.grid;
            p.border = scheme.border;
            accent.base = scheme.accent;
            if scheme_signals {
                wires = scheme.signals;
            }
        }

        p.canvas = apply(c.canvas, p.canvas);
        p.surface = apply(c.surface, p.surface);
        p.chrome = apply(c.chrome, p.chrome);
        p.panel = apply(c.panel, p.panel);
        p.grid = apply(c.grid, p.grid);
        p.border = apply(c.border, p.border);
        p.ink = apply(c.text, p.ink);

        let surfaces =
            named.is_some() || c.surface.is_some() || c.chrome.is_some() || c.panel.is_some();
        if surfaces {
            p.inset = p.surface.mix(p.chrome, 0.45);
            p.elevated = p.surface;
            p.sunken = p.panel.mix(p.chrome, 0.5);
        }
        if surfaces || c.text.is_some() {
            let planes = [p.surface, p.chrome, p.panel];
            p.muted = readable(p.ink.mix(p.surface, 0.23), planes, 4.5);
            p.faint = readable(p.ink.mix(p.chrome, 0.5), planes, 2.5);
            p.danger = readable(p.danger, planes, 4.5);
            p.warning = readable(p.warning, planes, 4.5);
            p.success = readable(p.success, planes, 4.5);
        }
        if surfaces || c.border.is_some() || c.text.is_some() || c.canvas.is_some() {
            p.hairline = p.border.mix(p.surface, 0.30);
            p.border_strong = readable(p.border.mix(p.ink, 0.16), [p.surface, p.canvas], 1.6);
            p.outline = readable(
                p.border.mix(p.ink, 0.42),
                [p.surface, p.chrome, p.panel],
                3.,
            );
        }
        if surfaces || c.accent.is_some() {
            accent = accent_colors(apply(c.accent, accent.base), &p);
        }

        let overrides = [
            c.signal_low,
            c.signal_high,
            c.signal_bus,
            c.signal_unknown,
            c.signal_error,
            c.signal_mismatch,
        ];
        for (i, custom) in overrides.into_iter().enumerate() {
            wires[i] = apply(custom, wires[i]);
            if scheme_signals
                || custom.is_some()
                || surfaces
                || c.canvas.is_some()
                || c.accent.is_some()
            {
                text[i] = readable(
                    wires[i],
                    [p.surface, p.canvas, p.inset, accent.selected],
                    4.5,
                );
            }
        }
        Self {
            palette: p,
            accent,
            signals: ResolvedSignals { wires, text },
        }
    }
}
