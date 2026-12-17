use crate::{canvas::Canvas, editor::Editor, i18n::tr, simulation::SimulationView, tf};
use egui::{Align2, Color32, FontId, Painter, Rect, Stroke, StrokeKind, Ui};
use logisim_core::{Component, Kind, MemoryContents, MemoryInterface, MemoryRole, Point};

pub(crate) use logisim_editor::memory::MemoryEditor;
pub use logisim_editor::memory::MemoryImportTarget;
use logisim_editor::memory::{Edit, parse_word};
impl crate::Workspace {
    pub fn memory_import_target(&self) -> Option<MemoryImportTarget> {
        self.editor.memory_import_target()
    }
    pub fn memory_import_is_current(&self, target: &MemoryImportTarget) -> bool {
        self.editor.memory_import_is_current(target)
    }
    pub fn complete_memory_import(
        &mut self,
        target: &MemoryImportTarget,
        contents: MemoryContents,
    ) -> bool {
        self.memory_editor
            .complete_memory_import(&mut self.editor, target, contents)
    }
}
pub(crate) fn fields(ui: &mut Ui, c: &mut Component) -> bool {
    if !c.kind.is_memory() {
        return false;
    }
    let before = (c.memory.address_bits, c.bits);
    let mut active = false;
    for (label, value, range) in [
        ("Address bits", &mut c.memory.address_bits, 2..=24),
        ("Data bits", &mut c.bits, 1..=32),
    ] {
        ui.label(tr(label));
        let r = ui.add(egui::DragValue::new(value).range(range));
        active |= r.has_focus() || r.dragged();
        ui.end_row();
    }
    if before != (c.memory.address_bits, c.bits) {
        c.memory.contents.resize(c.memory.address_bits, c.bits);
    }
    if c.kind == Kind::Ram {
        ui.label(tr("Data interface"));
        egui::ComboBox::from_id_salt("memory_interface")
            .width(135.0)
            .selected_text(tr(c.memory.interface.name()))
            .show_ui(ui, |ui| {
                for value in MemoryInterface::ALL {
                    ui.selectable_value(&mut c.memory.interface, value, tr(value.name()));
                }
            });
        ui.end_row();
    }
    ui.label(tr("Simplified mode"));
    ui.checkbox(&mut c.memory.simple, "");
    ui.end_row();
    ui.label(tr("Chip select active on"));
    ui.add_enabled_ui(c.memory_port(MemoryRole::Select).is_some(), |ui| {
        egui::ComboBox::from_id_salt("memory_select")
            .selected_text(tr(if c.memory.select_high {
                "High level"
            } else {
                "Low level"
            }))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut c.memory.select_high, false, tr("Low level"));
                ui.selectable_value(&mut c.memory.select_high, true, tr("High level"));
            });
    });
    ui.end_row();
    active
}
pub(crate) fn draw(
    p: &Painter,
    canvas: &Canvas,
    c: &Component,
    color: Color32,
    simulation: Option<&SimulationView>,
) {
    let at = |x, y| canvas.screen(c.position + Point::new(x, y));
    let z = canvas.camera.zoom;
    p.rect(
        Rect::from_min_max(at(-140, -40), at(0, 40)),
        3.0 * z,
        crate::theme::palette(p.ctx()).chrome,
        Stroke::new(1.6, color),
        StrokeKind::Inside,
    );
    let text = |x, y, align, label: String, size| {
        p.text(at(x, y), align, label, FontId::monospace(size * z), color);
    };
    text(
        -70,
        -32,
        Align2::CENTER_CENTER,
        format!("{} {} × {}", c.kind.name(), c.memory_capacity(), c.bits),
        7.0,
    );
    let contents = if c.kind == Kind::Rom {
        Some(&c.memory.contents)
    } else {
        simulation.and_then(|s| s.memories.get(&c.id))
    };
    let address = simulation
        .and_then(|s| s.ports.get(&(c.id, 1)))
        .and_then(|s| u32::from_str_radix(&s.binary, 2).ok())
        .unwrap_or(0);
    let start = (address / 4) * 4;
    for row in 0..4 {
        let a = start + row;
        if a >= c.memory_capacity() {
            break;
        }
        let y = -18 + row as i32 * 11;
        if a == address {
            p.rect_filled(
                Rect::from_min_max(at(-125, y - 5), at(-15, y + 5)),
                1.0,
                crate::theme::colors(p.ctx()).selected,
            );
        }
        text(
            -120,
            y,
            Align2::LEFT_CENTER,
            format!(
                "{:0width$X}",
                a,
                width = c.memory.address_bits.div_ceil(4) as usize
            ),
            7.0,
        );
        let word = contents.map_or(0, |words| words.get(a));
        let word_color = if c.kind == Kind::Ram && contents.is_some() {
            crate::theme::signal_text(p.ctx(), crate::SignalTone::word(c.bits, word))
        } else {
            color
        };
        p.text(
            at(-20, y),
            Align2::RIGHT_CENTER,
            format!("{:0width$X}", word, width = c.bits.div_ceil(4) as usize),
            FontId::monospace(7.0 * z),
            word_color,
        );
    }
    for port in c.memory_terminals() {
        use MemoryRole::*;
        let label = match port.role {
            Data => "D",
            Address => "A",
            Input => "D",
            Select => {
                if c.memory.select_high {
                    "CS"
                } else {
                    "/CS"
                }
            }
            Load => "LD",
            Store => "ST",
            Clear => "CLR",
            Clock => "",
        };
        let x = port.offset.x.clamp(-135, -5);
        let y = port.offset.y.clamp(-35, 34);
        text(x, y, Align2::CENTER_CENTER, label.into(), 5.0);
        if port.role == Clock {
            p.add(egui::Shape::line(
                vec![at(x - 4, 40), at(x, 35), at(x + 4, 40)],
                Stroke::new(1.3, color),
            ));
        }
    }
}

