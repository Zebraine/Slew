//! Explicit library edits use an isolated editor, then the normal CLI publication gate.
use super::{Guard, Session, ids::BatchIds, point};
use crate::{
    Error, LibraryKind, Result, io,
    libraries::{kind, tier},
    paths::Root,
    plugins,
};
use serde_json::{Value, json};
use slew_core::{
    AgentIdKind, CircuitLibrarySource, Project,
    plugin::{PluginSource, api},
};
use slew_editor::{
    Editor,
    libraries::{
        LibraryPin, LibraryStatus, LibraryUpdateError, LibraryUpdatePreview, preview_library_update,
    },
};
use slew_file::libraries::{
    LibrarySearchPaths, WasmSearch, inspect_circuit_library, resolve_circuit_library,
};
use slew_plugin::store::{ResolutionError, resolve_candidates};
use std::path::Path;

// CLI-authored relative hints must not record the machine used to build the project.
pub(super) fn portable_hint(source: &mut CircuitLibrarySource) {
    if !source.path.is_empty() && !Path::new(&source.path).is_absolute() {
        source.fallback.clear();
        #[cfg(windows)]
        {
            source.path = source.path.replace('\\', "/");
        }
    }
}

fn invalid(e: impl ToString) -> Error {
    Error::new("invalid_edit", e)
}

fn status(preview: &LibraryUpdatePreview) -> &'static str {
    match preview.status {
        LibraryStatus::Synced => "synced",
        LibraryStatus::UpdateAvailable => "update_available",
    }
}

fn pin(p: &LibraryPin) -> Value {
    json!({"source_pin_agent_id":p.source_pin_agent_id, "label":p.label, "bits":p.bits,
        "output":p.output, "offset":point(p.offset)})
}

fn preview(report: &LibraryUpdatePreview) -> Value {
    let circuits: Vec<_> = report.circuits.iter().map(|c| {
        let changes: Vec<_> = c.changed_pins.iter().map(|p|json!({"old":pin(&p.old),"new":pin(&p.new)})).collect();
        let contacts: Vec<_> = c.parent_contacts.iter().map(|p|json!({
            "parent_circuit":p.parent_circuit,"instance":p.instance,"source_pin_agent_id":p.source_pin_agent_id,
            "label":p.label,"old_world":p.old_world.map(point),"new_world":p.new_world.map(point),
            "disconnects":p.disconnects,"width_mismatch":p.width_mismatch
        })).collect();
        json!({"circuit":c.circuit, "source_circuit_agent_id":c.source_circuit_agent_id,
            "removed_upstream":c.removed_upstream, "retained_as_local":c.retained_as_local,
            "added_pins":c.added_pins.iter().map(pin).collect::<Vec<_>>(),
            "removed_pins":c.removed_pins.iter().map(pin).collect::<Vec<_>>(),
            "changed_pins":changes, "parent_contacts":contacts, "interface_compatible":c.interface_compatible})
    }).collect();
    json!({"status":status(report),"interface_compatible":report.interface_compatible,"circuits":circuits})
}

fn instances<'a>(
    project: &'a Project,
    source: &'a PluginSource,
) -> impl Iterator<Item = &'a api::Component> + Clone {
    project
        .circuits
        .iter()
        .flat_map(|d| &d.circuit.components)
        .filter_map(|c| c.plugin.as_ref())
        .filter(|p| (p.plugin.as_str(), p.version.as_str()) == (&source.plugin, &source.version))
}

/// A portable spelling can replace another spelling of the *same* module.
/// Leave distinct copies, explicit fallback policies and offline sources alone.
pub(super) fn prefer_hint(base: &Path, old: &PluginSource, new: &PluginSource) -> bool {
    let key = |s: &PluginSource| (Path::new(&s.path).is_absolute(), s.path.len());
    if !old.fallback.is_empty()
        || !new.fallback.is_empty()
        || new.path.is_empty()
        || Path::new(&new.path).is_absolute()
        || (key(new), &new.path) >= (key(old), &old.path)
    {
        return false;
    }
    matches!((base.join(&old.path).canonicalize(),base.join(&new.path).canonicalize()),(Ok(a),Ok(b)) if a==b)
}

