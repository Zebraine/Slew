//! Document working copy and the context restored by editing transactions.
use slew_core::{Circuit, Id, Kind, Project};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Context {
    pub active: Id,
    pub root: Id,
    pub path: Vec<Id>,
    pub appearance_mode: bool,
}

/// A checkpoint contains its active circuit only in `project`. Preview gestures
/// read that circuit through `circuit()` instead of keeping a second copy.
#[derive(Clone)]
pub struct Snapshot {
    pub(super) checkpoint: u64,
    pub project: Project,
    pub context: Context,
    pub selection: BTreeSet<Id>,
}

impl Snapshot {
    pub fn circuit(&self) -> &Circuit {
        &self.project.circuit(self.context.active).unwrap().circuit
    }
}

// Shared by caches that can outlive a document replacement, even when IDs repeat.
fn next_revision() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// A preview may change without publishing a document revision. Every
/// mutable borrow receives a fresh identity, including direct field edits.
/// Cloning through Deref copies only the circuit, never its cache identity.
#[derive(Debug)]
pub struct WorkingCircuit {
    value: Circuit,
    revision: u64,
}

impl std::ops::Deref for WorkingCircuit {
    type Target = Circuit;
    fn deref(&self) -> &Circuit {
        &self.value
    }
}

impl std::ops::DerefMut for WorkingCircuit {
    fn deref_mut(&mut self) -> &mut Circuit {
        self.revision = next_revision();
        &mut self.value
    }
}

impl PartialEq<Circuit> for WorkingCircuit {
    fn eq(&self, other: &Circuit) -> bool {
        self.value == *other
    }
}

impl PartialEq<WorkingCircuit> for Circuit {
    fn eq(&self, other: &WorkingCircuit) -> bool {
        other == self
    }
}

pub struct EditSession {
    revision: u64,
    pub(super) checkpoint: u64,
    pub project: Project,
    /// Independent working copy for gestures and grouped property edits. Publish
    /// it with `synchronize`; reload it after replacing project definitions.
    pub circuit: WorkingCircuit,
    pub context: Context,
    pub selection: BTreeSet<Id>,
}

impl Default for EditSession {
    fn default() -> Self {
        Self::new(Project::default())
    }
}

impl EditSession {
    pub fn new(project: Project) -> Self {
        let revision = next_revision();
        Self {
            revision,
            checkpoint: revision,
            circuit: WorkingCircuit {
                value: project.main_circuit().circuit.clone(),
                revision,
            },
            context: Context {
                active: project.main,
                root: project.main,
                path: vec![],
                appearance_mode: false,
            },
            project,
            selection: BTreeSet::new(),
        }
    }

    /// Identity of the published document. Navigation, simulation and
    /// unpublished drag previews leave this unchanged.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Identity of the working geometry, including unpublished previews.
    pub fn circuit_revision(&self) -> u64 {
        self.circuit.revision
    }

    /// Save-point identity follows undo and redo. Unlike the monotonic
    /// revision used by renderers and workers, it can return to a prior value.
    pub fn checkpoint(&self) -> u64 {
        self.checkpoint
    }

    pub(super) fn changed(&mut self) {
        self.revision = next_revision();
        self.checkpoint = self.revision;
    }

    pub fn snapshot(&self) -> Snapshot {
        let mut project = self.project.clone();
        let working = &mut project.circuit_mut(self.context.active).unwrap().circuit;
        let checkpoint = if *working != self.circuit {
            *working = self.circuit.clone();
            next_revision()
        } else {
            self.checkpoint
        };
        Snapshot {
            checkpoint,
            project,
            context: self.context.clone(),
            selection: self.selection.clone(),
        }
    }

    pub fn restore(&mut self, mut snapshot: Snapshot) {
        snapshot.project.preserve_allocations(&self.project);
        self.context = snapshot.context;
        self.selection = snapshot.selection;
        self.replace_project(snapshot.project);
        self.checkpoint = snapshot.checkpoint;
    }

