//! Session-local PLA programming draft with target and dimension checks.
use crate::{
    Editor,
    editor::{DraftTarget, ProjectObserver},
};
use logisim_core::{Component, Kind, Pla};

#[derive(Default)]
pub struct PlaEditor {
    context: Option<DraftTarget>,
    original: Pla,
    draft: Pla,
}

impl PlaEditor {
    pub fn draft(&self) -> &Pla {
        &self.draft
    }
    pub fn clear(&mut self) {
        self.draft.clear();
    }
    pub fn cycle_input(&mut self, row: u8, col: u8) -> bool {
        let (inputs, terms, _) = self.draft.dimensions();
        if row >= terms || col >= inputs {
            return false;
        }
        self.draft
            .set_input(row, col, self.draft.input(row, col).next());
        true
    }
    pub fn toggle_output(&mut self, row: u8, col: u8) -> bool {
        let (_, terms, outputs) = self.draft.dimensions();
        if row >= terms || col >= outputs {
            return false;
        }
        self.draft
            .set_output(row, col, !self.draft.output(row, col));
        true
    }
    pub fn prepare(&mut self, editor: &mut Editor<impl ProjectObserver>) -> Option<Component> {
        let Some((context, component)) = editor
            .pla_target
            .and_then(|key| DraftTarget::capture(editor, key))
            .filter(|(_, c)| c.kind == Kind::PlaRom)
        else {
            self.close(editor);
            return None;
        };
        let c = component.clone();
        if let Some(previous) = &self.context {
            if *previous != context || self.original != c.pla {
                self.close(editor);
                return None;
            }
        } else {
            editor.commit_properties();
            self.original = c.pla.clone();
            self.draft = c.pla.clone();
            self.context = Some(context);
        }

        Some(c)
    }
    pub fn close(&mut self, editor: &mut Editor<impl ProjectObserver>) {
        editor.pla_target = None;
        self.context = None;
    }
    pub fn apply(&mut self, editor: &mut Editor<impl ProjectObserver>) -> bool {
        if self.context.is_none() {
            return false;
        }
        let Some(c) = self.prepare(editor) else {
            return false;
        };

        let mut changed = c;
        changed.pla = self.draft.clone();
        self.context
            .take()
            .expect("prepared target")
            .commit(editor, changed);
        self.close(editor);
        true
    }
}

#[cfg(test)]
mod tests;
