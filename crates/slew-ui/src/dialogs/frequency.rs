use super::*;
use slew_editor::{
    TickHz,
    simulation::frequency::{MAX_TICK_HZ, PRESETS},
};

pub(crate) use slew_app::dialogs::frequency::{preset, rate};
impl Ui<'_> {
    pub(crate) fn frequency_value(&self, n: &str) -> Option<TickHz> {
        rate(self.ws.edit.as_ref().map_or(n, |(_, d)| &d.text))
    }
    pub(crate) fn frequency_body(&self, n: &str) -> Div {
        let value = self.frequency_value(n);
        let presets = PRESETS.into_iter().map(|hz| {
            let rate = TickHz::new(hz).expect("preset in range");
            self.toggle(preset(hz), Some(rate) == value, Action::Rate(rate))
        });
        let mut b = self
            .stack()
            .child(self.line().children(presets))
            .child(tr("Frequency (Hz)"))
            .child(row().child(self.text_field(Field::Rate, n.into(), 16, false, "")));
        if value.is_none() {
            b = b.child(self.warning(tf!("Enter a whole number from 1 to {}.", MAX_TICK_HZ)))
        }
        b
    }
}