    /// Install prepared definitions while keeping the current editing context.
    /// Refresh the working copy before it can overwrite the replacement.
    pub fn replace_project(&mut self, project: Project) {
        self.project = project;
        self.changed();
        self.reload();
    }

    pub fn reload(&mut self) {
        *self.circuit = self
            .project
            .circuit(self.context.active)
            .unwrap()
            .circuit
            .clone();
    }

    pub fn synchronize(&mut self) {
        let definition = self.project.circuit_mut(self.context.active).unwrap();
        if definition.is_read_only() {
            if definition.circuit != self.circuit {
                self.reload();
            }
            return;
        }
        if definition.circuit != self.circuit {
            definition.circuit = self.circuit.clone();
            self.project.refresh_interfaces(true);
            self.changed();
            self.reload();
        }
    }

    pub fn normalize_wires_since(&mut self, before: &Snapshot) {
        for definition in &mut self.project.circuits {
            // Editing annotations must preserve even intentionally split, collinear wires.
            let unchanged = before.project.circuit(definition.id).is_some_and(|old| {
                let functional = |c: &&slew_core::Component| !c.kind.is_annotation();
                old.circuit.wires == definition.circuit.wires
                    && old
                        .circuit
                        .components
                        .iter()
                        .filter(functional)
                        .eq(definition.circuit.components.iter().filter(functional))
            });
            if !definition.is_read_only() && !unchanged {
                let mapped = definition.circuit.normalize_wires();
                if definition.id == self.context.active {
                    self.selection = self
                        .selection
                        .iter()
                        .flat_map(|id| {
                            mapped.get(id).cloned().unwrap_or_else(|| {
                                if definition.circuit.component(*id).is_some() {
                                    BTreeSet::from([*id])
                                } else {
                                    BTreeSet::new()
                                }
                            })
                        })
                        .collect();
                }
            }
        }
        self.reload();
    }
    pub fn context_label(&self) -> String {
        self.breadcrumbs().join(" / ")
    }
    pub fn breadcrumbs(&self) -> Vec<String> {
        let mut definition = self.context.root;
        let mut names = vec![
            self.project
                .circuit(definition)
                .map(|d| d.name.clone())
                .unwrap_or_default(),
        ];
        for id in &self.context.path {
            if let Some(c) = self
                .project
                .circuit(definition)
                .and_then(|d| d.circuit.component(*id))
                && let Kind::Subcircuit(target) = c.kind
            {
                names.push(if c.label.is_empty() {
                    format!("{} #{}", c.interface.name, c.id)
                } else {
                    c.label.clone()
                });
                definition = target;
            }
        }
        names
    }
    pub fn switch_circuit(&mut self, id: Id) -> bool {
        if self.project.circuit(id).is_none() {
            return false;
        }
        self.context.active = id;
        self.context.root = id;
        self.context.path.clear();
        self.reload();
        self.selection.clear();
        true
    }
    pub fn enter_instance(&mut self, id: Id) -> bool {
        if let Some(c) = self.circuit.component(id)
            && let Kind::Subcircuit(target) = c.kind
            && self.project.circuit(target).is_some()
        {
            self.context.path.push(id);
            self.context.active = target;
            self.reload();
            self.selection.clear();
            true
        } else {
            false
        }
    }
    pub fn leave_instance(&mut self) -> bool {
        if self.context.path.pop().is_none() {
            return false;
        }
        let mut id = self.context.root;
        for instance in &self.context.path {
            if let Some(c) = self
                .project
                .circuit(id)
                .and_then(|d| d.circuit.component(*instance))
                && let Kind::Subcircuit(target) = c.kind
            {
                id = target;
            }
        }
        self.context.active = id;
        self.reload();
        self.selection.clear();
        true
    }
}

#[cfg(test)]
mod tests;
