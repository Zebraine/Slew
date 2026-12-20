use slew_editor::{TickHz, simulation::frequency::format_target};
pub fn preset(hz: u32) -> String {
    if hz < 1024 {
        format!("{hz} Hz")
    } else {
        format!("{} Hz · {hz} Hz", format_target(hz))
    }
}
pub fn rate(text: &str) -> Option<TickHz> {
    text.trim().parse().ok().and_then(TickHz::new)
}
