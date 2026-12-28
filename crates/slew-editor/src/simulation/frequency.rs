use crate::{TickHz, i18n::tr, tf};
pub use slew_preferences::model::{DEFAULT_TICK_HZ, MAX_TICK_HZ};
pub const PRESETS: [u32; 16] = [
    1,
    2,
    4,
    8,
    16,
    32,
    64,
    128,
    256,
    512,
    1024,
    2048,
    4096,
    8192,
    16384,
    MAX_TICK_HZ,
];

pub fn presets() -> impl Iterator<Item = TickHz> {
    PRESETS
        .into_iter()
        .map(|hz| TickHz::new(hz).unwrap())
        .chain([TickHz::UNLIMITED])
}

// Frequency shorthand follows the binary tick presets: 1k = 1024 Hz.
pub fn format_target(hz: u32) -> String {
    if hz < 1024 {
        hz.to_string()
    } else {
        let scaled = format!("{:.3}", f64::from(hz) / 1024.0);
        format!("{}k", scaled.trim_end_matches('0').trim_end_matches('.'))
    }
}

pub fn target_label(rate: TickHz) -> String {
    match rate.hz() {
        Some(hz) => tf!("Target: {} Hz", format_target(hz.get())),
        None => tr("Target: Unlimited").into(),
    }
}

pub fn format_actual(hz: f64) -> String {
    if hz < 1024.0 {
        format!("{hz:.1}")
    } else if hz < 1_048_576.0 {
        format!("{:.1}k", hz / 1024.0)
    } else {
        format!("{:.1}M", hz / 1_048_576.0)
    }
}
