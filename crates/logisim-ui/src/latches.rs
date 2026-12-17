use crate::i18n::tr;
use egui::Ui;
use logisim_core::{Component, ControlPosition, Kind, Latch, LatchEnable};

pub(crate) fn fields(ui: &mut Ui, c: &mut Component) {
    if !matches!(c.kind, Kind::Latch(_)) {
        return;
    }
    ui.label(tr("Trigger"));
    egui::ComboBox::from_id_salt("latch_enable")
        .selected_text(tr(c.latch_enable.name()))
        .show_ui(ui, |ui| {
            for mode in LatchEnable::ALL {
                if mode != LatchEnable::None || c.kind == Kind::Latch(Latch::Sr) {
                    ui.selectable_value(&mut c.latch_enable, mode, tr(mode.name()));
                }
            }
        });
    ui.end_row();
    ui.label(tr("New layout"));
    if ui.checkbox(&mut c.sequential.new_layout, "").changed() && !c.sequential.new_layout {
        c.sequential.controls = ControlPosition::Legacy;
    }
    ui.end_row();
    ui.label(tr("Preset / clear positions"));
    egui::ComboBox::from_id_salt("latch_controls")
        .selected_text(tr(c.sequential.controls.name()))
        .show_ui(ui, |ui| {
            for position in ControlPosition::ALL {
                ui.selectable_value(&mut c.sequential.controls, position, tr(position.name()));
            }
        });
    ui.end_row();
    ui.label(tr("Active-low preset / clear"));
    ui.checkbox(&mut c.sequential.negate_controls, "");
    ui.end_row();
}
