//! Native snapshot transactions and legacy editable library groups.
mod removal;
mod update;
use crate::{EditSession, Editor, editor::ProjectObserver};
pub use removal::*;
use slew_core::{
    AgentIdKind as Tag, CircuitDefinition, CircuitLibrarySource, CircuitOrigin, Id, Kind,
    LibraryImport, MAX_CIRCUIT_ITEMS, MAX_PROJECT_ITEMS, Project,
};
use std::collections::{BTreeMap, BTreeSet};
pub use update::*;

#[cfg(test)]
mod tests;

pub struct LibraryGroup {
    pub name: String,
    pub circuits: Vec<Id>,
}

impl LibraryGroup {
    /// Install a prepared snapshot. The caller records it as one transaction.
    pub fn install(session: &mut EditSession, import: LibraryImport) -> Self {
        session.replace_project(import.project);
        Self {
            name: import.name,
            circuits: import.circuits,
        }
    }
}

pub const READ_ONLY: &str = "Library circuits are read-only. Detach this circuit to edit it.";

impl<O: ProjectObserver> Editor<O> {
    pub fn is_read_only(&self) -> bool {
        self.session
            .project
            .circuit(self.session.context.active)
            .is_some_and(|d| d.is_read_only())
    }

    pub(crate) fn allow_edit(&mut self) -> bool {
        if self.is_read_only() {
            self.project_error = Some(READ_ONLY.into());
            return false;
        }
        true
    }
}

fn validate(project: &Project) -> Result<(), String> {
    let mut total = 0;
    let mut identities = BTreeSet::new();
    let mut origins = BTreeSet::new();
    for d in &project.circuits {
        let c = &d.circuit;
        let count = c.components.len() + c.wires.len();
        total += count;
        if count > MAX_CIRCUIT_ITEMS || total > MAX_PROJECT_ITEMS {
            return Err("Library would exceed the circuit or project item limit.".into());
        }
        if c.ids().len() != count {
            return Err("Duplicate circuit item ID.".into());
        }
        if let Some(o) = &d.library_origin
            && !origins.insert((&o.library_id, &o.source_circuit_agent_id))
        {
            return Err("Duplicate circuit library origin.".into());
        }
        let mut register = |kind: Tag, id: Option<u128>| -> Result<(), String> {
            if let Some(id) = id
                && !identities.insert(kind.encode(id))
            {
                return Err("Duplicate persistent identity.".into());
            }
            Ok(())
        };
        register(Tag::Circuit, c.agent_ids.circuit)?;
        for part in &c.components {
            register(Tag::Component, c.agent_ids.items.get(&part.id).copied())?;
        }
        for wire in &c.wires {
            register(Tag::Wire, c.agent_ids.items.get(&wire.id).copied())?;
        }
    }
    project.validate()
}

fn circuit_key(d: &CircuitDefinition) -> Result<String, String> {
    d.circuit
        .agent_ids
        .circuit
        .map(|id| Tag::Circuit.encode(id))
        .ok_or_else(|| format!("Missing circuit agent_id in '{}'.", d.name))
}

fn pin_keys(d: &CircuitDefinition) -> Result<BTreeMap<Id, String>, String> {
    d.circuit
        .components
        .iter()
        .filter(|c| c.kind == Kind::Pin)
        .map(|pin| {
            let key = *d
                .circuit
                .agent_ids
                .items
                .get(&pin.id)
                .ok_or("Missing upstream Pin agent_id.")?;
            Ok((pin.id, Tag::Component.encode(key)))
        })
        .collect()
}

fn origin<'a>(d: &'a CircuitDefinition, library: &str) -> Option<&'a CircuitOrigin> {
    d.library_origin
        .as_ref()
        .filter(|o| o.library_id == library)
}

fn children(d: &CircuitDefinition) -> impl Iterator<Item = Id> + '_ {
    d.circuit.components.iter().filter_map(|c| match c.kind {
        Kind::Subcircuit(id) => Some(id),
        _ => None,
    })
}

