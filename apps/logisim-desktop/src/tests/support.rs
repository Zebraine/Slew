use std::{fs, path::PathBuf};

pub(crate) struct Temp(pub(crate) PathBuf);
impl Temp {
    pub(crate) fn new() -> Self {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "logisim-rs-test-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    pub(crate) fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
impl crate::storage::Storage {
    pub(crate) fn open_legacy_fixture(
        &mut self,
        project: &logisim_core::Project,
        path: &std::path::Path,
    ) {
        fs::write(path, logisim_file::serialize(project).unwrap()).unwrap();
        self.load(path).unwrap();
    }
}
pub(crate) mod plugins;

mod simulation;

use crate::workspace::{Workspace, WorkspaceExt};
use logisim_core::{
    Id, Project,
    generation::{Analysis, Error},
};
use logisim_editor::{analysis::AnalysisController, generation::Generator};

/// Use the same editor controllers and pending serials as the GPUI dialogs.
#[derive(Default)]
pub(crate) struct Draft {
    pub model: Workspace,
    analysis: AnalysisController,
    generator: Generator,
}
impl std::ops::Deref for Draft {
    type Target = Workspace;
    fn deref(&self) -> &Workspace {
        &self.model
    }
}
impl std::ops::DerefMut for Draft {
    fn deref_mut(&mut self) -> &mut Workspace {
        &mut self.model
    }
}
impl Draft {
    pub fn replace_project(&mut self, p: Project) {
        self.analysis.cancel();
        self.generator.cancel_computation();
        self.model.replace_project(p);
    }
    pub fn request_analysis(&mut self) {
        self.request_circuit_analysis(self.model.active_circuit())
    }
    pub fn request_circuit_analysis(&mut self, id: Id) {
        self.analysis.request(
            self.model.project(),
            id,
            false,
            &Default::default(),
            &mut self.generator,
        );
    }
    pub fn analysis_pending(&self, serial: u64) -> bool {
        self.analysis.analysis_pending(serial)
    }
    pub fn take_analysis_request(&mut self) -> Option<(u64, Id)> {
        self.analysis.take_analysis_request()
    }
    pub fn receive_analysis(&mut self, serial: u64, result: Result<Analysis, Error>) {
        if self
            .analysis
            .receive(self.model.project(), &mut self.generator, serial, result)
        {
            self.generator
                .open_for_project(self.model.project(), self.model.settings.truth_table);
        }
    }
    pub fn take_generation_request(&mut self) -> Option<logisim_editor::generation::Request> {
        self.generator.take_request()
    }
    pub fn generation_pending(&self, serial: u64) -> bool {
        self.generator.generation_pending(serial)
    }
    pub fn receive_generation(
        &mut self,
        serial: u64,
        result: Result<logisim_editor::generation::Reply, Error>,
    ) {
        assert!(
            self.generator
                .receive(serial, result, self.model.settings.truth_table)
                .is_none()
        );
    }
    pub fn error(&self) -> Option<&'static str> {
        self.analysis
            .error()
            .or(self.generator.error.as_ref())
            .map(|e| e.message)
    }
}
