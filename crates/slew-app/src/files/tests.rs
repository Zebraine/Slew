mod backup;
mod behavior;
mod image;
mod libraries;
mod loading;
mod plugin;
mod recovery;
mod settings;

use super::*;

use slew_sim::ProjectSimulator as Simulator;
struct Harness {
    config_dir: crate::tests::support::Temp,
    preferences: crate::preferences::Preferences,
    ws: Workspace,
    files: Files,
    sim: Simulator,
}
impl Default for Harness {
    fn default() -> Self {
        let config = crate::tests::support::Temp::new();
        let mut ws = Workspace::default();
        let preferences =
            crate::preferences::Preferences::at(Some(config.path("preferences.json")), &mut ws);
        Self {
            config_dir: config,
            preferences,
            ws,
            files: Default::default(),
            sim: Default::default(),
        }
    }
}

impl Harness {
    fn respond(&mut self, answer: Response) {
        let dialog = self.files.dialog.take().unwrap();
        self.files
            .respond(dialog, answer, &mut self.ws, &mut self.sim);
    }
}
