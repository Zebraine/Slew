//! Workbench metrics are logical points. Canvas coordinates and document artwork use their own units.
use super::Rgba8;
use crate::Vec2F;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ThemeMode {
    #[default]
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Density {
    #[default]
    Comfortable,
    Compact,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Accent {
    #[default]
    Indigo,
    Blue,
    Teal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AccentColors {
    pub base: Rgba8,
    pub hover: Rgba8,
    pub soft: Rgba8,
    pub selected: Rgba8,
    pub primary_pressed: Rgba8,
    pub on_primary: Rgba8,
    pub selected_fg: Rgba8,
    pub focus_ring: Rgba8,
}

impl Accent {
    pub const ALL: [Self; 3] = [Self::Indigo, Self::Blue, Self::Teal];

    pub fn label(self) -> &'static str {
        crate::i18n::tr(match self {
            Self::Indigo => "Indigo",
            Self::Blue => "Blue",
            Self::Teal => "Teal",
        })
    }

    pub fn tones(self, mode: ThemeMode) -> AccentColors {
        let [base, hover, soft, selected, primary_pressed] = match (mode, self) {
            (ThemeMode::Light, Self::Indigo) => [0x4F46E5, 0x4338CA, 0xEEF2FF, 0xE0E7FF, 0x3730A3],
            (ThemeMode::Light, Self::Blue) => [0x2563EB, 0x1D4ED8, 0xEFF6FF, 0xDBEAFE, 0x1E40AF],
            (ThemeMode::Light, Self::Teal) => [0x0F766E, 0x115E59, 0xF0FDFA, 0xCCFBF1, 0x134E4A],
            (ThemeMode::Dark, Self::Indigo) => [0x818CF8, 0xA5B4FC, 0x1E1B4B, 0x312E81, 0xC7D2FE],
            (ThemeMode::Dark, Self::Blue) => [0x60A5FA, 0x93C5FD, 0x172554, 0x1E3A8A, 0xBFDBFE],
            (ThemeMode::Dark, Self::Teal) => [0x2DD4BF, 0x5EEAD4, 0x042F2E, 0x134E4A, 0x99F6E4],
        }
        .map(super::rgb);
        AccentColors {
            base,
            hover,
            soft,
            selected,
            primary_pressed,
            on_primary: match mode {
                ThemeMode::Light => Rgba8::WHITE,
                ThemeMode::Dark => super::rgb(0x091122),
            },
            selected_fg: hover,
            focus_ring: hover,
        }
    }
}

#[derive(Clone, Copy)]
pub struct SidebarWidths {
    pub min: f32,
    pub default: f32,
    pub max: f32,
}

impl SidebarWidths {
    /// Store divider preferences in Comfortable units across theme switches.
    pub fn project(self, width: f32, target: Self) -> f32 {
        let (a, b, start, end) = if width <= self.default {
            (self.min, self.default, target.min, target.default)
        } else {
            (self.default, self.max, target.default, target.max)
        };
        let t = ((width - a) / (b - a)).clamp(0., 1.);
        (1. - t) * start + t * end
    }
}

#[derive(Clone, Copy)]
pub struct Metrics {
    pub menu: f32,
    pub toolbar_wide: f32,
    pub toolbar_wrapped: f32,
    pub zoom_bar: f32,
    pub icon_button: f32,
    pub row: f32,
    pub sidebar: SidebarWidths,
    pub card_margin: i8,
    pub dialog_margin: i8,
    pub dialog: Vec2F,
    pub large_dialog: Vec2F,
    pub settings_size: Vec2F,
    pub control: f32,
    pub gap: i8,
}

impl Density {
    pub const ALL: [Self; 2] = [Self::Comfortable, Self::Compact];

    pub fn label(self) -> &'static str {
        crate::i18n::tr(match self {
            Self::Comfortable => "Comfortable",
            Self::Compact => "Compact",
        })
    }

    pub fn metrics(self) -> Metrics {
        match self {
            Self::Comfortable => Metrics {
                menu: 30.,
                toolbar_wide: 50.,
                toolbar_wrapped: 78.,
                zoom_bar: 40.,
                icon_button: 28.,
                row: 30.,
                sidebar: SidebarWidths {
                    min: 230.,
                    default: 320.,
                    max: 380.,
                },
                card_margin: 8,
                dialog_margin: 12,
                dialog: Vec2F::new(660., 540.),
                large_dialog: Vec2F::new(800., 620.),
                settings_size: Vec2F::new(760., 560.),
                control: 28.,
                gap: 4,
            },
            Self::Compact => Metrics {
                menu: 28.,
                toolbar_wide: 44.,
                toolbar_wrapped: 68.,
                zoom_bar: 34.,
                icon_button: 24.,
                row: 26.,
                sidebar: SidebarWidths {
                    min: 210.,
                    default: 280.,
                    max: 340.,
                },
                card_margin: 6,
                dialog_margin: 8,
                dialog: Vec2F::new(620., 500.),
                large_dialog: Vec2F::new(740., 580.),
                settings_size: Vec2F::new(720., 520.),
                control: 26.,
                gap: 3,
            },
        }
    }
}
