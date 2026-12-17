use crate::{editor::Editor, i18n::tr, tf};
use egui::Ui;
use logisim_core::{Component, Kind, MemoryContents, MemoryInterface, MemoryRole};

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
