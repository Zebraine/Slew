pub use logisim_preferences::model::{DEFAULT_TICK_HZ, MAX_TICK_HZ};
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

// Frequency shorthand follows the binary tick presets: 1k = 1024 Hz.
pub fn format_target(hz: u32) -> String {
    if hz < 1024 {
        hz.to_string()
    } else {
        let scaled = format!("{:.3}", f64::from(hz) / 1024.0);
        format!("{}k", scaled.trim_end_matches('0').trim_end_matches('.'))
    }
}

pub fn format_actual(hz: f64) -> String {
    if hz < 1024.0 {
        format!("{hz:.1}")
    } else {
        format!("{:.1}k", hz / 1024.0)
    }
}
