//! Circuit analysis requests and snapshot validation for an explicit target.
use crate::background::LatestJob;
use logisim_core::{
    Id, Project,
    generation::{Analysis, Error},
};
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct Request {
    serial: u64,
    root: Id,
    project: Arc<Project>,
}
#[derive(Default)]
pub(crate) struct Service {
    jobs: LatestJob<Request, Result<Analysis, Error>>,
}
impl Service {
    pub fn active(&self) -> bool {
        !self.jobs.is_idle()
    }
    pub fn update(
        &mut self,
        project: &Project,
        incoming: Option<Request>,
        pending: impl Fn(u64) -> bool,
        wake: impl FnOnce() + Send + 'static,
    ) -> Option<(u64, Result<Analysis, Error>)> {
        if let Some(request) = incoming {
            self.jobs.submit(request);
        }
        if let Some((request, result)) = self.jobs.poll(|r| pending(r.serial)) {
            let result = result.unwrap_or_else(|_| Err(error("Circuit analysis worker stopped.")));
            return Some((
                request.serial,
                if project == request.project.as_ref() {
                    result
                } else {
                    Err(error(
                        "The circuit changed during analysis. Please analyze it again.",
                    ))
                },
            ));
        }
        self.jobs
            .start(
                "logisim-analysis",
                |r| pending(r.serial),
                |r, cancel| {
                    logisim_sim::analysis::analyze_cancellable(&r.project, r.root, || {
                        cancel.is_cancelled()
                    })
                },
                wake,
            )
            .map(|(r, e)| {
                (
                    r.serial,
                    Err(Error {
                        message: "Could not start circuit analysis:",
                        detail: e.to_string(),
                    }),
                )
            })
    }
}
fn error(message: &'static str) -> Error {
    Error {
        message,
        detail: String::new(),
    }
}
#[cfg(test)]
mod tests;

impl From<logisim_ui::dialogs::AnalysisRequest> for Request {
    fn from(r: logisim_ui::dialogs::AnalysisRequest) -> Self {
        Self {
            serial: r.serial,
            root: r.root,
            project: r.project,
        }
    }
}
