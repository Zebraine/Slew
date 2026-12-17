use super::*;
use logisim_editor::generation::{Build, Destination};

impl Workspace {
    pub fn take_generation_request(&mut self) -> Option<Request> {
        self.generator.take_request()
    }
    pub fn generation_pending(&self, serial: u64) -> bool {
        self.generator.generation_pending(serial)
    }
    pub fn receive_generation(&mut self, serial: u64, result: Result<Reply, Error>) {
        let Some(Build {
            destination,
            circuit,
            expressions,
        }) = self
            .generator
            .receive(serial, result, self.preferences.truth_table)
        else {
            return;
        };
        let result = match destination {
            Destination::New(name) => self.editor.install_generated(name, *circuit),
            Destination::Replace(target) => self.editor.install_rebuilt(target, *circuit),
        };
        match result {
            Ok(()) => {
                self.generated_expressions.remember(
                    self.editor
                        .session
                        .project
                        .circuit(self.editor.session.context.active)
                        .unwrap(),
                    expressions,
                );
                // Host replies arrive before show() captures the current
                // view; explicitly fit the newly installed geometry.
                self.appearance.reset_context();
                self.canvas.reset();
                self.fit_pending = true;
                self.generator.cancel_computation();
                self.generator.open = false;
            }
            Err(e) => self.generator.error = Some(e),
        }
    }
}
