//! Removal is scoped to a saved source. Reachability from main and runtime
//! availability have no bearing on which references must be protected.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParentUses {
    pub parent: Id,
    pub name: String,
    /// Target circuit or plugin tool name to local instance IDs.
    pub targets: BTreeMap<String, Vec<Id>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub instances: usize,
    pub parents: Vec<ParentUses>,
}

impl Usage {
    fn scan<'a>(
        parents: impl Iterator<Item = &'a CircuitDefinition>,
        target: impl Fn(&'a slew_core::Component) -> Option<&'a str>,
    ) -> Self {
        let mut usage = Self::default();
        for d in parents {
            let mut targets = BTreeMap::<String, Vec<Id>>::new();
            for component in &d.circuit.components {
                if let Some(name) = target(component) {
                    usage.instances += 1;
                    targets.entry(name.into()).or_default().push(component.id);
                }
            }
            if !targets.is_empty() {
                usage.parents.push(ParentUses {
                    parent: d.id,
                    name: d.name.clone(),
                    targets,
                });
            }
        }
        usage
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CircuitRemoval {
    pub id: String,
    pub name: String,
    pub exports: usize,
    pub helpers: usize,
    pub usage: Usage,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginRemoval {
    pub id: String,
    pub version: String,
    /// The document stores only the ID. A host with a manifest can supply
    /// the localized display name.
    pub name: String,
    pub explicit: bool,
    pub usage: Usage,
}

pub fn inspect_remove_circuit_library(
    project: &Project,
    library: &str,
) -> Result<CircuitRemoval, String> {
    let source = project
        .circuit_libraries
        .iter()
        .find(|s| s.id == library)
        .ok_or("Choose a circuit library.")?;
    // Validate the original too, including source uniqueness, origins and
    // the requirement that main must be local.
    validate(project)?;
    let owned: BTreeMap<_, _> = project
        .circuits
        .iter()
        .filter(|d| origin(d, library).is_some())
        .map(|d| (d.id, d))
        .collect();
    let exports = owned.values().filter(|d| d.is_exported()).count();
    let usage = Usage::scan(
        project
            .circuits
            .iter()
            .filter(|d| !owned.contains_key(&d.id)),
        |c| match c.kind {
            Kind::Subcircuit(id) => owned.get(&id).map(|d| d.name.as_str()),
            _ => None,
        },
    );
    Ok(CircuitRemoval {
        id: source.id.clone(),
        name: source.name.clone(),
        exports,
        helpers: owned.len() - exports,
        usage,
    })
}

pub fn inspect_remove_plugin_source(
    project: &Project,
    plugin: &str,
    version: &str,
) -> Result<PluginRemoval, String> {
    validate(project)?;
    let explicit = project
        .plugin_sources
        .iter()
        .any(|s| s.plugin == plugin && s.version == version);
    let usage = Usage::scan(project.circuits.iter(), |c| {
        c.plugin
            .as_ref()
            .filter(|p| p.plugin == plugin && p.version == version)
            .map(|p| p.tool.name.as_str())
    });
    if !explicit && usage.instances == 0 {
        return Err("Choose a project plugin.".into());
    }
    Ok(PluginRemoval {
        id: plugin.into(),
        version: version.into(),
        name: plugin.into(),
        explicit,
        usage,
    })
}

impl<O: ProjectObserver> Editor<O> {
    pub fn remove_circuit_library(&mut self, library: &str) -> Result<(), String> {
        self.prepare_library();
        let impact = inspect_remove_circuit_library(&self.session.project, library)?;
        if impact.usage.instances != 0 {
            return Err("Other circuits still use this library.".into());
        }
        let mut candidate = self.session.project.clone();
        candidate.circuits.retain(|d| origin(d, library).is_none());
        candidate.circuit_libraries.retain(|s| s.id != library);
        validate(&candidate)?;
        self.commit_library(candidate);
        Ok(())
    }

    pub fn remove_plugin_source(&mut self, plugin: &str, version: &str) -> Result<(), String> {
        self.prepare_library();
        let impact = inspect_remove_plugin_source(&self.session.project, plugin, version)?;
        if !impact.explicit {
            return Err(
                "This dependency comes from instances and has no saved registration.".into(),
            );
        }
        if impact.usage.instances != 0 {
            return Err("Circuits still use this plugin.".into());
        }
        let mut candidate = self.session.project.clone();
        candidate
            .plugin_sources
            .retain(|s| s.plugin != plugin || s.version != version);
        validate(&candidate)?;
        self.commit_library(candidate);
        Ok(())
    }
}
