//! Memory edits bind to an instance. Only ROM writes are document transactions.
use crate::{
    Editor, SimulationAction,
    editor::{DraftTarget, ProjectObserver},
};
use logisim_core::{Component, Kind, MemoryContents};

pub const PAGE_SIZE: u32 = 32;
#[derive(Clone, Copy, Debug)]
pub enum Edit {
    Word,
    Range,
    Clear,
}

/// Captures the component and instance being edited while the host opens a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryImportTarget {
    binding: DraftTarget,
    component: Component,
}
impl MemoryImportTarget {
    pub fn component(&self) -> &Component {
        &self.component
    }
    pub fn path(&self) -> &[logisim_core::Id] {
        &self.binding.path
    }
}

impl<O: ProjectObserver> Editor<O> {
    pub fn memory_import_target(&self) -> Option<MemoryImportTarget> {
        let (target, c) = DraftTarget::capture(self, self.memory_target?)?;
        if !c.kind.is_memory() || (target.placing && c.kind == Kind::Ram) {
            return None;
        }
        Some(MemoryImportTarget {
            binding: target,
            component: c.clone(),
        })
    }
    pub fn memory_import_is_current(&self, target: &MemoryImportTarget) -> bool {
        self.memory_import_target().as_ref() == Some(target)
    }
}
#[derive(Default)]
pub struct MemoryEditor {
    context: Option<DraftTarget>,
    pub address: u32,
    pub last: u32,
    pub value: String,
    page: u32,
}
impl MemoryEditor {
    pub fn prepare(
        &mut self,
        editor: &mut Editor<impl ProjectObserver>,
    ) -> Option<(Component, MemoryContents)> {
        let Some(target) = editor.memory_import_target() else {
            self.close(editor);
            return None;
        };
        let c = target.component;
        let id = c.id;
        editor.commit_properties();
        let context = target.binding;
        if self.context.as_ref() != Some(&context) {
            self.context = Some(context);
            self.address = 0;
            self.last = 0;
            self.page = 0;
            self.value = String::new();
        }
        let capacity = c.memory_capacity();
        self.address = self.address.min(capacity - 1);
        self.last = self.last.clamp(self.address, capacity - 1);
        self.page = self.page.min((capacity - 1) / PAGE_SIZE);
        let contents = if c.kind == Kind::Rom {
            c.memory.contents.clone()
        } else {
            editor
                .simulation
                .view
                .memories
                .get(&id)
                .cloned()
                .unwrap_or_default()
        };
        if self.value.is_empty() {
            self.value = format!("{:X}", contents.get(self.address));
        }

        Some((c, contents))
    }
    pub fn close(&mut self, editor: &mut Editor<impl ProjectObserver>) {
        editor.memory_target = None;
        self.context = None;
    }
    pub fn page(&self) -> u32 {
        self.page
    }
    pub fn pages(capacity: u32) -> u32 {
        capacity.div_ceil(PAGE_SIZE)
    }
    pub fn set_page(&mut self, page: u32, capacity: u32) {
        self.page = page.min(Self::pages(capacity).saturating_sub(1));
    }
    pub fn addresses(&self, capacity: u32) -> std::ops::Range<u32> {
        let start = self.page * PAGE_SIZE;
        start..start.saturating_add(PAGE_SIZE).min(capacity)
    }
    pub fn select_address(&mut self, address: u32, contents: &MemoryContents) {
        self.address = address;
        self.last = address;
        self.page = address / PAGE_SIZE;
        self.value = format!("{:X}", contents.get(address));
    }

    /// Validate against the live target, including the path of a RAM instance.
    pub fn apply(&mut self, editor: &mut Editor<impl ProjectObserver>, edit: Edit) -> bool {
        let Some(target) = editor.memory_import_target() else {
            return false;
        };
        let c = target.component;
        let id = c.id;
        if self.context.as_ref() != Some(&target.binding) {
            return false;
        }
        let capacity = c.memory_capacity();
        let (start, end, value) = match edit {
            Edit::Clear => (0, capacity, 0),
            Edit::Word | Edit::Range => {
                let Some(value) = parse_word(&self.value, c.bits) else {
                    return false;
                };
                let last = if matches!(edit, Edit::Range) {
                    self.last
                } else {
                    self.address
                };
                if last >= capacity || self.address > last {
                    return false;
                }
                (self.address, last + 1, value)
            }
        };
        if c.kind == Kind::Rom {
            let mut changed = c;
            changed.memory.contents.fill(start, end, value);
            target.binding.commit(editor, changed);
        } else {
            editor
                .simulation
                .actions
                .push(SimulationAction::FillMemory {
                    id,
                    start,
                    end,
                    value,
                });
        }

        true
    }
    /// Apply ROM document data or refresh the editor after the host has loaded RAM.
    /// RAM data belongs to the simulator and never enters document history.
    pub fn complete_memory_import(
        &mut self,
        editor: &mut Editor<impl ProjectObserver>,
        target: &MemoryImportTarget,
        mut contents: MemoryContents,
    ) -> bool {
        if !editor.memory_import_is_current(target) {
            return false;
        }
        if target.component.kind == Kind::Rom {
            contents.resize(target.component.memory.address_bits, target.component.bits);
            let mut c = target.component.clone();
            c.memory.contents = contents;
            target.binding.commit(editor, c);
        }
        self.value.clear();
        true
    }
}
pub fn parse_word(text: &str, bits: u8) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(text, 16)
        .ok()
        .filter(|v| *v <= (u32::MAX >> (32 - bits.clamp(1, 32))))
}

#[cfg(test)]
mod tests;
