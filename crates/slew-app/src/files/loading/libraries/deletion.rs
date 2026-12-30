//! Deletion is an external transaction. Both passes resolve the current
//! document without applying any candidate to the document or live registry.
use super::*;
use crate::dialogs::libraries::StoreImpact;
use libraries::{StoreEntry, StoreError};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

impl Files {
    pub(super) fn review_deletion(
        &mut self,
        token: RowToken,
        w: &mut Workspace,
        sim: &mut impl Host,
    ) -> Result<(), String> {
        let manager = self.manager_mut();
        let (rows, reviewed) = match &manager.page {
            Page::Browse(rows) => (rows.clone(), None),
            Page::Deletion { rows, impact, .. } if !matches!(impact, StoreImpact::Blocked(_)) => {
                (rows.clone(), Some(impact.clone()))
            }
            _ => return Err(CHANGED.into()),
        };
        let row = manager.unique(token, &rows, |r| r.token).ok_or(CHANGED)?;
        let entry = row.store_entry.clone().ok_or(CHANGED)?;
        let plugin = row.plugin.clone();
        manager.notice = None;
        let phase = if reviewed.is_some() {
            Busy::Deleting
        } else {
            Busy::Inspecting
        };
        let resume = self.begin_manager(phase);
        let gate = Arc::new(AtomicBool::new(false));
        if reviewed.is_some() {
            self.loading.delete_gate = Some(gate.clone());
        }
        let active = self.active_paths.clone();
        let project = w.project().clone();
        let base = plugins::base(self.storage.path.as_deref());
        let library_base = self.storage.library_base.clone();
        self.schedule(w, sim, resume, move |mut sources, cancel| {
            sources.paths.project_dir = library_base;
            let Some(store) = sources
                .paths
                .managed_store(std::mem::take(&mut sources.protected))
            else {
                return failure(StoreError::Protected);
            };
            let deletion = if reviewed.is_some() {
                match store.prepare(&entry) {
                    Ok(tx) => Some(tx),
                    Err(e) => return failure(e),
                }
            } else {
                if let Err(e) = store.verify(&entry) {
                    return failure(e);
                }
                None
            };
            cancel.check()?;
            let impact = inspect(&entry, plugin, &active, &project, sources, base, cancel)?;
            cancel.check()?;
            if let Some(tx) = deletion {
                if reviewed.as_ref() != Some(&impact) || matches!(impact, StoreImpact::Blocked(_)) {
                    return failure(StoreError::Changed);
                }
                if let Err(e) =
                    tx.commit(|| !cancel.is_cancelled() && !gate.swap(true, Ordering::AcqRel))
                {
                    return failure(e);
                }
                return Ok(Prepared::Manager(Outcome::StoreChanged(tf!(
                    "Deleted {} from the user store.",
                    entry.path().display()
                ))));
            }
            if let Err(e) = store.verify(&entry) {
                return failure(e);
            }
            Ok(Prepared::Manager(Outcome::Show {
                page: Page::Deletion {
                    token,
                    rows,
                    impact,
                },
                resolution: None,
                available: None,
                error: None,
            }))
        });
        Ok(())
    }
}

fn failure(error: StoreError) -> Result<Prepared, String> {
    let message = match error {
        StoreError::Busy | StoreError::Cancelled => return Err(tr(&error.to_string()).into()),
        StoreError::Retained(path) => tf!(
            "Could not restore the file. Recover it from {}.",
            path.display()
        ),
        StoreError::Io(e) => tf!(
            "Could not verify or delete the file. Review it again. {}",
            e
        ),
        _ => tr(&error.to_string()).to_owned(),
    };
    // Discard the old token and rebuild authority and availability on conflicts.
    Ok(Prepared::Manager(Outcome::StoreChanged(message)))
}

fn inspect(
    entry: &StoreEntry,
    plugin: Option<(String, String)>,
    active: &plugins::Provenance,
    project: &Project,
    sources: Sources,
    base: PathBuf,
    cancel: &Cancellation,
) -> Result<StoreImpact, String> {
    let target = entry.path();
    let same = |p: &Path| p == target || p.canonicalize().is_ok_and(|p| p == target);
    let Some(identity) = plugin else {
        for source in &project.circuit_libraries {
            cancel.check()?;
            let resolved = resolve_circuit_library(source, &sources.paths);
            let hint = Path::new(&source.path);
            let fallback = Path::new(&source.fallback);
            if resolved.is_ok_and(|hit| same(&hit.path))
                || (!source.path.is_empty()
                    && same(
                        &sources
                            .paths
                            .project_dir
                            .as_ref()
                            .unwrap_or(&base)
                            .join(hint),
                    ))
                || (fallback.is_absolute() && same(fallback))
                || hint == target.file_name().unwrap()
            {
                return Ok(StoreImpact::Circuit);
            }
        }
        return Ok(StoreImpact::Unreferenced);
    };

    // Resolution includes source-only rows and every inferred tool in embedded
    // snapshots and private helpers. A second copy of the same identity is
    // ambiguous even when a higher tier currently wins.
    let legacy = sources.paths.legacy_fallback_dir.clone();
    let resolution = sources.resolve(project, base, vec![], cancel)?;
    let mut blocked = std::collections::BTreeSet::new();
    for row in &resolution.rows {
        let s = &row.source;
        let key = (s.plugin.clone(), s.version.clone());
        let hints = [&s.path, &s.fallback].map(Path::new);
        let direct = hints
            .iter()
            .any(|hint| !hint.as_os_str().is_empty() && same(&resolution.base.join(hint)));
        let fallback = legacy.as_ref().is_some_and(|dir| {
            hints
                .iter()
                .filter_map(|h| h.file_name())
                .any(|n| same(&dir.join(n)))
        });
        let ambiguous = row.mismatch
            && hints
                .iter()
                .any(|hint| hint.file_name() == target.file_name());
        if key == identity
            || direct
            || fallback
            || ambiguous
            || row.found.as_deref().is_some_and(same)
        {
            blocked.insert(key);
        }
    }
    for (key, path) in active {
        if same(path) {
            blocked.insert(key.clone());
        }
    }
    if blocked.is_empty() {
        return Ok(StoreImpact::Unreferenced);
    }
    let mut reasons = vec![];
    for (id, version) in blocked {
        let parents = project
            .circuits
            .iter()
            .filter(|d| {
                d.circuit
                    .components
                    .iter()
                    .filter_map(|c| c.plugin.as_ref())
                    .any(|c| c.plugin == id && c.version == version)
            })
            .map(|d| d.name.as_str())
            .collect::<Vec<_>>();
        reasons.push(if parents.is_empty() {
            tf!("Project plugin source · {} {}", id, version)
        } else {
            tf!("{} {} · Used in {}", id, version, parents.join(", "))
        });
    }
    Ok(StoreImpact::Blocked(reasons.join("\n")))
}
