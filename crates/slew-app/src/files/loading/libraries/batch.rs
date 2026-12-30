//! Confirm builds an isolated document and a store plan from the same draft.
//! Workers own all byte reads and verification. Only the matching foreground
//! reply may accept a publication and advance the editor and simulator.
use super::*;
use libraries::{StoreBatch, StoreEntry, StoreError, StorePublication};
use slew_editor::libraries::{
    LibraryBatch, Usage, ValidatedLibraries, inspect_remove_circuit_library,
    inspect_remove_plugin_source,
};
use std::collections::{BTreeMap, BTreeSet};

pub(in crate::files::loading) struct Commit {
    pub project: ValidatedLibraries,
    pub publication: Option<StorePublication>,
    pub resolution: Resolution,
    pub available: BTreeSet<String>,
}

impl Files {
    pub(super) fn validate_changes(
        &mut self,
        downloads: Downloads,
        permanent: bool,
        w: &mut Workspace,
        sim: &mut impl Host,
    ) -> Result<(), String> {
        let manager = self.manager_mut();
        if manager.stamp.revision != w.document_revision() {
            return Err("The project changed. Reopen Manage Libraries.".into());
        }
        let draft = manager.pending.clone();
        let review = manager.guard.take();
        let project = w.project().clone();
        let active = self.active_paths.clone();
        let base = plugins::base(self.storage.path.as_deref());
        let library_base = self.storage.library_base.clone();
        let resume = self.begin_manager(if permanent {
            Busy::Applying
        } else {
            Busy::Validating
        });
        self.schedule(w, sim, resume, move |mut sources, cancel| {
            sources.paths.project_dir = library_base;
            let plan = Plan {
                draft,
                sources,
                active,
                base,
            };
            plan.prepare(project, downloads, review, cancel)
                .map(Prepared::Manager)
                .map_err(|e| tr(&e).to_owned())
        });
        Ok(())
    }
}

struct Plan {
    draft: PendingChanges,
    sources: Sources,
    active: plugins::Provenance,
    base: PathBuf,
}

fn install_error(error: InstallError) -> String {
    match error {
        InstallError::Conflict(path) => {
            tf!("A different library already exists at {}.", path.display())
        }
        InstallError::Store(StoreError::Retained(path)) => tf!(
            "Could not restore the file. Recover it from {}.",
            path.display()
        ),
        InstallError::Store(e) => tr(&e.to_string()).into(),
        e => tf!("Could not install library. {}", tr(&e.to_string())),
    }
}

