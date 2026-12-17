//! Generic rendering and property/action controls for plugin-owned definitions.
mod import;
use logisim_editor::plugins::keyboard;
pub(crate) mod raster;
use crate::{SimulationAction, Workspace, i18n::tr, simulation::SimulationUi};
use egui::Ui;
pub use import::PluginImportTarget;
pub use keyboard::PluginInputTarget;
use logisim_core::plugin::api::presentation::Library;
use logisim_core::{Component, plugin::api::PropertyKind};
pub(crate) use logisim_editor::plugins::{metadata, text};

impl Workspace {
    /// Dependency edits are part of the document and participate in Undo.
    pub fn set_plugin_sources(&mut self, sources: Vec<logisim_core::plugin::PluginSource>) {
        self.finish_edit();
        if self.editor.session.project.plugin_sources != sources {
            let before = self.editor.snapshot();
            self.editor.session.project.plugin_sources = sources;
            self.editor.record(before);
        }
    }
    /// Recorded sources whose modules were validated using only the machine-local directory.
    pub fn set_fallback_plugin_sources(
        &mut self,
        sources: Vec<logisim_core::plugin::PluginSource>,
    ) {
        self.fallback_plugin_sources = sources;
    }
    pub fn set_plugin_catalogue(&mut self, manifests: Vec<Library>) {
        self.plugins = manifests;
    }
}
pub(crate) fn fields(ui: &mut Ui, c: &mut Component, manifests: &[Library]) -> bool {
    let Some(plugin) = c.plugin.as_mut() else {
        return false;
    };
    let library = manifests
        .iter()
        .find(|l| l.manifest.id == plugin.plugin && l.manifest.version == plugin.version);
    let metadata = library.map(|l| &l.presentation);
    if let Some(library) = library {
        let manifest = &library.manifest;
        ui.label(tr("Component"));
        let mut selected = plugin.tool.id.clone();
        egui::ComboBox::from_id_salt("plugin-tool")
            .selected_text(text(metadata, &plugin.tool.name))
            .show_ui(ui, |ui| {
                for tool in &manifest.tools {
                    ui.selectable_value(&mut selected, tool.id.clone(), text(metadata, &tool.name));
                }
            });
        ui.end_row();
        if selected != plugin.tool.id {
            let tool = manifest
                .tools
                .iter()
                .find(|t| t.id == selected)
                .expect("catalogue tool")
                .clone();
            plugin.properties = tool
                .properties
                .iter()
                .map(|property| {
                    let value = plugin
                        .properties
                        .get(&property.id)
                        .filter(|v| property.accepts(v))
                        .unwrap_or(&property.default)
                        .clone();
                    (property.id.clone(), value)
                })
                .collect();
            plugin.tool = tool;
        }
    }
    ui.label(tr("Plugin"));
    ui.label(format!(
        "{} {}",
        library.map_or(tr("Missing plugin"), |lib| text(
            metadata,
            &lib.manifest.name
        )),
        plugin.version
    ))
    .on_hover_text(&plugin.plugin);
    ui.end_row();
    let mut active = false;
    for property in &plugin.tool.properties {
        ui.label(text(metadata, &property.label));
        let value = plugin
            .properties
            .get_mut(&property.id)
            .expect("validated plugin property");
        ui.push_id(
            (&plugin.plugin, &plugin.tool.id, &property.id),
            |ui| match &property.kind {
                PropertyKind::Boolean => {
                    let mut b = value == "true";
                    if ui.checkbox(&mut b, "").changed() {
                        *value = b.to_string();
                    }
                }
                PropertyKind::Integer { min, max } => {
                    let mut n = value.parse::<i64>().expect("validated integer");
                    let r = ui.add(egui::DragValue::new(&mut n).range(*min..=*max));
                    if r.changed() {
                        *value = n.to_string();
                    }
                    active |= r.has_focus() || r.dragged();
                }
                PropertyKind::Choice { values } => {
                    egui::ComboBox::from_id_salt("value")
                        .selected_text(text(metadata, value.as_str()))
                        .show_ui(ui, |ui| {
                            for option in values {
                                ui.selectable_value(value, option.clone(), text(metadata, option));
                            }
                        });
                }
            },
        );
        ui.end_row();
    }
    active
}
pub(crate) fn has_runtime(sim: &SimulationUi, c: &Component, libraries: &[Library]) -> bool {
    let Some(plugin) = &c.plugin else {
        return false;
    };
    let metadata = metadata(libraries, c);
    sim.view.plugin_errors.contains_key(&c.id)
        || !plugin.tool.actions.is_empty()
        || metadata.is_some_and(|m| m.imports.iter().any(|i| i.tool == plugin.tool.id))
}
pub(crate) fn runtime(
    ui: &mut Ui,
    sim: &mut SimulationUi,
    c: &Component,
    libraries: &[Library],
    files: &mut Vec<crate::FileAction>,
) {
    let metadata = metadata(libraries, c);
    let Some(plugin) = &c.plugin else {
        return;
    };
    if let Some(error) = sim.view.plugin_errors.get(&c.id) {
        ui.colored_label(
            crate::theme::signal_text(ui.ctx(), crate::SignalTone::Error),
            error,
        );
        ui.weak(tr(
            "Load the matching plugin, or Reset after correcting the problem.",
        ));
    }
    if let Some(metadata) = metadata {
        for (index, import) in metadata
            .imports
            .iter()
            .enumerate()
            .filter(|(_, i)| i.tool == plugin.tool.id)
        {
            if ui
                .add_enabled(
                    !sim.view.plugin_errors.contains_key(&c.id),
                    egui::Button::new(text(Some(metadata), &import.label)),
                )
                .clicked()
            {
                files.push(crate::FileAction::ImportPlugin {
                    component: c.id,
                    import: index,
                });
            }
        }
    }
    let keyboard = keyboard::binding(libraries, c);
    if keyboard.is_some() {
        ui.weak(tr(
            "Poke to capture keyboard input. Escape or Tab releases it.",
        ));
    }
    for action in &plugin.tool.actions {
        if keyboard.is_some_and(|k| k.action == action.id) {
            continue;
        }
        ui.push_id(("plugin-action", c.id, &action.id), |ui| {
            let argument = sim
                .plugin_arguments
                .entry((c.id, action.id.clone()))
                .or_default();
            if let Some(label) = &action.argument {
                ui.label(text(metadata, label));
                ui.add(egui::TextEdit::singleline(argument).char_limit(1024));
            }
            if ui
                .add_enabled(
                    !sim.view.plugin_errors.contains_key(&c.id),
                    egui::Button::new(text(metadata, &action.label)),
                )
                .clicked()
            {
                sim.actions.push(SimulationAction::PluginAction {
                    id: c.id,
                    action: action.id.clone(),
                    argument: argument.clone(),
                });
            }
        });
    }
}
