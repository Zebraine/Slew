use crate::Workspace;
use logisim_core::{Id, MemoryContents};
pub use logisim_editor::PluginImportTarget;

impl Workspace {
    pub fn plugin_import_target(&self, component: Id, index: usize) -> Option<PluginImportTarget> {
        PluginImportTarget::capture(
            &self.editor.session,
            &self.editor.simulation.view,
            &self.plugins,
            component,
            index,
        )
    }

    pub fn complete_plugin_import(
        &mut self,
        target: &PluginImportTarget,
        contents: &MemoryContents,
    ) -> bool {
        let Some(action) = target.complete(
            &self.editor.session,
            &self.editor.simulation.view,
            &self.plugins,
            contents,
        ) else {
            return false;
        };
        self.editor.simulation.actions.push(action);
        true
    }
}
