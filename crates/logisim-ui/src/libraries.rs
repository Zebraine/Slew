use crate::Workspace;
use logisim_core::LibraryImport;
pub(crate) use logisim_editor::libraries::LibraryGroup;

impl Workspace {
    /// Commit an import prepared from `project()` while file editing is modal.
    /// The host checks file-format limits before handing the result to the editor.
    pub fn apply_library_import(&mut self, import: LibraryImport) {
        self.finish_edit();
        let before = self.editor.snapshot();
        let group = LibraryGroup::install(&mut self.editor.session, import);
        self.editor.record(before);
        self.libraries.push(group);
    }
}

#[cfg(test)]
mod tests;