impl Session {
    // Use only the editor's selected transitive closure. Missing sources
    // retain the normal offline/relink behavior. A present module must
    // agree with every saved tool that will share its registration.
    fn imported_plugins(
        &self,
        project: &mut Project,
        library: &str,
        upstream: &Project,
        root: Option<&Root>,
    ) -> Result<()> {
        let base = self.path.parent().unwrap();
        let selected = project
            .circuits
            .iter()
            .filter(|d| {
                d.library_origin
                    .as_ref()
                    .is_some_and(|o| o.library_id == library)
            })
            .flat_map(|d| &d.circuit.components)
            .filter_map(|c| c.plugin.as_ref())
            .map(|p| (p.plugin.clone(), p.version.clone()))
            .collect::<std::collections::BTreeSet<_>>();
        for dep in &upstream.plugin_sources {
            if !selected.contains(&(dep.plugin.clone(), dep.version.clone())) {
                continue;
            }
            let Some(index) = project
                .plugin_sources
                .iter()
                .position(|s| s.plugin == dep.plugin && s.version == dep.version)
            else {
                continue;
            };
            let existing = &project.plugin_sources[index];
            for source in std::iter::once(dep).chain((existing != dep).then_some(existing)) {
                if let Some(root) = root {
                    for hint in [&source.path, &source.fallback]
                        .into_iter()
                        .filter(|p| !p.is_empty())
                    {
                        root.check_candidate(&base.join(hint))?;
                    }
                }
                let path = base.join(&source.path);
                if !source.path.is_empty() && path.is_file() {
                    let bytes = io::read_limited(&path, slew_plugin::MAX_MODULE)?;
                    let plugin = plugins::load(&bytes, self.wasm.cache.as_deref())
                        .map_err(plugins::unavailable)?;
                    plugin
                        .check_dependency(
                            &source.plugin,
                            &source.version,
                            instances(project, source),
                        )
                        .map_err(plugins::unavailable)?;
                }
            }
            if prefer_hint(base, existing, dep) {
                project.plugin_sources[index] = dep.clone();
            }
        }
        Ok(())
    }

    fn library_editor(&self, guard: &Guard) -> Result<Editor<()>> {
        self.check_guard(guard, false)?;
        if slew_file::ProjectFormat::binding(&self.path) != slew_file::ProjectFormat::Lrs {
            return Err(Error::invalid(
                "Library edits require a native .lrs project.",
            ));
        }
        Ok(Editor::new((*self.project).clone(), Default::default()))
    }

    fn finish_library_edit(
        &mut self,
        session: &str,
        dry_run: bool,
        mut project: Project,
        mut reply: Value,
    ) -> Result<Value> {
        // Editor identities are fresh within a document. Allocate new ones against
        // this session's retired IDs too, including IDs from earlier library pulls.
        let mut ids = BatchIds::new(
            self.id_seed.as_deref().unwrap_or(session),
            &self.issued,
            self.seed_direction_case,
        );
        for def in &mut project.circuits {
            let Some(origin) = &def.library_origin else {
                continue;
            };
            let old = self.project.circuit(def.id).map(|d| &d.circuit.agent_ids);
            let tags = &mut def.circuit.agent_ids;
            let key = (
                "library",
                &origin.library_id,
                &origin.source_circuit_agent_id,
            );
            if old.is_none() {
                tags.circuit = Some(ids.allocate((key, "circuit")));
            }
            for (item, tag) in &mut tags.items {
                if old.and_then(|o| o.items.get(item)) != Some(tag) {
                    *tag = ids.allocate((key, item));
                }
            }
        }
        if reply["kind"] == "circuit" {
            let library = &reply["library"]["id"];
            let circuits: Vec<_> = project.circuits.iter().filter_map(|d| {
                let o = d.library_origin.as_ref()?;
                (library == &o.library_id).then(|| json!({
                    "id":d.id,"agent_id":AgentIdKind::Circuit.encode(d.circuit.agent_ids.circuit.unwrap()),
                    "name":d.name,"source_circuit_agent_id":o.source_circuit_agent_id,
                    "transitive":o.transitive,"interface_fingerprint":o.interface_hash
                }))
            }).collect();
            let mut ids = json!({});
            for c in &circuits {
                ids[c["source_circuit_agent_id"].as_str().unwrap()] = c["id"].clone();
            }
            reply["import_ids"] = json!({(library.as_str().unwrap()):ids});
            reply["circuits"] = circuits.into();
        }
        for def in &project.circuits {
            slew_sim::ProjectSimulator::check_hierarchy(&project, def.id).map_err(invalid)?;
        }
        let encoded = super::saveable(&project, &self.path)?.len();
        self.finish_edit(session, dry_run, project.into(), encoded, ids.fresh, reply)
    }

