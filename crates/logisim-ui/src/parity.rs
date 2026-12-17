use crate::{i18n::tr, tf};
use egui::Ui;
use logisim_core::{Component, GateSize, Kind, ParityOutput};

pub(crate) fn fields(ui: &mut Ui, c: &mut Component) -> bool {
    if !matches!(c.kind, Kind::Parity(_)) {
        return false;
    }
    ui.label(tr("Inputs"));
    let response = ui.add(egui::DragValue::new(&mut c.parity.inputs).range(2..=32));
    let active = response.has_focus() || response.dragged();
    ui.end_row();
    ui.label(tr("Gate size"));
    egui::ComboBox::from_id_salt("parity_gate_size")
        .selected_text(tr(c.parity.size.name()))
        .show_ui(ui, |ui| {
            for size in [GateSize::Narrow, GateSize::Medium, GateSize::Wide] {
                ui.selectable_value(&mut c.parity.size, size, tr(size.name()));
            }
        });
    ui.end_row();
    ui.label(tr("Output value"));
    egui::ComboBox::from_id_salt("parity_output")
        .selected_text(tr(c.parity.output.name()))
        .show_ui(ui, |ui| {
            for mode in ParityOutput::ALL {
                ui.selectable_value(&mut c.parity.output, mode, tr(mode.name()));
            }
        });
    ui.end_row();
    for i in 0..c.input_count() {
        ui.label(tf!("Invert input {}", i + 1));
        let mut inverted = c.parity_negated(i);
        if ui
            .push_id(("parity_inversion", i), |ui| ui.checkbox(&mut inverted, ""))
            .inner
            .changed()
        {
            c.parity.negated ^= 1 << i;
        }
        ui.end_row();
    }
    active
}
