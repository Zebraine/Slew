use slew_editor::{SignalTone, ThemeMode, i18n::tr, theme::ColorSlot};
pub fn mode_name(mode: ThemeMode) -> &'static str {
    tr(match mode {
        ThemeMode::Light => "Light",
        ThemeMode::Dark => "Dark",
    })
}

pub const SIGNALS: [(&str, SignalTone); 6] = [
    ("0", SignalTone::Low),
    ("1", SignalTone::High),
    ("bus", SignalTone::Bus),
    ("X", SignalTone::Unknown),
    ("E", SignalTone::Error),
    ("mismatch", SignalTone::WidthMismatch),
];

pub fn groups() -> [(&'static str, &'static [ColorSlot]); 2] {
    let (workbench, signals) = ColorSlot::ALL.split_at(8);
    [
        ("Workbench & Canvas", workbench),
        ("Circuit signals", signals),
    ]
}
