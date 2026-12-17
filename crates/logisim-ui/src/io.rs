use crate::i18n::tr;
use egui::Ui;
use logisim_core::{Component, Kind, MatrixInput, Radix};
pub(crate) fn fields(ui: &mut Ui, c: &mut Component) -> bool {
    let mut active = false;
    if !c.kind.is_io() {
        return false;
    }
    if c.kind.is_terminal() {
        return crate::terminal::fields(ui, c);
    }
    if c.kind == Kind::RgbLed {
        ui.label(tr("8-bit color channels"));
        ui.checkbox(&mut c.io.rgb_multibit, "");
        ui.end_row();
        return active;
    }
    if c.kind == Kind::DotMatrix {
        ui.label(tr("Input format"));
        egui::ComboBox::from_id_salt("matrix_input")
            .selected_text(tr(c.io.matrix_input.name()))
            .show_ui(ui, |ui| {
                for mode in MatrixInput::ALL {
                    ui.selectable_value(&mut c.io.matrix_input, mode, tr(mode.name()));
                }
            });
        ui.end_row();
        for (label, value) in [
            ("Matrix columns", &mut c.io.matrix_columns),
            ("Matrix rows", &mut c.io.matrix_rows),
        ] {
            ui.label(tr(label));
            let r = ui.add(egui::DragValue::new(value).range(1..=32));
            active |= r.has_focus() || r.dragged();
            ui.end_row();
        }
        ui.label(tr("Light persistence (ticks)"));
        let r =
            ui.add(egui::DragValue::new(&mut c.io.matrix_persistence).range(0..=i32::MAX as u32));
        active |= r.has_focus() || r.dragged();
        ui.end_row();
        ui.label(tr("Dot shape"));
        egui::ComboBox::from_id_salt("matrix_shape")
            .selected_text(tr(if c.io.matrix_circular {
                "Circular"
            } else {
                "Square"
            }))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut c.io.matrix_circular, false, tr("Square"));
                ui.selectable_value(&mut c.io.matrix_circular, true, tr("Circular"));
            });
        ui.end_row();
    }
    if c.kind == Kind::DipSwitch {
        ui.label(tr("Number of switches"));
        let r = ui.add(egui::DragValue::new(&mut c.io.switch_count).range(1..=32));
        active |= r.has_focus() || r.dragged();
        ui.end_row();
    }
    if c.kind == Kind::Slider {
        ui.label(tr("Value (hex)"));
        let max = c.slider_max();
        let r = ui.add(
            egui::DragValue::new(&mut c.io.slider_value)
                .hexadecimal(usize::from(c.bits.div_ceil(4)), false, true)
                .range(0..=max),
        );
        active |= r.has_focus() || r.dragged();
        ui.end_row();
        ui.label(tr("Direction"));
        egui::ComboBox::from_id_salt("slider_direction")
            .selected_text(tr(if c.io.slider_reverse {
                "Right to left"
            } else {
                "Left to right"
            }))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut c.io.slider_reverse, false, tr("Left to right"));
                ui.selectable_value(&mut c.io.slider_reverse, true, tr("Right to left"));
            });
        ui.end_row();
        ui.label(tr("Radix"));
        egui::ComboBox::from_id_salt("slider_radix")
            .selected_text(tr(c.radix.name()))
            .show_ui(ui, |ui| {
                for r in Radix::ALL {
                    ui.selectable_value(&mut c.radix, r, tr(r.name()));
                }
            });
        ui.end_row();
    }
    if c.kind == Kind::Joystick {
        ui.label(tr("Label color"));
        ui.color_edit_button_srgb(&mut c.color);
        ui.end_row();
    }
    ui.label(tr(if c.kind == Kind::Joystick {
        "Stick color"
    } else if c.kind == Kind::Button {
        "Button color"
    } else if matches!(c.kind, Kind::Switch | Kind::DipSwitch | Kind::Slider) {
        "Body color"
    } else {
        "On color"
    }));
    ui.color_edit_button_srgba_unmultiplied(&mut c.io.on_color);
    ui.end_row();
    if matches!(
        c.kind,
        Kind::Led | Kind::SevenSegment | Kind::HexDisplay | Kind::DotMatrix
    ) {
        ui.label(tr("Off color"));
        ui.color_edit_button_srgba_unmultiplied(&mut c.io.off_color);
        ui.end_row();
    }
    if matches!(c.kind, Kind::SevenSegment | Kind::HexDisplay) {
        ui.label(tr("Background"));
        ui.color_edit_button_srgba_unmultiplied(&mut c.io.background);
        ui.end_row();
    }
    if matches!(c.kind, Kind::Led | Kind::SevenSegment) {
        ui.label(tr("Active on high"));
        ui.checkbox(&mut c.io.active_high, "");
        ui.end_row();
    }
    active
}
#[cfg(test)]
pub(crate) fn slider_knob(c: &Component) -> egui::Vec2 {
    crate::canvas::vector(logisim_editor::bounds::slider_knob(c))
}
