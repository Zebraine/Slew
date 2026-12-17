use crate::i18n::tr;
use egui::Ui;
use logisim_core::{Component, Kind, TransistorType};

pub(crate) fn fields(ui: &mut Ui, c: &mut Component) {
    if !c.kind.is_transistor() {
        return;
    }
    if c.kind == Kind::Transistor {
        ui.label(tr("Transistor type"));
        egui::ComboBox::from_id_salt("transistor_type")
            .selected_text(tr(c.transistor.transistor_type.name()))
            .show_ui(ui, |ui| {
                for t in TransistorType::ALL {
                    ui.selectable_value(&mut c.transistor.transistor_type, t, tr(t.name()));
                }
            });
        ui.end_row();
    }
    ui.label(tr("Gate location"));
    egui::ComboBox::from_id_salt("transistor_gate_location")
        .selected_text(tr(if c.transistor.gate_bottom_right {
            "Bottom/Right"
        } else {
            "Top/Left"
        }))
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut c.transistor.gate_bottom_right, false, tr("Top/Left"));
            ui.selectable_value(
                &mut c.transistor.gate_bottom_right,
                true,
                tr("Bottom/Right"),
            );
        })
        .response
        .on_hover_text(tr(
            "Changing gate location or facing keeps wire positions; reconnect moved ports.",
        ));
    ui.end_row();
}