    pub(crate) fn add_library(
        &mut self,
        session: &str,
        path: &Path,
        circuits: &[String],
        dry_run: bool,
        guard: &Guard,
        root: Option<&Root>,
    ) -> Result<Value> {
        let mut editor = self.library_editor(guard)?;
        let path = match root {
            Some(root) => root.resolve(path)?,
            None => path.canonicalize().map_err(io::file_error)?,
        };
        let base = self.path.parent().unwrap();
        let reply = match kind(&path)? {
            LibraryKind::Plugin => {
                if !circuits.is_empty() {
                    return Err(Error::invalid(
                        "Only .lrs libraries accept a circuit selection.",
                    ));
                }
                let bytes = io::read_limited(&path, slew_plugin::MAX_MODULE)?;
                let plugin = plugins::load(&bytes, self.wasm.cache.as_deref())
                    .map_err(plugins::unavailable)?;
                let manifest = plugin.manifest();
                let source = PluginSource {
                    plugin: manifest.id.clone(),
                    version: manifest.version.clone(),
                    path: path
                        .strip_prefix(base)
                        .unwrap_or(&path)
                        .to_string_lossy()
                        .into_owned(),
                    fallback: String::new(),
                };
                plugin
                    .check_dependency(
                        &source.plugin,
                        &source.version,
                        instances(&self.project, &source),
                    )
                    .map_err(plugins::unavailable)?;
                let sources = &mut editor.session.project.plugin_sources;
                if let Some(old) = sources
                    .iter_mut()
                    .find(|s| s.plugin == source.plugin && s.version == source.version)
                {
                    *old = source.clone();
                } else {
                    sources.push(source.clone());
                }
                json!({"kind":"plugin","import_ids":{},"registered_plugins":[source],"circuits":[],"library":null})
            }
            LibraryKind::Circuit => {
                let mut lib =
                    inspect_circuit_library(&path).map_err(|e| Error::new("invalid_project", e))?;
                let selected = circuits
                    .iter()
                    .map(|key| {
                        let mut found = lib
                            .circuits
                            .iter()
                            .filter(|c| c.agent_id == *key || c.name == *key);
                        let export = found.next().ok_or_else(|| {
                            Error::new("invalid_circuit", format!("Unknown public circuit {key}."))
                        })?;
                        if found.next().is_some() {
                            return Err(Error::new(
                                "ambiguous_target",
                                "Select a unique public circuit.",
                            ));
                        }
                        Ok(export.agent_id.clone())
                    })
                    .collect::<Result<Vec<_>>>()?;
                // The inspected path is relative to the library itself. Bind it to
                // the consumer before publishing the snapshot.
                let mut hints = Project::default();
                hints.circuit_libraries.push(lib.source);
                slew_file::rebase_circuit_libraries(&mut hints, path.parent().unwrap(), base);
                let mut source = hints.circuit_libraries.pop().unwrap();
                portable_hint(&mut source);
                lib.project.plugin_sources = lib.recorded_plugin_sources;
                slew_file::rebase_portable_plugin_sources(
                    &mut lib.project,
                    path.parent().unwrap(),
                    base,
                );
                editor
                    .import_circuit_library(source.clone(), &lib.project, &selected)
                    .map_err(invalid)?;
                self.imported_plugins(&mut editor.session.project, &source.id, &lib.project, root)?;
                let registered =
                    &editor.session.project.plugin_sources[self.project.plugin_sources.len()..];
                json!({"kind":"circuit", "library":source,"registered_plugins":registered})
            }
        };
        self.finish_library_edit(session, dry_run, editor.session.project, reply)
    }

