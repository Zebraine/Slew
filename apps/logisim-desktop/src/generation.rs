//! Expression and circuit generation requests bound to a document snapshot.
use crate::background::LatestJob;
use crate::workspace::{Workspace, WorkspaceExt};
use logisim_core::{Id, Project, generation::Error};
use logisim_editor::generation::{Reply, Request as Task};
use std::sync::Arc;

#[derive(Clone)]
struct Request {
    task: Task,
    root: Id,
    project: Arc<Project>,
}
#[derive(Default)]
pub(crate) struct Service {
    jobs: LatestJob<Request, Result<Reply, Error>>,
}
impl Service {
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
        if let Some(task) = incoming {
            self.jobs.submit(Request {
                task,
                root: workspace.active_circuit(),
                project: Arc::new(workspace.project().clone()),
            });
        }
        if let Some((r, result)) = self.jobs.poll(|r| pending(r.task.serial)) {
            let result = result.unwrap_or_else(|_| Err(error("Computation worker stopped.")));
            let current =
                workspace.active_circuit() == r.root && workspace.project() == r.project.as_ref();
            return Some((
                r.task.serial,
                if current {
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
                "logisim-generation",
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
