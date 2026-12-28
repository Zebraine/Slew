use slew_editor::{TickHz, i18n::tr, simulation::frequency::format_target};

pub fn preset(rate: TickHz) -> String {
    match rate.hz() {
        None => tr("Unlimited").into(),
        Some(hz) if hz.get() < 1024 => format!("{hz} Hz"),
        Some(hz) => format!("{} Hz · {hz} Hz", format_target(hz.get())),
    }
}

pub fn rate(text: &str) -> Option<TickHz> {
    text.trim().parse().ok().and_then(TickHz::new)
}
