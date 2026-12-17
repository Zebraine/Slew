//! Read-only overview of the live project and its session-local dependencies.
use crate::libraries::LibraryGroup;
use logisim_core::{
    Project,
    plugin::{PluginSource, api::presentation::Library},
};

#[derive(Clone, Copy)]
pub struct ProjectOptions<'a> {
    pub project: &'a Project,
    pub libraries: &'a [LibraryGroup],
    pub plugins: &'a [Library],
    pub fallback_sources: &'a [PluginSource],
}
impl<'a> ProjectOptions<'a> {
    pub fn imported_library_counts(self) -> impl Iterator<Item = (&'a str, usize)> {
        // The palette retains group IDs for redo. Only extant definitions belong in the overview.
        self.libraries.iter().filter_map(move |group| {
            let count = group
                .circuits
                .iter()
                .filter(|id| self.project.circuit(**id).is_some())
                .count();
            (count > 0).then_some((group.name.as_str(), count))
        })
    }

    pub fn counts(self) -> [(&'static str, usize); 5] {
        let project = self.project;
        let (components, wires) = project.circuits.iter().fold((0, 0), |(parts, nets), d| {
            (
                parts + d.circuit.components.len(),
                nets + d.circuit.wires.len(),
            )
        });
        [
            ("Circuits", project.circuits.len()),
            ("Components", components),
            ("Wires", wires),
            ("Plugins", project.plugin_sources.len()),
            ("Libraries", self.imported_library_counts().count()),
        ]
    }
    /// Document dependencies paired with their current catalogue status (matching ID and version).
    pub fn plugin_dependencies(self) -> impl Iterator<Item = (&'a PluginSource, bool)> {
        self.resolved_dependencies()
            .map(|(source, library)| (source, library.is_some()))
    }

    pub fn resolved_dependencies(
        self,
    ) -> impl Iterator<Item = (&'a PluginSource, Option<&'a Library>)> {
        self.project.plugin_sources.iter().map(move |source| {
            let loaded = self.plugins.iter().find(|lib| {
                lib.manifest.id == source.plugin && lib.manifest.version == source.version
            });
            (source, loaded)
        })
    }

    pub fn needs_plugin_resolution(&self) -> bool {
        self.plugin_dependencies()
            .any(|(source, loaded)| !loaded || self.fallback_sources.contains(source))
    }
}
