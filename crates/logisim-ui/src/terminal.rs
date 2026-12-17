use crate::i18n::tr;
use egui::Ui;
use logisim_core::{Component, Kind, Trigger};

pub use logisim_editor::TtyView;
pub(crate) fn fields(ui: &mut Ui, c: &mut Component) -> bool {
    ui.label(tr("Character encoding"));
    egui::ComboBox::from_id_salt("terminal_encoding")
        .selected_text(tr(if c.bits == 7 {
            "ASCII (7-bit)"
        } else {
            "UTF-16 (16-bit)"
        }))
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut c.bits, 7, tr("ASCII (7-bit)"));
            ui.selectable_value(&mut c.bits, 16, tr("UTF-16 (16-bit)"));
        });
    ui.end_row();
    let mut active = false;
    if c.kind == Kind::Keyboard {
        ui.label(tr("Buffer length"));
        let r = ui.add(egui::DragValue::new(&mut c.terminal.buffer_len).range(1..=256));
        active |= r.has_focus() || r.dragged();
        ui.end_row();
    } else {
        for (label, value, max) in [
            ("Display rows", &mut c.terminal.rows, 48),
            ("Display columns", &mut c.terminal.columns, 120),
        ] {
            ui.label(tr(label));
            let r = ui.add(egui::DragValue::new(value).range(1..=max));
            active |= r.has_focus() || r.dragged();
            ui.end_row();
        }
    }
    ui.label(tr("Trigger"));
    egui::ComboBox::from_id_salt("terminal_trigger")
        .selected_text(tr(c.terminal.trigger.name()))
        .show_ui(ui, |ui| {
            for trigger in [Trigger::Rising, Trigger::Falling] {
                ui.selectable_value(&mut c.terminal.trigger, trigger, tr(trigger.name()));
            }
        });
    ui.end_row();
    if c.kind == Kind::Tty {
        for (label, color) in [
            ("Text color", &mut c.io.on_color),
            ("Background", &mut c.io.background),
        ] {
            ui.label(tr(label));
            ui.color_edit_button_srgba_unmultiplied(color);
            ui.end_row();
        }
    }
    active
}
