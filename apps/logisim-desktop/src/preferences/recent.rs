//! Host rules for the recent-project list. The UI receives changes only on file actions.
use crate::workspace::{Workspace, WorkspaceExt};
use std::path::Path;

use logisim_preferences::host::valid_recent as valid;
pub(crate) fn record(workspace: &mut Workspace, path: &Path) {
    let Some(path) = path.to_str().filter(|s| valid(s)) else {
        return;
    };
    let limit = workspace.preferences().workspace.bounded_recent_limit();
    if workspace.recent().len() <= limit && workspace.recent().first().is_some_and(|p| p == path) {
        return;
    }
    let recent = std::iter::once(path.to_owned())
        .chain(workspace.recent().iter().filter(|p| *p != path).cloned())
        .take(limit)
        .collect();
    workspace.recent = recent;
}
pub(crate) fn remove(workspace: &mut Workspace, path: &Path) {
    if let Some(index) = workspace.recent().iter().position(|p| Path::new(p) == path) {
        let mut recent = workspace.recent().to_vec();
        recent.remove(index);
        workspace.recent = recent;
    }
}
pub(super) fn truncate(workspace: &mut Workspace) {
    let limit = workspace.preferences().workspace.bounded_recent_limit();
    if workspace.recent().len() > limit {
        workspace.recent = workspace.recent()[..limit].to_vec();
    }
}
