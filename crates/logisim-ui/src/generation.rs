//! The analyzer is a session draft. Only Build commits an editable circuit.
mod jobs;
use logisim_editor::generation::Tab;
pub(crate) use logisim_editor::generation::{Generator, Memory};
pub use logisim_editor::generation::{Reply, Request};

use crate::{Workspace, editor::Editor, i18n::tr, tf};
use egui::Ui;
use logisim_core::{
    Circuit,
    generation::{Error, Form, MAX_EXPRESSION_BYTES, RebuildTarget},
};

#[cfg(test)]
use logisim_core::generation::Analysis;

pub(crate) trait GeneratorUi {
    fn show(&mut self, ctx: &egui::Context, truth_table_generation: bool);
    fn controls(&mut self, ui: &mut Ui, truth_table_generation: bool, height: f32);
    fn variables(&mut self, ui: &mut Ui, input: bool, height: f32);
    fn unmaterialized_table(&mut self, ui: &mut Ui);
    fn table(&mut self, ui: &mut Ui, height: f32);
    fn output_selector(&mut self, ui: &mut Ui) -> bool;
    fn expression(&mut self, ui: &mut Ui);
    fn simplify_controls(&mut self, ui: &mut Ui);
}

impl GeneratorUi for Generator {
    fn show(&mut self, ctx: &egui::Context, truth_table_generation: bool) {
        if !self.open {
            return;
        }
        if !truth_table_generation {
            self.hide_truth_table();
        }
        let dismiss = crate::dialog::Dialog::large("circuit-generator", ctx).show(
            ctx,
            tr("Combinational Circuit Generator"),
            |dialog| {
                let height = (dialog.body_height() - 160.).clamp(100., 380.);
                dialog.body(|ui| self.controls(ui, truth_table_generation, height));
                dialog.footer("Close", |ui| {
                    if ui
                        .add_enabled(
                            !self.pending()
                                && !self.building
                                && !self.analysis.outputs().is_empty(),
                            egui::Button::new(tr("Build Circuit")),
                        )
                        .clicked()
                    {
                        self.request_build();
                    }
                    if self.computing {
                        if ui.button(tr("Cancel")).clicked() {
                            self.cancel_computation();
                        }
                        ui.label(tr("Computing…"));
                        ui.spinner();
                    }
                });
            },
        );
        if dismiss != crate::dialog::Dismiss::Open {
            self.cancel_computation();
            self.open = false;
        }
    }

