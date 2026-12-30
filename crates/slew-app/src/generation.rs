//! Expression and circuit generation requests bound to a document snapshot.
use crate::background::LatestJob;
use crate::workspace::{Workspace, WorkspaceExt};
use slew_core::{Id, Project, generation::Error};
use slew_editor::generation::{Reply, Request as Task};
use std::sync::Arc;

#[derive(Clone)]
pub struct Request {
    pub task: Task,
    root: Id,
    project: Arc<Project>,
}
impl Request {
    pub fn new(workspace: &Workspace, task: Task) -> Self {
        Self {
            task,
            root: workspace.active_circuit(),
            project: Arc::new(workspace.project().clone()),
        }
    }
    pub fn validate(
        &self,
        workspace: &Workspace,
        result: Result<Reply, Error>,
    ) -> Result<Reply, Error> {
        if workspace.active_circuit() == self.root && workspace.project() == self.project.as_ref() {
            result
        } else {
            Err(crate::dialogs::generation::changed())
        }
    }
}
#[derive(Default)]
pub(crate) struct Service {
    jobs: LatestJob<Request, Result<Reply, Error>>,
}
impl Service {
    pub fn running(&self) -> bool {
        self.jobs.running()
    }
    pub fn queue(&mut self, incoming: Option<Request>) {
        if let Some(request) = incoming {
            self.jobs.submit(request);
        }
    }
    pub fn active(&self) -> bool {
        !self.jobs.is_idle()
    }
    pub fn update(
        &mut self,
        workspace: &Workspace,
        incoming: Option<Task>,
        pending: impl Fn(u64) -> bool,
        wake: impl FnOnce() + Send + 'static,
    ) -> Option<(u64, Result<Reply, Error>)> {
        self.queue(incoming.map(|task| Request::new(workspace, task)));
        if let Some((r, result)) = self.jobs.poll(|r| pending(r.task.serial)) {
            let result = result.unwrap_or_else(|_| Err(error("Computation worker stopped.")));
            return Some((r.task.serial, r.validate(workspace, result)));
        }
        self.jobs
            .start(
                "slew-generation",
                |r| pending(r.task.serial),
                |r, cancel| r.task.execute(|| cancel.is_cancelled()),
                wake,
            )
            .map(|(r, e)| {
                (
                    r.task.serial,
                    Err(Error {
                        message: "Could not start computation:",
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
