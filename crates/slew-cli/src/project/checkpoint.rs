//! Document checkpoints span edits. Runtime checkpoints belong to one root.
//! Both are session-local. A fork transfers only
//! immutable compilation, saved ABI bytes and document metadata.
use super::*;
use crate::memory::{Category, MemoryLease};
use crate::{Service, simulation::Saved, simulation_not_open, unknown_session};
use std::collections::HashMap;

const MAX_COUNT: usize = 32;
const MAX_BYTES: usize = 64 * 1024 * 1024;

fn validate_label(label: Option<&str>) -> Result<()> {
    if label.is_some_and(|s| s.chars().count() > 128) {
        return Err(Error::invalid("Checkpoint label exceeds 128 characters."));
    }
    Ok(())
}

fn admit(count: usize, used: usize, bytes: usize) -> Result<()> {
    if count >= MAX_COUNT || bytes > MAX_BYTES - used {
        let mut error = Error::new("resource_limit", "Session checkpoint budget exceeded.");
        error.details = json!({"checkpoints":count,"max_checkpoints":MAX_COUNT,
            "bytes":used,"requested_bytes":bytes,"max_bytes":MAX_BYTES});
        return Err(error);
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct DocumentCheckpoints {
    entries: Vec<DocumentCheckpoint>,
    bytes: usize,
}

struct DocumentCheckpoint {
    id: String,
    project: Arc<Project>,
    source: Arc<MemoryLease>,
    saved_revision: u64,
    dirty: bool,
    baseline: Option<String>,
    warnings: Vec<String>,
    partial: bool,
    label: Option<String>,
    lease: MemoryLease,
}

impl DocumentCheckpoint {
    fn identity(&self) -> Value {
        json!({"checkpoint_id":self.id,"saved_revision":self.saved_revision,
            "main":self.project.main,"circuits":self.project.circuits.len()})
    }

    fn description(&self) -> Value {
        let mut entry = self.identity();
        entry["bytes"] = self.lease.bytes().into();
        if let Some(label) = &self.label {
            entry["label"] = json!(label);
        }
        entry
    }

    fn dirty_against(&self, session: &Session) -> Result<bool> {
        let Some(hash) = &session.sha256 else {
            return Ok(true);
        };
        // An unedited import may not round-trip byte for byte. Otherwise
        // compare the bytes a save would publish against today's binding.
        if !self.dirty && self.baseline == session.sha256 {
            return Ok(false);
        }
        Ok(digest::sha256(&saveable(&self.project, &session.path)?) != *hash)
    }
}

impl Session {
    pub(crate) fn project_checkpoint(
        &mut self,
        session: &str,
        label: Option<String>,
    ) -> Result<Value> {
        validate_label(label.as_deref())?;
        // Reuse the decoded source estimate, including sparse images and IDs.
        // Charge the full size per handle even when the Arc is shared.
        let bytes = self.source.bytes()
            + size_of::<DocumentCheckpoint>()
            + self
                .warnings
                .iter()
                .map(|s| size_of::<String>() + s.len())
                .sum::<usize>()
            + label.as_ref().map_or(0, String::len)
            + self.sha256.as_ref().map_or(0, String::len);
        let store = &mut self.document_checkpoints;
        admit(store.entries.len(), store.bytes, bytes)?;
        let lease = self
            .source
            .governor
            .try_reserve(bytes, Category::Checkpoints)?;
        let entry = DocumentCheckpoint {
            id: format!("doc-ckpt-{}", store.entries.len() + 1),
            project: self.project.clone(),
            source: self.source.clone(),
            saved_revision: self.revision,
            dirty: self.dirty,
            baseline: self.sha256.clone(),
            warnings: self.warnings.clone(),
            partial: self.partial,
            label,
            lease,
        };
        let mut reply = entry.description();
        store.entries.push(entry);
        store.bytes += bytes;
        reply["checkpoints"] = store.entries.len().into();
        reply["session_id"] = session.into();
        self.metadata(&mut reply);
        Ok(reply)
    }

    pub(crate) fn project_checkpoints(&self, session: &str) -> Value {
        let store = &self.document_checkpoints;
        let checkpoints: Vec<_> = store
            .entries
            .iter()
            .map(DocumentCheckpoint::description)
            .collect();
        json!({"session_id":session,"checkpoints":checkpoints,"count":store.entries.len(),
            "total_bytes":store.bytes})
    }

    pub(crate) fn project_restore(
        &mut self,
        session: &str,
        id: &str,
        guard: &Guard,
    ) -> Result<Value> {
        self.check_baseline(guard, false)?;
        let entry = self
            .document_checkpoints
            .entries
            .iter()
            .find(|e| e.id == id)
            .ok_or_else(|| {
                Error::new(
                    "invalid_checkpoint",
                    "Unknown document checkpoint in this session.",
                )
            })?;
        let next = self.next_revision()?;
        let dirty = entry.dirty_against(self)?;
        let mut reply = entry.identity();
        // The publication baseline and all issued IDs belong to the session.
        self.project = entry.project.clone();
        self.source = entry.source.clone();
        self.warnings.clone_from(&entry.warnings);
        self.partial = entry.partial;
        self.revision = next;
        self.dirty = dirty;
        self.checkpoints.clear();
        self.simulation = None;
        reply["session_id"] = session.into();
        reply["restored"] = true.into();
        self.metadata(&mut reply);
        Ok(reply)
    }
}

#[derive(Default)]
pub(super) struct Checkpoints {
    next: u64,
    bytes: usize,
    entries: HashMap<String, (Saved, crate::memory::MemoryLease)>,
}

impl Checkpoints {
    pub(super) fn clear(&mut self) {
        // Never recycle a stale handle when reopening another root.
        self.entries.clear();
        self.bytes = 0;
    }

    fn get(&self, id: &str) -> Result<&Saved> {
        self.entries
            .get(id)
            .map(|(s, _)| s)
            .ok_or_else(|| Error::new("invalid_checkpoint", "Unknown checkpoint in this session."))
    }

    fn admit(&self, bytes: usize) -> Result<()> {
        admit(self.entries.len(), self.bytes, bytes)
    }
}

impl Session {
    pub(crate) fn saved(&self, id: &str) -> Result<Saved> {
        self.checkpoints.get(id).cloned()
    }

    pub(crate) fn clear_checkpoints(&mut self) {
        self.checkpoints.clear();
    }

    pub(crate) fn checkpoint(
        &mut self,
        session: &str,
        label: Option<String>,
        report: bool,
    ) -> Result<Value> {
        validate_label(label.as_deref())?;
        let runtime = self.simulation.as_mut().ok_or_else(simulation_not_open)?;
        let store = &mut self.checkpoints;
        store.admit(0)?;
        let saved = runtime.checkpoint()?;
        let bytes = saved.bytes();
        store.admit(bytes)?;
        let lease = self
            .source
            .governor
            .try_reserve(bytes, crate::memory::Category::Checkpoints)?;
        store.next += 1;
        let id = format!("ckpt-{}", store.next);
        store.entries.insert(id.clone(), (saved, lease));
        store.bytes += bytes;
        let mut result = runtime.metadata(&self.project, session, report);
        result["checkpoint_id"] = id.into();
        result["bytes"] = bytes.into();
        result["checkpoints"] = store.entries.len().into();
        if let Some(label) = label {
            result["label"] = label.into();
        }
        Ok(result)
    }

    pub(crate) fn restore(
        &mut self,
        session: &str,
        checkpoint: &str,
        report: bool,
    ) -> Result<Value> {
        let saved = self.checkpoints.get(checkpoint)?;
        let runtime = self.simulation.as_mut().ok_or_else(simulation_not_open)?;
        runtime.restore(saved)?;
        let mut result = runtime.metadata(&self.project, session, report);
        result["checkpoint_id"] = checkpoint.into();
        result["restored"] = true.into();
        Ok(result)
    }
}

pub(crate) struct ForkSeed {
    parent: String,
    checkpoint: Option<String>,
    saved: Saved,
    project: Arc<Project>,
    source: Arc<crate::memory::MemoryLease>,
    path: PathBuf,
    revision: u64,
    dirty: bool,
    sha256: Option<String>,
    id_seed: Option<String>,
    seed_direction_case: crate::SeedDirectionCase,
    warnings: Vec<String>,
    partial: bool,
    issued: ids::Issued,
}

impl Service {
    pub(crate) fn fork_seed(
        &mut self,
        session: &str,
        checkpoint: Option<String>,
    ) -> Result<ForkSeed> {
        let doc = self.sessions.get_mut(session).ok_or_else(unknown_session)?;
        let runtime = doc.simulation.as_mut().ok_or_else(simulation_not_open)?;
        let saved = match &checkpoint {
            Some(id) => doc.checkpoints.get(id)?.clone(),
            None => runtime.checkpoint()?,
        };
        Ok(ForkSeed {
            parent: session.into(),
            checkpoint,
            saved,
            project: doc.project.clone(),
            source: doc.source.clone(),
            path: doc.path.clone(),
            revision: doc.revision,
            dirty: doc.dirty,
            sha256: doc.sha256.clone(),
            id_seed: doc.id_seed.clone(),
            seed_direction_case: doc.seed_direction_case,
            warnings: doc.warnings.clone(),
            partial: doc.partial,
            issued: doc.issued.clone(),
        })
    }

    pub(crate) fn open_fork(&mut self, id: String, seed: ForkSeed) -> Result<Value> {
        let runtime = seed.saved.fork(crate::memory::Category::Runtimes)?;
        let mut result = runtime.metadata(&seed.project, &id, true);
        result["parent_session_id"] = seed.parent.into();
        if let Some(checkpoint) = seed.checkpoint {
            result["checkpoint_id"] = checkpoint.into();
        }
        result["path"] = json!(seed.path);
        let fork = Session {
            project: seed.project,
            source: seed.source,
            path: seed.path,
            revision: seed.revision,
            dirty: seed.dirty,
            sha256: seed.sha256,
            id_seed: seed.id_seed,
            seed_direction_case: seed.seed_direction_case,
            warnings: seed.warnings,
            partial: seed.partial,
            issued: seed.issued,
            wasm_cache: self.wasm_cache.clone(),
            checkpoints: Checkpoints::default(),
            document_checkpoints: DocumentCheckpoints::default(),
            simulation: Some(runtime),
        };
        fork.metadata(&mut result);
        self.sessions.insert(id, fork);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn byte_budget_rejects_only_the_excess() {
        let mut store = Checkpoints {
            bytes: MAX_BYTES - 10,
            ..Checkpoints::default()
        };
        store.admit(10).unwrap();
        let error = store.admit(11).unwrap_err();
        assert_eq!(error.code, "resource_limit");
        assert_eq!(error.details["requested_bytes"], 11);
        store.clear();
        store.admit(MAX_BYTES).unwrap();
    }
}
