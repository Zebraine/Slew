use crate::{RecoveryView, SnapshotState, Workspace, i18n::tr, tf};
use logisim_editor::settings::recovery::{RecoveryTarget, utc_time};

impl RecoveryTarget<Workspace> for egui::Ui {
    fn show_recovery(&mut self, view: &RecoveryView) {
        match &view.state {
            SnapshotState::Empty => {
                self.label(tr("No recovery snapshot"));
            }
            SnapshotState::Available { source, saved_at } => {
                self.label(source.as_deref().unwrap_or_else(|| tr("Untitled")));
                self.weak(tf!("Saved at {}", utc_time(*saved_at)));
            }
            SnapshotState::Damaged => {
                self.label(tr("Damaged recovery snapshot"));
            }
            SnapshotState::Unavailable { .. } => {
                self.label(tr("Recovery storage unavailable"));
            }
        }
        if let Some(e) = &view.error {
            self.colored_label(self.visuals().error_fg_color, tr(e));
            if let Some(path) = &view.directory {
                self.weak(path);
            }
        }
    }
}
