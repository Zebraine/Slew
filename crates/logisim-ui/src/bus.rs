use crate::i18n::tr;
use egui::Ui;
use logisim_core::{Component, GateSize, Kind, Pull};

pub(crate) fn fields(ui: &mut Ui, c: &mut Component) {
    if c.kind == Kind::PullResistor {
        ui.label(tr("Pull direction"));
        egui::ComboBox::from_id_salt("bus_pull")
            .selected_text(tr(c.bus.pull.name()))
            .show_ui(ui, |ui| {
                for pull in Pull::ALL {
                    ui.selectable_value(&mut c.bus.pull, pull, tr(pull.name()));
                }
            });
        ui.end_row();
    }
    if !c.kind.is_controlled() {
        return;
    }
    if c.kind == Kind::ControlledInverter {
        ui.label(tr("Gate size"));
        egui::ComboBox::from_id_salt("bus_gate_size")
            .selected_text(tr(c.bus.size.name()))
            .show_ui(ui, |ui| {
                for size in [GateSize::Narrow, GateSize::Wide] {
                    ui.selectable_value(&mut c.bus.size, size, tr(size.name()));
                }
            });
        ui.end_row();
    }
    ui.label(tr("Control location"));
    egui::ComboBox::from_id_salt("bus_control_side")
        .selected_text(tr(if c.bus.control_left {
            "Left-handed"
        } else {
            "Right-handed"
        }))
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut c.bus.control_left, false, tr("Right-handed"));
            ui.selectable_value(&mut c.bus.control_left, true, tr("Left-handed"));
        })
        .response
        .on_hover_text(tr(
            "Changing control location or gate size keeps wire positions; reconnect moved ports.",
        ));
    ui.end_row();
    ui.label(tr("Negate control input"));
    ui.checkbox(&mut c.bus.negate_control, "");
    ui.end_row();
}
