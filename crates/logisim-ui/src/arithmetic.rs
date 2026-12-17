use crate::i18n::tr;
use egui::Ui;
use logisim_core::{Arithmetic, BitSearch, Component, Kind, Shift};

pub(crate) fn fields(ui: &mut Ui, c: &mut Component) -> bool {
    let mut active = false;
    match c.kind {
        Kind::Arithmetic(Arithmetic::BitAdder) => {
            ui.label(tr("Inputs"));
            let r = ui
                .add(egui::DragValue::new(&mut c.arithmetic.bit_inputs).range(1..=32))
                .on_hover_text(tr(
                    "Changing the input count keeps wire positions; reconnect moved inputs.",
                ));
            active = r.has_focus() || r.dragged();
            ui.end_row();
            ui.label(tr("Output bits"));
            ui.label(c.arithmetic_output_bits().to_string());
            ui.end_row();
        }
        Kind::Arithmetic(Arithmetic::BitFinder) => {
            ui.label(tr("Search type"));
            egui::ComboBox::from_id_salt("arithmetic_bit_search")
                .selected_text(tr(c.arithmetic.search.name()))
                .show_ui(ui, |ui| {
                    for mode in BitSearch::ALL {
                        ui.selectable_value(&mut c.arithmetic.search, mode, tr(mode.name()));
                    }
                });
            ui.end_row();
            ui.label(tr("Index bits"));
            ui.label(c.arithmetic_output_bits().to_string());
            ui.end_row();
        }
        Kind::Arithmetic(Arithmetic::Comparator) => {
            ui.label(tr("Numeric type"));
            let name = |signed| {
                tr(if signed {
                    "Two's complement"
                } else {
                    "Unsigned"
                })
            };
            egui::ComboBox::from_id_salt("arithmetic_numeric_type")
                .selected_text(name(c.arithmetic.signed))
                .show_ui(ui, |ui| {
                    for signed in [true, false] {
                        ui.selectable_value(&mut c.arithmetic.signed, signed, name(signed));
                    }
                });
            ui.end_row();
        }
        Kind::Arithmetic(Arithmetic::Shifter) => {
            ui.label(tr("Shift type"));
            egui::ComboBox::from_id_salt("arithmetic_shift_type")
                .selected_text(tr(c.arithmetic.shift.name()))
                .show_ui(ui, |ui| {
                    for shift in Shift::ALL {
                        ui.selectable_value(&mut c.arithmetic.shift, shift, tr(shift.name()));
                    }
                });
            ui.end_row();
            ui.label(tr("Shift amount bits"));
            ui.label(c.shift_amount_bits().to_string());
            ui.end_row();
        }
        _ => {}
    }
    active
}
