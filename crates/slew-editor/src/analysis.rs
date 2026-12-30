//! Analysis presentation and host requests; evaluation belongs to slew-sim.
use crate::generation::{Generator, Memory, Stage};
use slew_core::Project;
use slew_core::{
    Id,
    generation::{Analysis, Error},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Provenance {
    #[default]
    Draft,
    Analyzed,
    Remembered,
    Empty,
}

#[derive(Default)]
pub struct AnalysisController {
    serial: u64,
    requested: bool,
    target: Option<Id>,
    open: bool,
    error: Option<Error>,
    pub provenance: Provenance,
}
impl AnalysisController {
    pub fn open(&self) -> bool {
        self.open
    }
    pub fn cancel(&mut self) {
        self.serial = self.serial.wrapping_add(1);
        self.open = false;
        self.requested = false;
        self.target = None;
        self.error = None;
    }

    pub fn error(&self) -> Option<&Error> {
        self.error.as_ref()
    }
    /// Returns true if the result was available locally and the generator is ready to open.
    pub fn request(
        &mut self,
        project: &Project,
        id: Id,
        partial: bool,
        memory: &Memory,
        generator: &mut Generator,
    ) -> bool {
        self.cancel();
        generator.cancel_computation();
        self.open = true;
        self.target = Some(id);
        if partial {
            self.error = Some(Error {
                message: "Circuit analysis is unavailable for an import with omitted content.",
                detail: String::new(),
            });
            return false;
        }
        let Some(definition) = project.circuit(id) else {
            self.error = Some(Error {
                message: "The circuit changed during analysis. Please analyze it again.",
                detail: String::new(),
            });
            return false;
        };
        if let Some(expressions) = memory.recall(definition) {
            let ok = self.receive(project, generator, self.serial, Ok(expressions));
            if ok {
                self.provenance = Provenance::Remembered;
            }
            ok
        } else if definition.circuit.components.is_empty() && definition.circuit.wires.is_empty() {
            let ok = self.receive(project, generator, self.serial, Ok(Analysis::expressions()));
            if ok {
                self.provenance = Provenance::Empty;
            }
            ok
        } else {
            generator.stage = Stage::Analyzing;
            self.requested = true;
            false
        }
    }
    /// Take the request serial and its target circuit definition together.
    pub fn take_analysis_request(&mut self) -> Option<(u64, Id)> {
        std::mem::take(&mut self.requested).then(|| (self.serial, self.target.unwrap()))
    }
    pub fn analysis_pending(&self, serial: u64) -> bool {
        self.open && self.error.is_none() && self.serial == serial
    }
    /// Only a still-open request may replace the generator draft. Failure preserves it.
    pub fn receive(
        &mut self,
        project: &Project,
        generator: &mut Generator,
        serial: u64,
        result: Result<Analysis, Error>,
    ) -> bool {
        if !self.analysis_pending(serial) {
            return false;
        }
        generator.stage = Stage::Idle;
        let result = result.and_then(|analysis| {
            let definition = self
                .target
                .and_then(|id| project.circuit(id))
                .ok_or_else(|| Error {
                    message: "The circuit changed during analysis. Please analyze it again.",
                    detail: String::new(),
                })?;
            let target = slew_core::generation::RebuildTarget::bind(definition, &analysis)?;
            Ok((analysis, target))
        });
        match result {
            Ok((analysis, target)) => {
                self.cancel();
                generator.load_analysis(analysis);
                generator.target = Some(target);
                self.provenance = Provenance::Analyzed;
                true
            }
            Err(error) => {
                self.error = Some(error);
                false
            }
        }
    }
}

#[cfg(test)]
mod tests;
