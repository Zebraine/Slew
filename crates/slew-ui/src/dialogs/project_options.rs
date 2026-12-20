use super::*;
use slew_app::dialogs::project_options::{dependencies, project_options};
use slew_editor::project::options::ProjectOptions;
impl GpuiWorkspace {
    pub fn project_options<'a>(&'a self, cx: &'a App) -> ProjectOptions<'a> {
        project_options(self.model.read(cx))
    }
}
impl Ui<'_> {
    pub(super) fn project_options(&self) -> Div {
        let session = &self.model.editor.session;
        let project = &session.project;
        let options = project_options(self.model);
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
        let (sources, issues) = dependencies(options);
        for row in sources {
            let source = row.source;
            let lib = row.library;
            let status = tr(row.status);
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
            }
            for (key, path) in [("Path", &source.path), ("Fallback path", &source.fallback)] {
                if !path.is_empty() {
                    deps = deps.child(self.note(tr(key))).child(self.copy_line(path))
                }
            }
            if row.fallback {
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