fn closure(project: &Project, roots: impl IntoIterator<Item = Id>) -> BTreeSet<Id> {
    let mut pending: Vec<_> = roots.into_iter().collect();
    let mut selected = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if selected.insert(id)
            && let Some(d) = project.circuit(id)
        {
            pending.extend(children(d));
        }
    }
    selected
}

fn unique_name(project: &Project, namespace: &str, name: &str) -> String {
    let base = format!("{namespace}::{name}");
    for i in 1.. {
        let suffix = if i == 1 {
            String::new()
        } else {
            format!(" ({i})")
        };
        let end = base.floor_char_boundary((1024 - suffix.len()).min(base.len()));
        let name = format!("{}{suffix}", &base[..end]);
        if project.named(&name).is_none() {
            return name;
        }
    }
    unreachable!()
}

fn remove_unused_source(project: &mut Project, library: &str) {
    if !project
        .circuits
        .iter()
        .any(|d| origin(d, library).is_some())
    {
        project.circuit_libraries.retain(|s| s.id != library);
    }
}

/// Construct a complete candidate before publishing any IDs or changes.
/// Reuse circuit IDs on pull so every parent keeps the same target.
fn vendor(
    project: &Project,
    source: &CircuitLibrarySource,
    upstream: &Project,
    roots: &BTreeSet<Id>,
) -> Result<(Project, Vec<Id>), String> {
    let old: BTreeMap<_, _> = project
        .circuits
        .iter()
        .filter_map(|d| origin(d, &source.id).map(|o| (o.source_circuit_agent_id.clone(), d.id)))
        .collect();
    let mut used = BTreeSet::new();
    let mut last_item = 0;
    for d in project.circuits.iter().chain(&upstream.circuits) {
        let ids = &d.circuit.agent_ids;
        used.extend(ids.circuit);
        used.extend(ids.items.values().copied());
        last_item = last_item.max(d.circuit.ids().last().copied().unwrap_or(0));
    }
    let mut next = 0u128;
    let mut fresh = || loop {
        next += 1;
        if used.insert(next) {
            break next;
        }
    };
    let mut candidate = project.clone();
    candidate.preserve_allocations(upstream);
    // Keep any helper still reached by a local or another library's parent.
    let external = project
        .circuits
        .iter()
        .filter(|d| origin(d, &source.id).is_none())
        .flat_map(children)
        .collect::<BTreeSet<_>>();
    let mut selected = closure(upstream, roots.iter().copied());
    let mut mapping = BTreeMap::new();
    for d in &upstream.circuits {
        if let Some(&id) = old.get(&circuit_key(d)?) {
            mapping.insert(d.id, id);
            if external.contains(&id) {
                selected.extend(closure(upstream, [d.id]));
            }
        }
    }
    let replaced: BTreeSet<_> = selected
        .iter()
        .filter_map(|id| mapping.get(id).copied())
        .collect();
    // When an upstream sheet disappears, a confirmed pull keeps any live
    // external instances working by retaining the missing definition locally.
    let mut local = BTreeSet::new();
    let mut pending: Vec<_> = external.into_iter().collect();
    while let Some(id) = pending.pop() {
        if !replaced.contains(&id)
            && let Some(d) = project.circuit(id)
            && origin(d, &source.id).is_some()
            && local.insert(id)
        {
            pending.extend(children(d));
        }
    }
    candidate.circuits.retain_mut(|d| {
        if origin(d, &source.id).is_none() || replaced.contains(&d.id) {
            return true;
        }
        if local.contains(&d.id) {
            d.library_origin = None;
            return true;
        }
        false
    });
    let mut exported = vec![];
    for d in upstream
        .circuits
        .iter()
        .filter(|d| selected.contains(&d.id))
    {
        let target = if let Some(id) = mapping.get(&d.id) {
            *id
        } else {
            let name = unique_name(&candidate, &source.name, &d.name);
            let id = candidate.add(name)?;
            mapping.insert(d.id, id);
            id
        };
        if roots.contains(&d.id) {
            exported.push(target);
        }
    }
    let mut required = BTreeSet::new();
    for d in upstream
        .circuits
        .iter()
        .filter(|d| selected.contains(&d.id))
    {
        let target = candidate.circuit_mut(mapping[&d.id]).unwrap();
        let mut circuit = d.circuit.clone();
        let pins = pin_keys(d)?;
        let remap = circuit.remap_item_ids(last_item)?;
        last_item += remap.len() as Id;
        let pin_map = pins
            .into_iter()
            .map(|(id, key)| (remap[&id], key))
            .collect();
        circuit.agent_ids.circuit =
            Some(target.circuit.agent_ids.circuit.unwrap_or_else(&mut fresh));
        circuit.agent_ids.items = remap.values().map(|&id| (id, fresh())).collect();
        for c in &mut circuit.components {
            if let Kind::Subcircuit(id) = &mut c.kind {
                *id = mapping[id];
            }
            if let Some(p) = &c.plugin {
                required.insert((p.plugin.clone(), p.version.clone()));
            }
        }
        target.circuit = circuit;
        target.visibility = d.visibility;
        target.library_origin = Some(CircuitOrigin {
            library_id: source.id.clone(),
            source_circuit_agent_id: circuit_key(d)?,
            interface_hash: String::new(),
            pin_map,
            transitive: !roots.contains(&d.id),
        });
        target.library_origin.as_mut().unwrap().interface_hash = target.interface_fingerprint();
    }
    for dep in &upstream.plugin_sources {
        if required.contains(&(dep.plugin.clone(), dep.version.clone()))
            && !candidate
                .plugin_sources
                .iter()
                .any(|s| s.plugin == dep.plugin && s.version == dep.version)
        {
            candidate.plugin_sources.push(dep.clone());
        }
    }
    if let Some(existing) = candidate
        .circuit_libraries
        .iter_mut()
        .find(|s| s.id == source.id)
    {
        *existing = source.clone();
    } else {
        candidate.circuit_libraries.push(source.clone());
    }
    remove_unused_source(&mut candidate, &source.id);
    candidate.refresh_interfaces(false);
    validate(&candidate)?;
    Ok((candidate, exported))
}

