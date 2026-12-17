use crate::i18n::tr;
use egui::Ui;
use logisim_core::{Component, ControlPosition, CounterOverflow, Kind, Trigger};

pub(crate) fn fields(ui: &mut Ui, c: &mut Component) -> bool {
    let mut active = false;
    let s = &mut c.sequential;
    if c.kind == Kind::Clock {
        for (label, value) in [
            ("High duration (ticks)", &mut s.high_ticks),
            ("Low duration (ticks)", &mut s.low_ticks),
        ] {
            ui.label(tr(label));
            let r = ui.add(egui::DragValue::new(value).range(1..=65_535));
            active |= r.has_focus() || r.dragged();
            ui.end_row();
        }
    }
    if c.kind.is_storage() && !matches!(c.kind, Kind::Latch(_)) {
        ui.label(tr("Trigger"));
        egui::ComboBox::from_id_salt("storage_trigger")
            .selected_text(tr(s.trigger.name()))
            .show_ui(ui, |ui| {
                for trigger in Trigger::ALL {
                    if c.kind == Kind::Register
                        || matches!(trigger, Trigger::Rising | Trigger::Falling)
                    {
                        ui.selectable_value(&mut s.trigger, trigger, tr(trigger.name()));
                    }
                }
            });
        ui.end_row();
    }
    if c.kind == Kind::Random {
        ui.label(tr("Seed (0 = automatic)"));
        let r = ui.add(
            egui::DragValue::new(&mut s.random_seed)
                .range(i32::MIN..=i32::MAX)
                .speed(1),
        );
        active |= r.has_focus() || r.dragged();
        ui.end_row();
    }
    if c.kind == Kind::Counter {
        ui.label(tr("Maximum value (hex)"));
        let mask = u32::MAX >> (32 - c.bits.clamp(1, 32));
        let r = ui.add(
            egui::DragValue::new(&mut s.counter_max)
                .range(0..=mask)
                .hexadecimal(1, false, true),
        );
        active |= r.has_focus() || r.dragged();
        ui.end_row();
        ui.label(tr("Action on overflow"));
        egui::ComboBox::from_id_salt("counter_overflow")
            .selected_text(tr(s.counter_overflow.name()))
            .show_ui(ui, |ui| {
                for v in CounterOverflow::ALL {
                    ui.selectable_value(&mut s.counter_overflow, v, tr(v.name()));
                }
            });
        ui.end_row();
        ui.label(tr("Behavior"));
        egui::ComboBox::from_id_salt("counter_behavior")
            .selected_text(tr(if s.counter_old {
                "Old behavior"
            } else {
                "New behavior"
            }))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut s.counter_old, false, tr("New behavior"));
                ui.selectable_value(&mut s.counter_old, true, tr("Old behavior"));
            });
        ui.end_row();
    }
    if c.kind == Kind::Register {
        ui.label(tr("Chip select active on"));
        egui::ComboBox::from_id_salt("register_select")
            .selected_text(tr(if s.select_high {
                "High level"
            } else {
                "Low level"
            }))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut s.select_high, false, tr("Low level"));
                ui.selectable_value(&mut s.select_high, true, tr("High level"));
            });
        ui.end_row();
    }
    if matches!(c.kind, Kind::FlipFlop(_)) {
        ui.label(tr("New layout"));
        if ui.checkbox(&mut s.new_layout, "").changed() {
            s.controls = if s.new_layout {
                ControlPosition::AboveBelow
            } else {
                ControlPosition::Legacy
            };
        }
        ui.end_row();
        ui.label(tr("Preset / clear positions"));
        ui.add_enabled_ui(s.new_layout, |ui| {
            egui::ComboBox::from_id_salt("storage_controls")
                .selected_text(tr(s.controls.name()))
                .show_ui(ui, |ui| {
                    for value in ControlPosition::ALL {
                        ui.selectable_value(&mut s.controls, value, tr(value.name()));
                    }
                });
        });
        ui.end_row();
        ui.label(tr("Active-low preset / clear"));
        ui.checkbox(&mut s.negate_controls, "");
        ui.end_row();
    }
    active
}
