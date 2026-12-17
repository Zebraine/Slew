//! Session palette groups for imported, editable project snapshots.
use crate::EditSession;
use logisim_core::{Id, LibraryImport};

pub struct LibraryGroup {
    pub name: String,
    pub circuits: Vec<Id>,
}

impl LibraryGroup {
    /// Install a prepared snapshot. The caller records it as one transaction.
    pub fn install(session: &mut EditSession, import: LibraryImport) -> Self {
        session.replace_project(import.project);
        Self {
            name: import.name,
            circuits: import.circuits,
        }
    }
}