    fn controls(&mut self, ui: &mut Ui, truth_table_generation: bool, height: f32) {
        if truth_table_generation {
            ui.weak(tr(
                "Truth tables: 12 inputs · Expressions: 32 inputs · Outputs: 32",
            ));
        } else {
            let inputs = if self.analysis.is_expression_mode() {
                logisim_core::generation::MAX_INPUTS
            } else {
                logisim_core::generation::MAX_TABLE_INPUTS
            };
            ui.weak(tf!(
                "Inputs: {} · Outputs: {}",
                inputs,
                logisim_core::generation::MAX_OUTPUTS
            ));
        }
        let pending = self.pending();
        let mut expression_mode = self.analysis.is_expression_mode();
        if truth_table_generation
            && ui
                .add_enabled(
                    !pending && !self.computing,
                    egui::Checkbox::new(&mut expression_mode, tr("Expression mode")),
                )
                .on_hover_text(tr(
                    "Switching to expressions resolves all x entries to 0 or 1.",
                ))
                .changed()
        {
            self.request_mode(expression_mode);
        }
        ui.horizontal_wrapped(|ui| {
            for (tab, label) in [
                (Tab::Inputs, "Input variables"),
                (Tab::Outputs, "Output variables"),
                (Tab::Table, "Truth Table"),
                (Tab::Expression, "Expression"),
            ] {
                if tab == Tab::Table && !truth_table_generation {
                    continue;
                }
                if ui
                    .add_enabled(
                        !pending || tab == Tab::Expression,
                        egui::Button::selectable(self.tab == tab, tr(label)),
                    )
                    .clicked()
                {
                    self.tab = tab;
                    self.error = None;
                }
            }
        });
        ui.separator();
        ui.add_enabled_ui(!self.building, |ui| match self.tab {
            Tab::Inputs => self.variables(ui, true, height),
            Tab::Outputs => self.variables(ui, false, height),
            Tab::Expression => self.expression(ui),
            Tab::Table => self.table(ui, height),
        });
        ui.separator();
        ui.add_enabled_ui(!self.building, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut self.two_input_only, tr("Use two-input gates only"));
                ui.checkbox(&mut self.nand_only, tr("Use NAND gates only")).on_hover_text(tr(
                    "Convert all logic gates, including XOR, to NAND gates. Pins and constants are retained.",
                ));
            });
        });
        if pending {
            ui.weak(tr("Apply or revert the expression before continuing."));
        }
        if let Some(error) = &self.error {
            ui.colored_label(
                crate::theme::palette(ui.ctx()).danger,
                format!("{} {}", tr(error.message), error.detail),
            );
        }
        ui.horizontal_wrapped(|ui| {
            if let Some(target) = &self.target {
                ui.add_enabled(
                    !self.building,
                    egui::Checkbox::new(
                        &mut self.replace_target,
                        tf!("Replace circuit: {}", target.name()),
                    ),
                );
            }
            if !self.replace_target {
                ui.label(tr("New circuit name"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.name)
                        .id_salt("generated-name")
                        .char_limit(1024)
                        .desired_width(200.0),
                );
            }
        });
    }
    fn variables(&mut self, ui: &mut Ui, input: bool, height: f32) {
        let limit = if !input {
            logisim_core::generation::MAX_OUTPUTS
        } else if self.analysis.is_expression_mode() {
            logisim_core::generation::MAX_INPUTS
        } else {
            logisim_core::generation::MAX_TABLE_INPUTS
        };
        let names: Vec<_> = if input {
            self.analysis.inputs().to_vec()
        } else {
            self.analysis
                .outputs()
                .iter()
                .map(|o| o.name().to_owned())
                .collect()
        };
        let fields = if input {
            &mut self.inputs
        } else {
            &mut self.outputs
        };
        let mut action = None;
        ui.horizontal_top(|ui| {
            egui::ScrollArea::vertical()
                .id_salt(("generator-variable-list", input))
                .max_width(220.0)
                .max_height((height - 160.0).clamp(60.0, 200.0))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.set_min_width(200.0);
                        for (index, name) in names.iter().enumerate() {
                            if ui
                                .selectable_label(fields.selected == Some(index), name)
                                .clicked()
                            {
                                fields.selected = Some(index);
                                fields.name = name.clone();
                            }
                        }
                        if names.is_empty() {
                            ui.weak(tr("No variables"));
                        }
                    });
                });
            ui.vertical(|ui| {
                let selected = fields.selected.filter(|i| *i < names.len());
                if ui
                    .add_enabled(selected.is_some(), egui::Button::new(tr("Remove")))
                    .clicked()
                {
                    action = Some(0);
                }
                if ui
                    .add_enabled(
                        selected.is_some_and(|i| i > 0),
                        egui::Button::new(tr("Move Up")),
                    )
                    .clicked()
                {
                    action = Some(1);
                }
                if ui
                    .add_enabled(
                        selected.is_some_and(|i| i + 1 < names.len()),
                        egui::Button::new(tr("Move Down")),
                    )
                    .clicked()
                {
                    action = Some(2);
                }
            });
        });
        ui.add_space(12.0);
        ui.label(tr("Variable name"));
        ui.add(
            egui::TextEdit::singleline(&mut fields.name)
                .id_salt(("generator-variable", input))
                .char_limit(32)
                .desired_width(f32::INFINITY),
        );
        ui.horizontal(|ui| {
            if ui
                .add_enabled(fields.selected.is_some(), egui::Button::new(tr("Rename")))
                .clicked()
            {
                action = Some(3);
            }
            if ui
                .add_enabled(names.len() < limit, egui::Button::new(tr("Add")))
                .clicked()
            {
                action = Some(4);
            }
        });
        if input && !self.analysis.is_expression_mode() {
            ui.weak(tr("The first input is the most significant table bit. Removing an input turns conflicting rows into x."));
        }
        if let Some(action) = action {
            let i = fields.selected.unwrap_or(0);
            let result = match action {
                0 => {
                    let result = self.analysis.remove(input, i);
                    if result.is_ok() {
                        fields.selected = None;
                    }
                    result
                }
                1 | 2 => {
                    let target = if action == 1 { i - 1 } else { i + 1 };
                    let result = self.analysis.swap(input, i, target);
                    if result.is_ok() {
                        fields.selected = Some(target);
                    }
                    result
                }
                3 => self.analysis.rename(input, i, fields.name.clone()),
                _ => {
                    let result = if input {
                        self.analysis.add_input(fields.name.clone())
                    } else {
                        self.analysis.add_output(fields.name.clone())
                    };
                    if result.is_ok() {
                        fields.selected = Some(names.len());
                    }
                    result
                }
            };
            self.result(result);
        }
    }
    fn unmaterialized_table(&mut self, ui: &mut Ui) {
        ui.weak(tr("Expressions are stored without enumerating inputs. Generate a complete table only when needed."));
        if self.analysis.inputs().len() > logisim_core::generation::MAX_TABLE_INPUTS {
            ui.weak(tr(
                "Complete truth tables support at most 12 inputs. The expressions are preserved.",
            ));
        } else if ui
            .add_enabled(!self.computing, egui::Button::new(tr("Create Truth Table")))
            .clicked()
        {
            self.request_mode(false);
        }
    }
    fn table(&mut self, ui: &mut Ui, height: f32) {
        if self.analysis.is_expression_mode() {
            self.unmaterialized_table(ui);
            return;
        }
        ui.weak(tr("Click an output: 0 → 1 → x. x is a don't-care and will become 0 or 1 in the generated circuit."));
        let mut edit = None;
        let columns = self.analysis.inputs().len() + self.analysis.outputs().len();
        let spacing = ui.spacing().item_spacing;
        let width = (ui.available_width() - ui.spacing().scroll.allocated_width()).max(1.);
        let per_line = ((width + spacing.x) / (40. + spacing.x)).floor().max(1.) as usize;
        let per_line = per_line.min(columns.max(1));
        let cell_width = ((width + spacing.x) / per_line as f32 - spacing.x).min(64.);
        let lines = columns.div_ceil(per_line).max(1);
        let cell_height = crate::theme::metrics(ui.ctx()).control;
        let row_height = (cell_height + spacing.y) * lines as f32 - spacing.y;
        let inputs = self.analysis.inputs();
        let outputs = self.analysis.outputs();
        egui::ScrollArea::vertical()
            .id_salt("truth-table")
            .max_height((height - 24.0).max(60.0))
            .show_rows(ui, row_height, self.analysis.rows() + 1, |ui, range| {
                for display_row in range {
                    ui.push_id(display_row, |ui| {
                        for start in (0..columns).step_by(per_line) {
                            ui.horizontal(|ui| {
                                for col in start..(start + per_line).min(columns) {
                                    let name = if col < inputs.len() {
                                        inputs[col].as_str()
                                    } else {
                                        outputs[col - inputs.len()].name()
                                    };
                                    let size = [cell_width, cell_height];
                                    if display_row == 0 {
                                        ui.add_sized(
                                            size,
                                            egui::Label::new(egui::RichText::new(name).strong())
                                                .truncate(),
                                        )
                                        .on_hover_text(name);
                                    } else if col < inputs.len() {
                                        let text = if self
                                            .analysis
                                            .input_value(display_row - 1, col)
                                            .unwrap()
                                        {
                                            "1"
                                        } else {
                                            "0"
                                        };
                                        ui.add_sized(
                                            size,
                                            egui::Label::new(egui::RichText::new(text).monospace()),
                                        )
                                        .on_hover_text(name);
                                    } else {
                                        let output = col - inputs.len();
                                        let row = display_row - 1;
                                        let cell = outputs[output].values()[row];
                                        if ui
                                            .add_sized(size, egui::Button::new(cell.text()))
                                            .on_hover_text(name)
                                            .clicked()
                                        {
                                            edit = Some((output, row, cell.next()));
                                        }
                                    }
                                }
                            });
                        }
                    });
                }
            });
        if let Some((output, row, cell)) = edit {
            let result = self.analysis.set_cell(output, row, cell);
            self.result(result);
        }
    }
    fn output_selector(&mut self, ui: &mut Ui) -> bool {
        if self.analysis.outputs().is_empty() {
            ui.weak(tr("Add at least one output before building a circuit."));
            return false;
        }
        let previous = self.output;
        ui.horizontal(|ui| {
            ui.label(tr("Output"));
            ui.add_enabled_ui(!self.pending(), |ui| {
                egui::ComboBox::from_id_salt("generator-output")
                    .selected_text(self.analysis.outputs()[self.output].name())
                    .show_ui(ui, |ui| {
                        for (index, output) in self.analysis.outputs().iter().enumerate() {
                            ui.selectable_value(&mut self.output, index, output.name());
                        }
                    });
            });
        });
        if self.output != previous {
            self.refresh();
        }
        true
    }
    fn expression(&mut self, ui: &mut Ui) {
        if !self.output_selector(ui) {
            return;
        }
        ui.label(tf!("Applied: {}", self.applied));
        self.simplify_controls(ui);
        ui.add_enabled(
            !self.computing,
            egui::TextEdit::multiline(&mut self.draft)
                .id_salt("generator-expression")
                .code_editor()
                .char_limit(MAX_EXPRESSION_BYTES)
                .desired_rows(3)
                .desired_width(f32::INFINITY),
        );
        ui.weak(tr(
            "NOT: ~A, !A, A' · AND: A & B, A B · XOR: A ^ B · OR: A | B, A + B",
        ));
        ui.weak(tr(
            "Precedence: NOT > AND > XOR > OR. Use parentheses to group; constants are 0 and 1.",
        ));
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!self.computing, egui::Button::new(tr("Clear")))
                .clicked()
            {
                self.draft.clear();
                self.error = None;
            }
            if ui
                .add_enabled(self.pending(), egui::Button::new(tr("Revert")))
                .clicked()
            {
                self.refresh();
            }
            if ui
                .add_enabled(
                    self.pending() && !self.computing,
                    egui::Button::new(tr("Apply")),
                )
                .clicked()
            {
                let result = self.analysis.apply_expression(self.output, &self.draft);
                self.result(result);
            }
        });
    }
    fn simplify_controls(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_enabled_ui(!self.computing, |ui| {
                    if ui.button(tr("Simplify")).clicked() {
                        self.request_simplify();
                    }
                    egui::ComboBox::from_id_salt("generator-form")
                        .width(150.0)
                        .selected_text(tr(match self.form {
                            Form::SumOfProducts => "Sum of products",
                            Form::ProductOfSums => "Product of sums",
                        }))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.form,
                                Form::SumOfProducts,
                                tr("Sum of products"),
                            );
                            ui.selectable_value(
                                &mut self.form,
                                Form::ProductOfSums,
                                tr("Product of sums"),
                            );
                        });
                    ui.label(tr("Format"));
                });
            });
        });
    }
}
impl Workspace {
    pub(crate) fn open_generator(&mut self) {
        self.finish_edit();
        if !self.preferences.truth_table {
            self.generator.hide_truth_table();
        }
        if self.project().named(&self.generator.name).is_some() {
            let mut i = 2;
            while self.project().named(&format!("generated{i}")).is_some() {
                i += 1;
            }
            self.generator.name = format!("generated{i}");
        }
        self.generator.open = true;
    }
}
impl Editor {
    fn install_generated(&mut self, name: String, circuit: Circuit) -> Result<(), Error> {
        let before = self.snapshot();
        let mut project = before.project.clone();
        let id = project.add(name).map_err(|message| Error {
            message: "Could not create circuit:",
            detail: tr(&message).to_owned(),
        })?;
        project.circuit_mut(id).unwrap().circuit = circuit;
        self.commit_generated(before, project, id)
    }
    fn install_rebuilt(&mut self, target: RebuildTarget, circuit: Circuit) -> Result<(), Error> {
        let before = self.snapshot();
        let mut project = before.project.clone();
        let definition = project.circuit_mut(target.id()).ok_or_else(|| Error {
            message: "The circuit changed during analysis. Please analyze it again.",
            detail: String::new(),
        })?;
        definition.circuit = target.rebuild(definition, circuit)?;
        self.commit_generated(before, project, target.id())
    }
    fn commit_generated(
        &mut self,
        before: crate::editor::Snapshot,
        mut project: logisim_core::Project,
        id: logisim_core::Id,
    ) -> Result<(), Error> {
        if project
            .circuits
            .iter()
            .map(|d| d.circuit.components.len() + d.circuit.wires.len())
            .sum::<usize>()
            > logisim_core::MAX_PROJECT_ITEMS
        {
            return Err(Error {
                message: "The generated circuit would exceed the project item limit.",
                detail: String::new(),
            });
        }
        project.refresh_interfaces(false);
        project.validate().map_err(|message| Error {
            message: "Could not create circuit:",
            detail: tr(&message).to_owned(),
        })?;
        self.session.replace_project(project);
        if self.session.context.active != id {
            self.switch_circuit(id);
        } else {
            self.session.context.appearance_mode = false;
            self.session.selection.clear();
            self.set_tool(crate::editor::Tool::Select);
            self.simulation.view = Default::default();
            self.simulation.plugin_arguments.clear();
        }
        self.record(before);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
