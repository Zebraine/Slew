use crate::i18n::tr;
use egui::Ui;
use logisim_core::{Component, Kind, Plexer};
pub(crate) fn fields(ui: &mut Ui, c: &mut Component) -> bool {
    let Kind::Plexer(kind) = c.kind else {
        return false;
    };
    let p = &mut c.plexing;
    if kind == Plexer::DisplayDecoder {
        ui.label(tr("Bus input"));
        ui.checkbox(&mut p.multibit, "").on_hover_text(tr(
            "Changing the input format keeps wire positions; reconnect data inputs.",
        ));
        ui.end_row();
        return false;
    }
    let mut active = false;
    if kind == Plexer::BitSelector {
        ui.label(tr("Output bits"));
        let r = ui.add(egui::DragValue::new(&mut p.group_bits).range(1..=32));
        active |= r.has_focus() || r.dragged();
        ui.end_row();
    }
    ui.label(tr("Select bits"));
    if kind == Plexer::BitSelector {
        let groups = c.bits.clamp(1, 32).div_ceil(p.group_bits.clamp(1, 32));
        ui.label((8 - (groups - 1).leading_zeros() as u8).max(1).to_string());
    } else {
        let r = ui.add(egui::DragValue::new(&mut p.select_bits).range(1..=5));
        active |= r.has_focus() || r.dragged();
    }
    ui.end_row();
    if kind != Plexer::PriorityEncoder {
        ui.label(tr("Select location"));
        egui::ComboBox::from_id_salt("plexer_select_location")
            .selected_text(tr(if p.top_right {
                "Top / right"
            } else {
                "Bottom / left"
            }))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut p.top_right, false, tr("Bottom / left"));
                ui.selectable_value(&mut p.top_right, true, tr("Top / right"));
            });
        ui.end_row();
        if kind == Plexer::BitSelector {
            return active;
        }
        ui.label(tr("Include enable"));
        ui.checkbox(&mut p.enable, "");
        ui.end_row();
        if kind != Plexer::Multiplexer {
            ui.label(tr("Three-state outputs"));
            ui.checkbox(&mut p.three_state, "");
            ui.end_row();
        }
    }
    for (key, label, value) in [
        ("plexer_disabled", "Disabled output", &mut p.disabled_zero),
        ("plexer_no_input", "No input state", &mut p.no_input_zero),
    ] {
        if label == "No input state" && kind != Plexer::PriorityEncoder {
            continue;
        }
        ui.label(tr(label));
        egui::ComboBox::from_id_salt(key)
            .selected_text(tr(if *value { "Zero output" } else { "Floating" }))
            .show_ui(ui, |ui| {
                ui.selectable_value(value, false, tr("Floating"));
                ui.selectable_value(value, true, tr("Zero output"));
            });
        ui.end_row();
    }
    active
}