pub(crate) trait MemoryWidgets {
    fn show(
        &mut self,
        ctx: &egui::Context,
        editor: &mut Editor,
        files: &mut Vec<crate::FileAction>,
    );
    fn edit_range(&mut self, ui: &mut Ui, c: &Component, contents: &MemoryContents)
    -> Option<Edit>;
    fn words(&mut self, ui: &mut Ui, c: &Component, contents: &MemoryContents);
}
impl MemoryWidgets for MemoryEditor {
    fn show(
        &mut self,
        ctx: &egui::Context,
        editor: &mut Editor,
        files: &mut Vec<crate::FileAction>,
    ) {
        let Some((c, contents)) = self.prepare(editor) else {
            return;
        };
        let capacity = c.memory_capacity();
        let title = tr(if c.kind == Kind::Rom {
            "ROM contents"
        } else {
            "RAM contents"
        });
        let window = crate::dialog::Dialog::standard("memory_contents_editor", ctx);
        let mut edit = None;
        let dismiss = window.show(ctx, title, |dialog| {
            dialog.body(|ui| {
                if !c.label.is_empty() {
                    ui.label(&c.label);
                }
                let help = if c.kind == Kind::Rom {
                    "ROM contents are saved with the circuit. Edits support Undo."
                } else {
                    "RAM contents belong to this simulation instance. Reset clears them; circuit files do not save them."
                };
                ui.weak(tr(help));
                ui.label(tf!("{} words · {} bits per word", capacity, c.bits));
                ui.horizontal_wrapped(|ui| {
                    if ui.button(tr("Import .hex…")).clicked() {
                        files.push(crate::FileAction::ImportMemory);
                    }
                    ui.weak(tr("Replaces all words; missing addresses become zero."));
                });
                ui.separator();
                edit = self.edit_range(ui, &c, &contents);
                ui.separator();
                self.words(ui, &c, &contents);
            });
            dialog.footer("Close", |ui| {
                let pages = Self::pages(capacity);
                if ui.add_enabled(self.page() + 1 < pages, egui::Button::new(tr("Next page"))).clicked() {
                    self.set_page(self.page() + 1, capacity);
                }
                ui.monospace(format!("{} / {}", self.page() + 1, pages));
                if ui.add_enabled(self.page() > 0, egui::Button::new(tr("Previous page"))).clicked() {
                    self.set_page(self.page() - 1, capacity);
                }
            });
        });

        if let Some(edit) = edit {
            self.apply(editor, edit);
        }
        if dismiss != crate::dialog::Dismiss::Open {
            self.close(editor);
        }
    }
    fn edit_range(
        &mut self,
        ui: &mut Ui,
        c: &Component,
        contents: &MemoryContents,
    ) -> Option<Edit> {
        let capacity = c.memory_capacity();
        let digits = c.memory.address_bits.div_ceil(4) as usize;
        let mut edit = None;
        let value = ui
            .horizontal_wrapped(|ui| {
                ui.label(tr("Address (hex)"));
                let address = egui::DragValue::new(&mut self.address)
                    .range(0..=capacity - 1)
                    .hexadecimal(digits, false, true);
                if ui.add(address).changed() {
                    self.select_address(self.address, contents);
                }
                ui.label(tr("Value (hex)"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.value)
                        .id_salt("memory_word")
                        .desired_width(105.)
                        .char_limit(8),
                );
                let value = parse_word(&self.value, c.bits);
                if ui
                    .add_enabled(value.is_some(), egui::Button::new(tr("Write word")))
                    .clicked()
                {
                    edit = Some(Edit::Word);
                }
                value
            })
            .inner;
        if value.is_none() {
            ui.colored_label(
                crate::theme::palette(ui.ctx()).danger,
                tf!("Enter a hexadecimal value within {} bits.", c.bits),
            );
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(tr("Through address (hex)"));
            ui.add(
                egui::DragValue::new(&mut self.last)
                    .range(self.address..=capacity - 1)
                    .hexadecimal(digits, false, true),
            );
            if ui
                .add_enabled(value.is_some(), egui::Button::new(tr("Fill range")))
                .clicked()
            {
                edit = Some(Edit::Range);
            }
            if ui.button(tr("Clear contents")).clicked() {
                edit = Some(Edit::Clear);
            }
        });
        edit
    }

    fn words(&mut self, ui: &mut Ui, c: &Component, contents: &MemoryContents) {
        let capacity = c.memory_capacity();
        egui::Grid::new("memory_words")
            .min_col_width(
                (ui.available_width() / 5. - ui.spacing().item_spacing.x).clamp(28., 105.),
            )
            .striped(true)
            .show(ui, |ui| {
                for base in self.addresses(capacity).step_by(4) {
                    ui.monospace(format!(
                        "{:0width$X}",
                        base,
                        width = c.memory.address_bits.div_ceil(4) as usize
                    ));
                    for column in 0..4 {
                        let address = base + column;
                        if address >= capacity {
                            break;
                        }
                        let word = contents.get(address);
                        let mut label = egui::RichText::new(format!(
                            "{word:0width$X}",
                            width = c.bits.div_ceil(4) as usize
                        ))
                        .monospace();
                        if c.kind == Kind::Ram {
                            label = label.color(crate::theme::signal_text(
                                ui.ctx(),
                                crate::SignalTone::word(c.bits, word),
                            ));
                        }
                        if ui
                            .selectable_label(self.address == address, label)
                            .clicked()
                        {
                            self.select_address(address, contents);
                        }
                    }
                    ui.end_row();
                }
            });
    }
}