fn prepare_import(
    project: &Project,
    source: CircuitLibrarySource,
    upstream: &Project,
    selected_circuit_agent_ids: &[String],
) -> Result<(Project, Vec<Id>), String> {
    source.validate()?;
    validate(upstream)?;
    validate(project)?;
    if project.circuit_libraries.iter().any(|s| s.id == source.id) {
        return Err("Library already imported. Use a library update.".into());
    }
    let mut requested: BTreeSet<_> = selected_circuit_agent_ids.iter().cloned().collect();
    let mut roots = BTreeSet::new();
    for d in upstream.circuits.iter().filter(|d| d.is_exported()) {
        if selected_circuit_agent_ids.is_empty() || requested.remove(&circuit_key(d)?) {
            roots.insert(d.id);
        }
    }
    if roots.is_empty() || !requested.is_empty() {
        return Err("Select existing public library circuits.".into());
    }
    let (candidate, exported) = vendor(project, &source, upstream, &roots)?;
    Ok((candidate, exported))
}

/// An unpublished document. This has no editor, history or runtime observer.
/// The host checks the revision before committing the validated result.
pub struct LibraryBatch(Project);

impl LibraryBatch {
    pub fn new(project: Project) -> Self {
        Self(project)
    }
    pub fn project(&self) -> &Project {
        &self.0
    }

    /// A change of source must satisfy every saved circuit and Pin. Only
    /// an explicitly reviewed update may change an existing interface.
    pub fn bind(
        &mut self,
        source: CircuitLibrarySource,
        upstream: &Project,
        reviewed: bool,
    ) -> Result<(), String> {
        source.validate()?;
        if self.0.circuit_libraries.iter().any(|s| s.id == source.id) {
            let (diff, mut next) =
                update::prepare_update(&self.0, &source.id, upstream, &source.content_sha256)?;
            if !reviewed && !diff.interface_compatible {
                return Err(
                    "The replacement does not match the imported circuits and Pins.".into(),
                );
            }
            if let Some(current) = next
                .circuit_libraries
                .iter_mut()
                .find(|s| s.id == source.id)
            {
                *current = source;
            }
            self.0 = next;
        } else {
            self.0 = prepare_import(&self.0, source, upstream, &[])?.0;
        }
        Ok(())
    }

