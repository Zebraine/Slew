use super::*;
use logisim_core::plugin::PluginSource;
use logisim_editor::project::options::ProjectOptions;
use logisim_plugin_api::presentation::Library;
use settings::engine;

fn status(source: &PluginSource, lib: Option<&Library>, plugins: &[Library]) -> &'static str {
    if lib.is_some() {
        "Loaded"
    } else if plugins.iter().any(|l| l.manifest.id == source.plugin) {
        "Plugin identity or version does not match the circuit."
    } else {
        "Missing"
    }
}
impl GpuiWorkspace {
    pub fn project_options<'a>(&'a self, cx: &'a App) -> ProjectOptions<'a> {
        let m = self.model.read(cx);
        ProjectOptions {
            project: &m.editor.session.project,
            libraries: &m.groups,
            plugins: &m.libraries,
            fallback_sources: &m.host.fallback_sources,
        }
    }
}
impl Ui<'_> {
    pub(super) fn project_options(&self) -> Div {
        let session = &self.model.editor.session;
        let project = &session.project;
        let options = ProjectOptions {
            project,
            libraries: &self.model.groups,
            plugins: &self.model.libraries,
            fallback_sources: &self.model.host.fallback_sources,
        };
        let h = &self.model.host;
        let doc = &self.ws.document;
        let mut summary =
            self.section(tr("Summary"))
                .child(
                    self.line()
                        .child(tr("Project path"))
                        .child(self.note(tr(if doc.dirty {
                            "Unsaved changes"
                        } else {
                            "No changes"
                        }))),
                );
        if let Some(path) = &doc.path {
            summary = summary.child(self.copy_line(&path.to_string_lossy()))
        } else {
            summary = summary.child(tr("Untitled"))
        }
        if let Some(active) = project.circuit(session.context.active) {
            summary = summary.child(
                self.line()
                    .child(tr("Active circuit"))
                    .child(active.name.clone())
                    .child(tr("Main circuit"))
                    .child(project.main_circuit().name.clone()),
            )
        }
        let mut stats = self.line();
        for (k, v) in options.counts() {
            stats = stats.child(self.note(tr(k))).child(v.to_string())
        }
        let mut circuits = self.section(tr("Circuits"));
        for (i, c) in project.circuits.iter().enumerate() {
            let main = c.id == project.main;
            let mut line = self.line().child(label(&c.name).flex_1());
            if c.id == session.context.active {
                line = line.child(self.note(tr("Active")))
            }
            if main {
                line = line.child(self.note(tr("Main")))
            }
            circuits = circuits.child(
                line.child(self.note(tr("Components")))
                    .child(c.circuit.components.len().to_string())
                    .child(self.note(tr("Wires")))
                    .child(c.circuit.wires.len().to_string())
                    .child(
                        self.btn("Open", true, Event::Project(c.id, false))
                            .debug_selector(|| format!("open-{i}")),
                    )
                    .child(
                        self.btn("Set as Main", !main, Event::Project(c.id, true))
                            .debug_selector(|| format!("main-{i}")),
                    ),
            )
        }
        let mut deps = self.section(tr("Plugin dependencies"));
        if project.plugin_sources.is_empty() {
            deps = deps.child(self.note(tr("No plugin dependencies.")))
        }
        let mut sources = options.resolved_dependencies().collect::<Vec<_>>();
        let mut issues = 0;
        sources.sort_by_key(|(source, lib)| {
            lib.is_some() && !options.fallback_sources.contains(source)
        });
        for (source, lib) in sources {
            if lib.is_none() || options.fallback_sources.contains(source) {
                issues += 1
            }
            let status = tr(status(source, lib, options.plugins));
            deps = deps.child(
                self.line()
                    .child(source.plugin.clone())
                    .child(source.version.clone())
                    .child(if lib.is_some() {
                        self.note(status)
                    } else {
                        self.warning(status)
                    }),
            );
            if let Some(lib) = lib {
                deps = deps.child(format!("ABI {}", lib.manifest.abi));
                if let Some(active) = lib.active_engine {
                    let requested = engine(h.requested_engine);
                    deps = deps.child(tf!("Requested: {} · Active: {}", requested, active));
                    if requested != active {
                        deps = deps.child(self.note(tr(if lib.manifest.execution.is_none() {
                            "Reason: legacy ABI"
                        } else {
                            "Reason: engine unavailable in this build"
                        })))
                    }
                }
            }
            for (key, path) in [("Path", &source.path), ("Fallback path", &source.fallback)] {
                if !path.is_empty() {
                    deps = deps.child(self.note(tr(key))).child(self.copy_line(path))
                }
            }
            if options.fallback_sources.contains(source) {
                deps = deps.child(self.note(tr("Confirm to use this plugin path in the project.")))
            }
        }
        let mut actions =
            self.line()
                .child(self.btn("Load Plugin…", true, Event::File(FileAction::LoadPlugin)));
        if options.needs_plugin_resolution() {
            actions = actions.child(self.primary(
                "Resolve missing…",
                true,
                Event::File(FileAction::ResolvePlugins),
            ))
        }
        let mut libs = self.section(tr("Imported libraries"));
        let mut groups = options.imported_library_counts().peekable();
        if groups.peek().is_none() {
            libs = libs.child(self.note(tr("No imported libraries.")))
        }
        for (name, count) in groups {
            libs = libs.child(
                self.line()
                    .child(label(name).flex_1())
                    .child(tf!("Circuits: {}", count)),
            )
        }
        self.frame(
            tr("Project Options"),
            column()
                .gap(self.skin.gap())
                .child(circuits)
                .child(deps.child(actions))
                .child(libs),
            summary.child(
                stats
                    .child(self.button(
                        tf!("Plugin issues ({})", issues),
                        Button::Secondary,
                        issues > 0,
                        Action::Panel(Event::JumpIssues),
                    ))
                    .child(div().flex_1())
                    .child(self.btn("Close", true, Event::Close)),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wrong_version_and_fallback_require_explicit_resolution() {
        let source = PluginSource {
            plugin: "test".into(),
            version: "4".into(),
            path: "plugins/p.wasm".into(),
            fallback: "/tmp/p.wasm".into(),
        };
        let mut p = logisim_core::Project::default();
        p.plugin_sources.push(source.clone());
        let mut plugins = [Library {
            manifest: logisim_plugin_api::Manifest {
                id: "test".into(),
                version: "3".into(),
                name: "Unit".into(),
                abi: 3,
                execution: None,
                tools: vec![],
            },
            active_engine: Some("wasmi"),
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