fn blocked(name: &str, usage: &Usage, suggestion: &str) -> String {
    let mut lines = vec![
        name.to_owned(),
        tf!("Removal blocked · Instances in use {}", usage.instances),
        tr(suggestion).into(),
    ];
    for parent in &usage.parents {
        lines.push(tf!(
            "{} · #{} · Instances {}",
            parent.name,
            parent.parent,
            parent.targets.values().map(Vec::len).sum::<usize>()
        ));
        for (tool, ids) in &parent.targets {
            lines.push(format!(
                "  {tool} · {}",
                ids.iter()
                    .map(|id| format!("#{id}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    lines.join("\n")
}

impl Plan {
    fn store_batch(
        &self,
        downloads: &Downloads,
        cancel: &Cancellation,
    ) -> Result<StoreBatch, String> {
        let mut batch = StoreBatch::default();
        batch
            .deletions
            .extend(self.draft.deletions.values().map(|(e, _)| e.clone()));
        let mut total = 0;
        let mut write = |name: &Path, bytes: std::sync::Arc<[u8]>| {
            let dir = self
                .sources
                .paths
                .user_dir
                .as_ref()
                .ok_or("User configuration directory is unavailable.")?;
            let path = dir.join(name);
            total += bytes.len();
            if total > 64 * 1024 * 1024 {
                return Err("Library size limit exceeded.".into());
            }
            if let Some(old) = batch.writes.insert(path.clone(), bytes.clone())
                && old != bytes
            {
                return Err(install_error(InstallError::Conflict(path)));
            }
            Ok::<_, String>(())
        };
        for (id, remote) in &self.draft.downloads {
            let bytes = downloads.get(id).ok_or(CHANGED)?;
            write(Path::new(&remote.entry().filename), bytes.clone())?;
        }
        for path in &self.draft.installs {
            cancel.check()?;
            let bytes = storage::read_file(path, "Expected a .lrs or .wasm library.")?;
            write(Path::new(path.file_name().ok_or(CHANGED)?), bytes.into())?;
        }
        Ok(batch)
    }

    fn circuits(&self, batch: &mut LibraryBatch, cancel: &Cancellation) -> Result<(), String> {
        let base = self
            .sources
            .paths
            .project_dir
            .as_ref()
            .unwrap_or(&self.base);
        for (key, change) in &self.draft.project {
            let Identity::Circuit(id) = key else { continue };
            cancel.check()?;
            match change {
                Change::Remove => continue,
                Change::Detach => batch.detach(id)?,
                Change::Update(expected) => {
                    let mut source = batch
                        .project()
                        .circuit_libraries
                        .iter()
                        .find(|s| &s.id == id)
                        .cloned()
                        .ok_or(CHANGED)?;
                    let hit = resolve_circuit_library(&source, &self.sources.paths)
                        .map_err(|_| OFFLINE)?;
                    if &hit.sha256 != expected {
                        return Err(CHANGED.into());
                    }
                    source.content_sha256 = hit.sha256;
                    batch.bind(source, &hit.project, true)?;
                }
                Change::Relink(path) | Change::Bind { path, .. } => {
                    let lib = inspect_circuit_library(path).map_err(|e| e.to_string())?;
                    let mut source = bind_source(lib.source, path, base);
                    if let Change::Bind { digest, .. } = change
                        && (&source.id != id || &source.content_sha256 != digest)
                    {
                        return Err(CHANGED.into());
                    }
                    if let Some(old) = batch
                        .project()
                        .circuit_libraries
                        .iter()
                        .find(|s| &s.id == id)
                    {
                        source.id.clone_from(&old.id);
                        source.name.clone_from(&old.name);
                    }
                    batch.bind(source, &lib.project, false)?;
                }
            }
        }
        for (key, change) in &self.draft.project {
            if let (Identity::Circuit(id), Change::Remove) = (key, change) {
                let impact = inspect_remove_circuit_library(batch.project(), id)?;
                if impact.usage.instances > 0 {
                    return Err(blocked(
                        &impact.name,
                        &impact.usage,
                        "Choose Detach to Local or add a replacement library.",
                    ));
                }
                batch.remove(id)?;
            }
        }
        Ok(())
    }

    fn check_plugin(
        &self,
        project: &Project,
        id: &str,
        version: &str,
        bytes: &[u8],
    ) -> Result<(), String> {
        let plugin = self.sources.loader.load(bytes)?;
        plugin.check_dependency(
            id,
            version,
            project
                .circuits
                .iter()
                .flat_map(|d| &d.circuit.components)
                .filter_map(|c| c.plugin.as_ref())
                .filter(|c| c.plugin == id && c.version == version),
        )
    }

    fn plugins(
        &self,
        batch: &mut LibraryBatch,
        store: &StoreBatch,
        cancel: &Cancellation,
    ) -> Result<BTreeMap<Identity, String>, String> {
        let mut checked = BTreeMap::new();
        for (key, change) in &self.draft.project {
            let Identity::Plugin(id, version) = key else {
                continue;
            };
            cancel.check()?;
            let matches = |s: &PluginSource| &s.plugin == id && &s.version == version;
            match change {
                Change::Remove => {
                    // Removing the last owning snapshot can also drop a purely inferred dependency.
                    if !batch.project().plugin_sources.iter().any(matches)
                        && !batch
                            .project()
                            .circuits
                            .iter()
                            .flat_map(|d| &d.circuit.components)
                            .filter_map(|c| c.plugin.as_ref())
                            .any(|c| &c.plugin == id && &c.version == version)
                    {
                        continue;
                    }
                    let impact = inspect_remove_plugin_source(batch.project(), id, version)?;
                    if impact.usage.instances > 0 {
                        return Err(blocked(
                            &format!("{id} {version}"),
                            &impact.usage,
                            "Remove the listed instances or add a replacement plugin.",
                        ));
                    }
                    batch.plugin_sources().retain(|s| !matches(s));
                }
                Change::Relink(path) | Change::Bind { path, .. } => {
                    let path = path.canonicalize().unwrap_or_else(|_| path.clone());
                    let bytes = if let Some(bytes) = store.writes.get(&path) {
                        bytes.clone()
                    } else {
                        if self.draft.deletions.contains_key(&path) {
                            return Err("This project needs the Wasm file. Remove or relink the dependency before deleting it.".into());
                        }
                        storage::read_file(&path, "Choose a regular .wasm file.")?.into()
                    };
                    let digest = libraries::sha256(&bytes);
                    if let Change::Bind {
                        digest: expected, ..
                    } = change
                        && expected != &digest
                    {
                        return Err(CHANGED.into());
                    }
                    self.check_plugin(batch.project(), id, version, &bytes)?;
                    checked.insert(key.clone(), digest);
                    let source = plugins::located(id, version, &path, &self.base);
                    if let Some(old) = batch.plugin_sources().iter_mut().find(|s| matches(s)) {
                        *old = source;
                    } else {
                        batch.plugin_sources().push(source);
                    }
                }
                _ => return Err(CHANGED.into()),
            }
        }
        Ok(checked)
    }

    fn prepare(
        self,
        project: Project,
        downloads: Downloads,
        review: Option<Guard>,
        cancel: &Cancellation,
    ) -> Result<Outcome, String> {
        let store = self.store_batch(&downloads, cancel)?;
        let managed = if store.deletions.is_empty() && store.writes.is_empty() {
            None
        } else {
            Some(
                self.sources
                    .paths
                    .managed_store(self.sources.protected.clone())
                    .ok_or("User configuration directory is unavailable.")?,
            )
        };
        let identify = |bytes: &[u8]| {
            let plugin = self.sources.loader.load(bytes).ok()?;
            let m = plugin.manifest();
            Some((m.id.clone(), m.version.clone()))
        };
        // Permanent confirmation repeats dependency inspection with the writer
        // already held. Never hold a lease while waiting for a user's answer.
        let writer = if let Some(managed) = &managed {
            if review.is_some() {
                Some(
                    managed
                        .prepare_batch(&store, identify)
                        .map_err(install_error)?,
                )
            } else {
                managed
                    .check_batch(&store, identify)
                    .map_err(install_error)?;
                None
            }
        } else {
            None
        };
        let mut batch = LibraryBatch::new(project);
        self.circuits(&mut batch, cancel)?;
        let mut checked = self.plugins(&mut batch, &store, cancel)?;
        let project = batch.validate()?;
        let candidate = project.project();
        let mut resolution =
            self.sources
                .clone()
                .resolve(candidate, self.base.clone(), vec![], cancel)?;
        let mut snapshots = false;
        let mut files = vec![];
        for (entry, id) in self.draft.deletions.values() {
            let replacement = store.writes.get(entry.path());
            files.push((entry.path().to_owned(), replacement.is_some()));
            if let (Identity::Plugin(plugin, version), Some(bytes)) = (id, replacement)
                && let Some(row) = resolution
                    .rows
                    .iter()
                    .find(|r| &r.source.plugin == plugin && &r.source.version == version)
                && !checked.contains_key(id)
            {
                self.check_plugin(candidate, plugin, version, bytes)?;
                // A store-only replacement must leave a higher-priority local
                // binding alone. Explicit switches already have a pinned digest.
                if row.found.as_deref().is_none_or(|path| path == entry.path()) {
                    checked.insert(id.clone(), libraries::sha256(bytes));
                }
            } else {
                snapshots |= self.deletion_impact(entry, id, candidate, &resolution, cancel)?;
            }
        }
        if !files.is_empty() {
            let digests = store
                .writes
                .iter()
                .map(|(path, bytes)| (path.clone(), libraries::sha256(bytes)))
                .collect();
            if let Some(Guard::Store {
                digests: reviewed,
                files: old,
                snapshots: warned,
            }) = review
            {
                if old != files || warned != snapshots || reviewed != digests {
                    return Err(CHANGED.into());
                }
            } else {
                return Ok(Outcome::Guard(
                    Guard::Store {
                        files,
                        snapshots,
                        digests,
                    },
                    downloads,
                ));
            }
        }
        cancel.check()?;
        let publication = if let Some(managed) = &managed {
            let writer = match writer {
                Some(writer) => writer,
                None => managed
                    .prepare_batch(&store, identify)
                    .map_err(install_error)?,
            };
            let publication = writer
                .publish(|| cancel.is_cancelled())
                .map_err(install_error)?;
            resolution =
                self.sources
                    .clone()
                    .resolve(candidate, self.base.clone(), vec![], cancel)?;
            Some(publication)
        } else {
            None
        };
        for row in &resolution.rows {
            let key = Identity::Plugin(row.source.plugin.clone(), row.source.version.clone());
            if let Some(expected) = checked.get(&key)
                && row.digest.as_ref() != Some(expected)
            {
                return Err(row.error.clone().unwrap_or_else(|| CHANGED.into()));
            }
        }
        let available =
            self.sources
                .available(candidate, self.sources.paths.project_dir.clone(), cancel)?;
        Ok(Outcome::Commit(Box::new(Commit {
            project,
            publication,
            resolution,
            available,
        })))
    }

    fn deletion_impact(
        &self,
        entry: &StoreEntry,
        identity: &Identity,
        project: &Project,
        resolution: &Resolution,
        cancel: &Cancellation,
    ) -> Result<bool, String> {
        let sources = &self.sources;
        let target = entry.path();
        let same = |p: &Path| p == target || p.canonicalize().is_ok_and(|p| p == target);
        let Identity::Plugin(_, _) = identity else {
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
                                .unwrap_or(&resolution.base)
                                .join(hint),
                        ))
                    || (fallback.is_absolute() && same(fallback))
                    || hint == target.file_name().unwrap()
                {
                    return Ok(true);
                }
            }
            return Ok(false);
        };

        // Resolution includes source-only rows and every inferred tool in embedded
        // snapshots and private helpers. A second copy of the same identity is
        // ambiguous even when a higher tier currently wins.
        let legacy = sources.paths.legacy_fallback_dir.clone();

        let mut blocked = std::collections::BTreeSet::new();
        for row in &resolution.rows {
            let s = &row.source;
            let key = (s.plugin.clone(), s.version.clone());
            let dependency = Identity::Plugin(key.0.clone(), key.1.clone());
            // Explicit bindings have already passed exact byte and instance checks.
            // Old hints and provenance must not veto the selected replacement.
            if matches!(
                self.draft.project.get(&dependency),
                Some(Change::Bind { .. } | Change::Relink(_))
            ) {
                continue;
            }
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
            if &dependency == identity
                || direct
                || fallback
                || ambiguous
                || row.found.as_deref().is_some_and(same)
                || self.active.get(&key).is_some_and(|p| same(p))
            {
                blocked.insert(key);
            }
        }
        if blocked.is_empty() {
            return Ok(false);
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
        Err(format!(
            "{}\n{}",
            tr(
                "This project needs the Wasm file. Remove or relink the dependency before deleting it."
            ),
            reasons.join("\n")
        ))
    }
}
