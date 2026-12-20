use slew_core::plugin::PluginSource;
use slew_editor::project::options::ProjectOptions;
use slew_plugin_api::presentation::Library;

pub fn status(source: &PluginSource, lib: Option<&Library>, plugins: &[Library]) -> &'static str {
    if lib.is_some() {
        "Loaded"
    } else if plugins.iter().any(|l| l.manifest.id == source.plugin) {
        "Plugin identity or version does not match the circuit."
    } else {
        "Missing"
    }
}
pub fn project_options(m: &crate::WorkspaceState) -> ProjectOptions<'_> {
    ProjectOptions {
        project: &m.editor.session.project,
        libraries: &m.groups,
        plugins: &m.libraries,
        fallback_sources: &m.host.fallback_sources,
    }
}
pub struct Dependency<'a> {
    pub source: &'a PluginSource,
    pub library: Option<&'a Library>,
    pub fallback: bool,
    pub status: &'static str,
}
pub fn dependencies(options: ProjectOptions<'_>) -> (Vec<Dependency<'_>>, usize) {
    let mut rows = options
        .resolved_dependencies()
        .map(|(source, library)| Dependency {
            source,
            library,
            fallback: options.fallback_sources.contains(source),
            status: status(source, library, options.plugins),
        })
        .collect::<Vec<_>>();
    rows.sort_by_key(|row| row.library.is_some() && !row.fallback);
    let issues = rows.partition_point(|row| row.library.is_none() || row.fallback);
    (rows, issues)
}
pub fn select(m: &mut crate::WorkspaceState, id: slew_core::Id, main: bool) {
    if main {
        m.editor.set_main_circuit(id)
    } else {
        m.editor.switch_circuit(id)
    }
    m.editor.sync_after_frame()
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialogs::PluginRow;
    #[test]
    fn wrong_version_and_fallback_require_explicit_resolution() {
        let source = PluginSource {
            plugin: "test".into(),
            version: "4".into(),
            path: "plugins/p.wasm".into(),
            fallback: "/tmp/p.wasm".into(),
        };
        let mut p = slew_core::Project::default();
        p.plugin_sources.push(source.clone());
        let mut plugins = [Library {
            manifest: slew_plugin_api::Manifest {
                id: "test".into(),
                version: "3".into(),
                name: "Unit".into(),
                abi: 5,
                tools: vec![],
            },
            presentation: Default::default(),
            interaction: Default::default(),
        }];
        assert_eq!(status(&source, None, &[]), "Missing");
        assert_eq!(
            status(&source, None, &plugins),
            "Plugin identity or version does not match the circuit."
        );
        let options = ProjectOptions {
            project: &p,
            plugins: &plugins,
            libraries: &[],
            fallback_sources: &[],
        };
        assert!(options.needs_plugin_resolution());
        plugins[0].manifest.version = source.version.clone();
        let options = ProjectOptions {
            project: &p,
            plugins: &plugins,
            libraries: &[],
            fallback_sources: &[],
        };
        assert!(!options.needs_plugin_resolution());
        let options = ProjectOptions {
            fallback_sources: std::slice::from_ref(&source),
            ..options
        };
        assert!(options.needs_plugin_resolution());
        let mut row = PluginRow {
            source: source.clone(),
            location: source.path.clone(),
            fallback: Some(source.fallback.into()),
            error: None,
            changed: false,
        };
        row.edit("new.wasm");
        assert!(row.changed && row.fallback.is_none());
    }
}