    pub(crate) fn check_library_updates(
        &self,
        session: &str,
        library_id: Option<&str>,
        paths: &LibrarySearchPaths,
    ) -> Result<Value> {
        let selected = |id: &str| library_id.is_none_or(|s| s == id);
        let mut libraries = vec![];
        for source in self
            .project
            .circuit_libraries
            .iter()
            .filter(|s| selected(&s.id))
        {
            let mut entry = json!({"kind":"circuit","id":source.id,"name":source.name,"content_sha256":source.content_sha256});
            if let Ok(hit) = resolve_circuit_library(source, paths) {
                entry["path"] = json!(hit.path);
                entry["tier"] = tier(hit.tier).into();
                entry["sha256"] = json!(hit.sha256);
                match preview_library_update(&self.project, &source.id, &hit.project, &hit.sha256) {
                    Ok(report) => {
                        entry["status"] = status(&report).into();
                        entry["preview"] = preview(&report);
                    }
                    Err(e) => {
                        entry["status"] = "mismatch".into();
                        entry["error"] = e.into();
                    }
                }
            } else {
                entry["status"] = "source_offline".into();
            }
            libraries.push(entry);
        }
        let index = std::cell::LazyCell::new(|| paths.wasm_index());
        for source in self
            .project
            .plugin_sources
            .iter()
            .filter(|s| selected(&s.plugin))
        {
            let mut entry = json!({"kind":"plugin","id":source.plugin,"version":source.version});
            let result = resolve_candidates(
                source,
                &index.wasm_candidates(source),
                instances(&self.project, source),
                |path| {
                    let bytes =
                        io::read_limited(path, slew_plugin::MAX_MODULE).map_err(|e| e.message)?;
                    plugins::load(&bytes, self.wasm.cache.as_deref())
                },
            );
            match result {
                Ok(hit) => {
                    entry["path"] = json!(hit.path);
                    entry["tier"] = tier(hit.tier).into();
                    entry["status"] = "synced".into();
                }
                Err(error) => {
                    entry["status"] = match error {
                        ResolutionError::Missing(_) => "missing",
                        ResolutionError::Mismatch(_) => "mismatch",
                    }
                    .into();
                    entry["error"] = error.to_string().into();
                }
            }
            libraries.push(entry);
        }
        if library_id.is_some() && libraries.is_empty() {
            return Err(Error::new("not_found", "Unknown project library."));
        }
        Ok(json!({"session_id":session,"revision":self.revision,"libraries":libraries}))
    }

    pub(crate) fn update_library(
        &mut self,
        session: &str,
        library_id: &str,
        allow_breaking: bool,
        dry_run: bool,
        guard: &Guard,
        search: (&LibrarySearchPaths, Option<&Root>),
    ) -> Result<Value> {
        let (paths, root) = search;
        let mut editor = self.library_editor(guard)?;
        let source = self
            .project
            .circuit_libraries
            .iter()
            .find(|s| s.id == library_id)
            .ok_or_else(|| Error::new("not_found", "Unknown circuit library."))?;
        let mut hit = resolve_circuit_library(source, paths)
            .map_err(|_| Error::new("not_found", "Circuit library source is offline."))?;
        hit.project.plugin_sources = hit.recorded_plugin_sources;
        slew_file::rebase_portable_plugin_sources(
            &mut hit.project,
            hit.path
                .canonicalize()
                .map_err(io::file_error)?
                .parent()
                .unwrap(),
            self.path.parent().unwrap(),
        );
        let report = editor
            .apply_library_update(library_id, &hit.project, &hit.sha256, allow_breaking)
            .map_err(|e| match e {
                LibraryUpdateError::Invalid(e) => invalid(e),
                LibraryUpdateError::Breaking(report) => {
                    let mut e = Error::new(
                        "breaking_library_update",
                        "This update would change an existing interface.",
                    );
                    e.details["preview"] = preview(&report);
                    e
                }
            })?;
        self.imported_plugins(&mut editor.session.project, library_id, &hit.project, root)?;
        let reply =
            json!({"library_id":library_id,"content_sha256":hit.sha256,"preview":preview(&report)});
        self.finish_library_edit(session, dry_run, editor.session.project, reply)
    }

    pub(crate) fn detach_library(
        &mut self,
        session: &str,
        circuit: &Value,
        dry_run: bool,
        guard: &Guard,
    ) -> Result<Value> {
        let mut editor = self.library_editor(guard)?;
        let id = self.circuit_id(circuit)?;
        let def = self.project.circuit(id).unwrap();
        let library_id = &def
            .library_origin
            .as_ref()
            .ok_or_else(|| invalid("Choose a library circuit."))?
            .library_id;
        editor.detach_library_circuit(id).map_err(invalid)?;
        let project = editor.session.project;
        let promoted: Vec<_> = self
            .project
            .circuits
            .iter()
            .filter(|d| {
                d.id != id
                    && d.is_transitive()
                    && project.circuit(d.id).is_some_and(|d| !d.is_read_only())
            })
            .map(|d| d.id)
            .collect();
        let pruned = !project
            .circuit_libraries
            .iter()
            .any(|s| &s.id == library_id);
        let reply = json!({"id":id,"name":def.name,"promoted_helper_ids":promoted,"pruned_library_id":pruned.then_some(library_id)});
        self.finish_library_edit(session, dry_run, project, reply)
    }
}
