//! Circuit management and navigation share the editor history.
pub mod options;
use crate::{
    Editor,
    editor::{ProjectObserver, Tool},
    i18n::tr,
};
use slew_core::{
    Circuit, Id, Kind, Project,
    generation::{Error, RebuildTarget},
};
#[derive(Clone, Copy)]
pub enum CircuitCommand {
    Add,
    Rename,
    Remove,
    Up,
    Down,
}
impl CircuitCommand {
    pub fn enabled(self, project: &Project, active: Id) -> bool {
        if project.circuit(active).is_some_and(|d| d.is_read_only()) {
            return false;
        }
        match self {
            Self::Up => project.circuits.first().is_some_and(|c| c.id != active),
            Self::Down => project.circuits.last().is_some_and(|c| c.id != active),
            Self::Remove => project.can_remove(active),
            Self::Add | Self::Rename => true,
        }
    }
}
impl<O: ProjectObserver> Editor<O> {
    pub fn sync_project(&mut self) {
        self.session.synchronize();
        if let Kind::Subcircuit(id) = self.template.kind
            && let Some(definition) = self.session.project.circuit(id)
        {
            self.template.interface = definition.interface();
        }
    }
    pub fn context_label(&self) -> String {
        self.session.context_label()
    }
    fn prepare_navigation(&mut self) {
        self.session.context.appearance_mode = false;
        self.cancel_gesture();
        self.commit_properties();
        self.sync_project();
    }
    fn finish_navigation(&mut self) {
        self.set_tool(Tool::Select);
        self.simulation.view = crate::SimulationView {
            tick_hz: self.simulation.view.tick_hz,
            ..Default::default()
        };
        self.simulation.plugin_arguments.clear();
    }
    pub fn switch_circuit(&mut self, id: Id) {
        self.prepare_navigation();
        if self.session.switch_circuit(id) {
            self.finish_navigation();
        }
    }
    pub fn enter_instance(&mut self, id: Id) {
        self.prepare_navigation();
        if self.session.enter_instance(id) {
            self.finish_navigation();
        }
    }
    pub fn leave_instance(&mut self) {
        self.prepare_navigation();
        if self.session.leave_instance() {
            self.finish_navigation();
        }
    }
    pub fn edit_project(&mut self, command: CircuitCommand, name: String) -> Result<(), String> {
        self.edit_project_at(self.session.context.active, command, name)
    }
    /// Project tree commands may refer to a definition outside the current instance.
    pub fn edit_project_at(
        &mut self,
        target: Id,
        command: CircuitCommand,
        name: String,
    ) -> Result<(), String> {
        if self
            .session
            .project
            .circuit(target)
            .is_some_and(|d| d.is_read_only())
        {
            return Err(crate::libraries::READ_ONLY.into());
        }
        if self.session.project.circuit(target).is_none() {
            return Err("Missing circuit".into());
        }
        self.cancel_gesture();
        self.commit_properties();
        self.sync_project();
        let before = self.snapshot();
        match command {
            CircuitCommand::Add => {
                let id = self.session.project.add(name)?;
                self.switch_circuit(id);
            }
            CircuitCommand::Rename => self.session.project.rename(target, name)?,
            CircuitCommand::Remove => {
                self.session.project.remove(target)?;
                if self.tool == Tool::Place(Kind::Subcircuit(target)) {
                    self.set_tool(Tool::Select)
                }
                if self.session.context.root == target || self.session.context.active == target {
                    let id = self.session.project.main;
                    self.session.context.active = id;
                    self.session.context.root = id;
                    self.session.context.path.clear();
                    self.session.selection.clear();
                }
            }
            CircuitCommand::Up | CircuitCommand::Down => {
                let index = self
                    .session
                    .project
                    .circuits
                    .iter()
                    .position(|c| c.id == target)
                    .unwrap();
                let other = if matches!(command, CircuitCommand::Up) {
                    index.checked_sub(1)
                } else {
                    Some(index + 1).filter(|i| *i < self.session.project.circuits.len())
                };
                if let Some(other) = other {
                    self.session.project.circuits.swap(index, other);
                }
            }
        }
        self.session.reload();
        self.record(before);
        Ok(())
    }
}
impl<O: ProjectObserver> Editor<O> {
    pub fn install_generated(&mut self, name: String, circuit: Circuit) -> Result<(), Error> {
        if self.is_read_only() {
            return Err(Error {
                message: crate::libraries::READ_ONLY,
                detail: String::new(),
            });
        }
        let before = self.snapshot();
        let mut project = before.project.clone();
        let id = project.add(name).map_err(|message| Error {
            message: "Could not create circuit:",
            detail: tr(&message).to_owned(),
        })?;
        project.circuit_mut(id).unwrap().circuit = circuit;
        self.commit_generated(before, project, id)
    }
    pub fn install_rebuilt(
        &mut self,
        target: RebuildTarget,
        circuit: Circuit,
    ) -> Result<(), Error> {
        if self
            .session
            .project
            .circuit(target.id())
            .is_some_and(|d| d.is_read_only())
        {
            return Err(Error {
                message: crate::libraries::READ_ONLY,
                detail: String::new(),
            });
        }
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
        mut project: slew_core::Project,
        id: slew_core::Id,
    ) -> Result<(), Error> {
        if project
            .circuits
            .iter()
            .map(|d| d.circuit.components.len() + d.circuit.wires.len())
            .sum::<usize>()
            > slew_core::MAX_PROJECT_ITEMS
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
            self.finish_navigation();
        }
        self.record(before);
        Ok(())
    }
}

pub struct NameDialog {
    pub rename: bool,
    pub focus: bool,
    pub name: String,
    pub error: String,
}

impl NameDialog {
    pub fn new(rename: bool, current: &str) -> Self {
        Self {
            rename,
            focus: true,
            name: if rename {
                current.into()
            } else {
                String::new()
            },
            error: String::new(),
        }
    }
    pub fn apply(&mut self, editor: &mut Editor<impl ProjectObserver>) -> bool {
        let command = if self.rename {
            CircuitCommand::Rename
        } else {
            CircuitCommand::Add
        };
        match editor.edit_project(command, self.name.trim().into()) {
            Ok(()) => true,
            Err(e) => {
                self.error = e;
                false
            }
        }
    }
}

#[cfg(test)]
mod tests;