    pub fn detach(&mut self, library: &str) -> Result<(), String> {
        detach(&mut self.0, library)
    }

    pub fn remove(&mut self, library: &str) -> Result<(), String> {
        remove_snapshots(&mut self.0, library)
    }

    pub fn plugin_sources(&mut self) -> &mut Vec<slew_core::plugin::PluginSource> {
        &mut self.0.plugin_sources
    }

    pub fn validate(self) -> Result<ValidatedLibraries, String> {
        validate(&self.0)?;
        Ok(ValidatedLibraries(self.0))
    }
}

pub struct ValidatedLibraries(Project);
impl ValidatedLibraries {
    pub fn project(&self) -> &Project {
        &self.0
    }
}

fn remove_snapshots(project: &mut Project, library: &str) -> Result<(), String> {
    if inspect_remove_circuit_library(project, library)?
        .usage
        .instances
        != 0
    {
        return Err("Other circuits still use this library.".into());
    }
    project.circuits.retain(|d| origin(d, library).is_none());
    project.circuit_libraries.retain(|s| s.id != library);
    Ok(())
}

impl<O: ProjectObserver> Editor<O> {
    pub fn commit_libraries(&mut self, batch: ValidatedLibraries) {
        self.commit_library(batch.0);
    }

    fn prepare_library(&mut self) {
        self.cancel_gesture();
        self.commit_properties();
        self.sync_project();
    }

    /// Import all public definitions when no explicit selection is supplied.
    /// Hosts pass the inspected project with its module paths based at the library.
    pub fn import_circuit_library(
        &mut self,
        source: CircuitLibrarySource,
        upstream: &Project,
        selected_circuit_agent_ids: &[String],
    ) -> Result<Vec<Id>, String> {
        self.prepare_library();
        let (candidate, exported) = prepare_import(
            &self.session.project,
            source,
            upstream,
            selected_circuit_agent_ids,
        )?;
        self.commit_library(candidate);
        Ok(exported)
    }

    /// Detach all exports and private dependencies together, preserving their local IDs.
    pub fn detach_library(&mut self, library_id: &str) -> Result<(), String> {
        self.prepare_library();
        let mut project = self.session.project.clone();
        detach(&mut project, library_id)?;
        validate(&project)?;
        self.commit_library(project);
        Ok(())
    }

    pub fn detach_library_circuit(&mut self, id: Id) -> Result<(), String> {
        self.prepare_library();
        let mut project = self.session.project.clone();
        let origin = project
            .circuit_mut(id)
            .and_then(|d| d.library_origin.take())
            .ok_or("Choose a library circuit.")?;
        let reachable = closure(&project, [id]);
        let mut helpers: BTreeSet<_> = project
            .circuits
            .iter()
            .filter(|d| {
                reachable.contains(&d.id)
                    && d.is_transitive()
                    && self::origin(d, &origin.library_id).is_some()
            })
            .map(|d| d.id)
            .collect();
        let shared = closure(
            &project,
            project
                .circuits
                .iter()
                .filter(|d| d.is_read_only() && !helpers.contains(&d.id))
                .map(|d| d.id),
        );
        helpers.retain(|id| !shared.contains(id));
        for d in &mut project.circuits {
            if helpers.contains(&d.id) {
                d.library_origin = None;
            }
        }
        remove_unused_source(&mut project, &origin.library_id);
        validate(&project)?;
        self.commit_library(project);
        Ok(())
    }
}

fn detach(project: &mut Project, library_id: &str) -> Result<(), String> {
    if !project.circuit_libraries.iter().any(|s| s.id == library_id) {
        return Err("Choose a circuit library.".into());
    }
    for def in &mut project.circuits {
        if origin(def, library_id).is_some() {
            def.library_origin = None;
        }
    }
    remove_unused_source(project, library_id);
    Ok(())
}
