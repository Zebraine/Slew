//! Desktop transactions on the same model owned by both GPUI canvases.
use logisim_core::{Id, LibraryImport, MemoryContents, Project, plugin::PluginSource};
use logisim_editor::{
    Language, PluginImportTarget, Settings, SimulationMode, SimulationView,
    libraries::LibraryGroup, project::options::ProjectOptions,
};
pub(crate) use logisim_ui::CanvasModel as Workspace;

pub(crate) trait WorkspaceExt {
    fn project(&self) -> &Project;
    fn document_revision(&self) -> u64;
    fn active_circuit(&self) -> Id;
    fn circuit_name(&self) -> &str;
    fn simulation_root(&self) -> Id;
    fn simulation_path(&self) -> &[Id];
    fn simulation_mut(&mut self) -> &mut SimulationView;
    fn preferences(&self) -> Settings;
    fn recent(&self) -> &[String];
    fn language(&self) -> Language;
    fn simulation_mode(&self) -> SimulationMode;
    fn options(&self) -> ProjectOptions<'_>;
    fn needs_plugin_resolution(&self) -> bool {
        self.options().needs_plugin_resolution()
    }
    fn set_plugin_sources(&mut self, sources: Vec<PluginSource>);
    fn apply_library_import(&mut self, import: LibraryImport);
    fn plugin_import_target(&self, id: Id, import: usize) -> Option<PluginImportTarget>;
    fn complete_plugin_import(
        &mut self,
        target: &PluginImportTarget,
        contents: &MemoryContents,
    ) -> bool;
    #[cfg(test)]
    fn plugin_dependencies(&self) -> impl Iterator<Item = (&PluginSource, bool)> {
        self.options().plugin_dependencies()
    }
    #[cfg(test)]
    fn circuit(&self) -> &logisim_core::Circuit;
    #[cfg(test)]
    fn replace_circuit(&mut self, circuit: logisim_core::Circuit);
}
impl WorkspaceExt for Workspace {
    fn project(&self) -> &Project {
        &self.editor.session.project
    }
    fn document_revision(&self) -> u64 {
        self.editor.session.revision()
    }
    fn active_circuit(&self) -> Id {
        self.editor.session.context.active
    }
    fn circuit_name(&self) -> &str {
        &self.project().circuit(self.active_circuit()).unwrap().name
    }
    fn simulation_root(&self) -> Id {
        self.editor.session.context.root
    }
    fn simulation_path(&self) -> &[Id] {
        &self.editor.session.context.path
    }
    fn simulation_mut(&mut self) -> &mut SimulationView {
        &mut self.editor.simulation.view
    }
    fn preferences(&self) -> Settings {
        self.settings
    }
    fn recent(&self) -> &[String] {
        &self.recent
    }
    fn language(&self) -> Language {
        self.settings.language
    }
    fn simulation_mode(&self) -> SimulationMode {
        self.settings.simulation_mode
    }
    fn options(&self) -> ProjectOptions<'_> {
        ProjectOptions {
            project: self.project(),
            libraries: &self.groups,
            plugins: &self.libraries,
            fallback_sources: &self.host.fallback_sources,
        }
    }
    fn set_plugin_sources(&mut self, sources: Vec<PluginSource>) {
        self.commands().finish_edit();
        if self.project().plugin_sources != sources {
            let before = self.editor.snapshot();
            self.editor.session.project.plugin_sources = sources;
            self.editor.record(before);
        }
    }
    fn apply_library_import(&mut self, import: LibraryImport) {
        self.commands().finish_edit();
        let before = self.editor.snapshot();
        self.groups
            .push(LibraryGroup::install(&mut self.editor.session, import));
        self.editor.record(before);
    }
    fn plugin_import_target(&self, id: Id, import: usize) -> Option<PluginImportTarget> {
        PluginImportTarget::capture(
            &self.editor.session,
            &self.editor.simulation.view,
            &self.libraries,
            id,
            import,
        )
    }
    fn complete_plugin_import(
        &mut self,
        target: &PluginImportTarget,
        contents: &MemoryContents,
    ) -> bool {
        let Some(action) = target.complete(
            &self.editor.session,
            &self.editor.simulation.view,
            &self.libraries,
            contents,
        ) else {
            return false;
        };
        self.editor.simulation.actions.push(action);
        true
    }
    #[cfg(test)]
    fn circuit(&self) -> &logisim_core::Circuit {
        &self.editor.session.circuit
    }
    #[cfg(test)]
    fn replace_circuit(&mut self, circuit: logisim_core::Circuit) {
        self.replace_project(Project::single("main", circuit));
    }
}
