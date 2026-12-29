use super::*;
use crate::dialogs::libraries::{Available, Dependency, Kind, Manager, Op, Page, Status};
use slew_core::CircuitLibrarySource;
use slew_editor::libraries::{LibraryStatus, preview_library_update};
use slew_file::libraries::{self, InstallError, inspect_circuit_library, resolve_circuit_library};

const CHANGED: &str = "The library changed. Check updates and review it again.";
const OFFLINE: &str = "The library source is offline. The embedded circuits are still available.";

pub(super) enum Outcome {
    Show(Manager, Option<Box<Resolution>>),
    Import(CircuitLibrarySource, Box<Project>),
    Relink(CircuitLibrarySource),
    Review(
        CircuitLibrarySource,
        Box<libraries::ResolvedCircuitLibrary>,
        bool,
    ),
}

fn checked(
    source: &CircuitLibrarySource,
    project: &Project,
    paths: &LibrarySearchPaths,
) -> Dependency {
    let (status, error) = match resolve_circuit_library(source, paths) {
        Err(_) => (Status::Offline, None),
        Ok(hit) => match preview_library_update(project, &source.id, &hit.project, &hit.sha256) {
            Ok(diff) if diff.status == LibraryStatus::Synced => (Status::Synced, None),
            Ok(_) => (Status::UpdateAvailable, None),
            Err(message) => (Status::Mismatch, Some(tr(&message).into())),
        },
    };
    Dependency {
        kind: Kind::Circuit,
        id: source.id.clone(),
        name: source.name.clone(),
        version: source.content_sha256.chars().take(12).collect(),
        status,
        error,
    }
}

fn discover(path: PathBuf) -> Available {
    let native = Mode::NativeLibrary.accepts(&path);
    let result = if native {
        inspect_circuit_library(&path)
            .map(|lib| {
                (
                    lib.source.name,
                    lib.source.content_sha256,
                    lib.circuits.into_iter().map(|c| c.name).collect::<Vec<_>>(),
                )
            })
            .map_err(|e| e.to_string())
    } else {
        slew_plugin::store::inspect_wasm_library(&path).map(|(m, digest, _)| {
            (
                format!("{} · {} {}", m.name, m.id, m.version),
                digest,
                vec![],
            )
        })
    };
    let mut row = Available {
        kind: if native { Kind::Circuit } else { Kind::Plugin },
        path,
        title: String::new(),
        circuits: vec![],
        error: None,
        digest: String::new(),
    };
    match result {
        Ok((title, digest, circuits)) => {
            if native && circuits.is_empty() {
                row.error = Some(tr("No public circuits.").into());
            }
            row.title = title;
            row.digest = digest;
            row.circuits = circuits;
        }
        Err(e) => row.error = Some(tr(&e).into()),
    }
    row
}

fn bind_source(source: CircuitLibrarySource, path: &Path, base: &Path) -> CircuitLibrarySource {
    let mut hints = Project::default();
    hints.circuit_libraries.push(source);
    slew_file::rebase_circuit_libraries(&mut hints, path.parent().unwrap_or(base), base);
    hints.circuit_libraries.pop().unwrap()
}

impl Files {
    pub(in crate::files) fn scan_project(&mut self, w: &mut Workspace, sim: &mut impl Host) {
        self.scan_project_with(w, sim, None);
    }
    fn scan_project_with(
        &mut self,
        w: &mut Workspace,
        sim: &mut impl Host,
        notice: Option<String>,
    ) {
        let project = w.project().clone();
        let revision = w.document_revision();
        let base = plugins::base(self.storage.path.as_deref());
        let library_base = self.storage.library_base.clone();
        let sync_plugins = self.active_sources != project.plugin_sources;
        self.schedule(w, sim, Resume::None, move |mut sources, cancel| {
            sources.paths.project_dir = library_base;
            let mut rows = vec![];
            for source in &project.circuit_libraries {
                cancel.check()?;
                rows.push(checked(source, &project, &sources.paths));
            }
            let resolution = sources.resolve(&project, base, vec![], cancel)?;
            for row in &resolution.rows {
                rows.push(Dependency {
                    kind: Kind::Plugin,
                    id: row.source.plugin.clone(),
                    name: row.loaded.as_ref().map_or_else(
                        || row.source.plugin.clone(),
                        |lib| lib.manifest().name.clone(),
                    ),
                    version: row.source.version.clone(),
                    status: if row.loaded.is_some() {
                        Status::Synced
                    } else if row.mismatch {
                        Status::Mismatch
                    } else {
                        Status::Missing
                    },
                    error: row.error.clone(),
                });
            }
            Ok(Prepared::Manager(Outcome::Show(
                Manager {
                    revision,
                    page: Page::Project(rows),
                    notice,
                },
                sync_plugins.then(|| Box::new(resolution)),
            )))
        });
    }
    pub(super) fn browse(
        &mut self,
        w: &mut Workspace,
        sim: &mut impl Host,
        notice: Option<String>,
    ) {
        let project = w.project().clone();
        let revision = w.document_revision();
        let base = plugins::base(self.storage.path.as_deref());
        let library_base = self.storage.library_base.clone();
        let sync_plugins = self.active_sources != project.plugin_sources;
        self.schedule(w, sim, Resume::None, move |mut sources, cancel| {
            sources.paths.project_dir = library_base;
            let mut browse_paths = sources.paths.clone();
            browse_paths.legacy_fallback_dir = None;
            let resolution = if sync_plugins {
                Some(Box::new(sources.resolve(&project, base, vec![], cancel)?))
            } else {
                None
            };
            let mut rows = vec![];
            for file in libraries::discover_library_files(&browse_paths) {
                cancel.check()?;
                rows.push(discover(file.path));
            }
            Ok(Prepared::Manager(Outcome::Show(
                Manager {
                    revision,
                    page: Page::Browse(rows),
                    notice,
                },
                resolution,
            )))
        });
    }
    fn library_picker(&mut self, manager: Box<Manager>, op: Op, mode: Mode) {
        self.dialog = Some(Dialog::LibraryPicker(
            Picker::new(mode, self.directory.clone(), ""),
            manager,
            op,
        ));
    }
    pub(in crate::files) fn manage(
        &mut self,
        manager: Box<Manager>,
        op: Op,
        pick: Option<PathBuf>,
        w: &mut Workspace,
        sim: &mut impl Host,
    ) {
        if manager.revision != w.document_revision() {
            self.error(tr("The project changed. Reopen Manage Libraries.").into());
            return;
        }
        let base = self
            .storage
            .library_base
            .clone()
            .unwrap_or_else(|| plugins::base(self.storage.path.as_deref()));
        match (&manager.page, op) {
            (_, Op::Project | Op::Check) => self.scan_project(w, sim),
            (_, Op::Browse) => self.browse(w, sim, None),
            (_, Op::Install) => {
                let Some(path) = pick else {
                    return self.library_picker(manager, op, Mode::InstallLibrary);
                };
                let Some(dir) = w.library_paths().user_dir else {
                    return self.error(tr("User configuration directory is unavailable.").into());
                };
                let notice = match crate::install_library_file(&path, &dir, false) {
                    Ok(r) if r.changed => tf!("Library installed at {}", r.path.display()),
                    Ok(r) => tf!("Already installed at {}", r.path.display()),
                    Err(InstallError::Conflict(path)) => {
                        tf!("A different library already exists at {}.", path.display())
                    }
                    Err(e) => tf!("Could not install library. {}", tr(&e.to_string())),
                };
                self.browse(w, sim, Some(notice))
            }
            (Page::Browse(rows), Op::Add(i)) => {
                let Some(row) = rows.get(i).filter(|r| r.error.is_none()) else {
                    return;
                };
                let path = row.path.clone();
                let digest = row.digest.clone();
                if row.kind == Kind::Plugin {
                    let notice = tf!("Added {} to project.", row.title);
                    self.load_plugin_checked(path, Some(digest), Some(notice), w, sim);
                } else {
                    self.schedule(w, sim, Resume::None, move |_, _| {
                        let lib = inspect_circuit_library(&path)
                            .map_err(|e| tr(&e.to_string()).to_owned())?;
                        if lib.source.content_sha256 != digest {
                            return Err(tr(CHANGED).into());
                        }
                        Ok(Prepared::Manager(Outcome::Import(
                            bind_source(lib.source, &path, &base),
                            Box::new(lib.project),
                        )))
                    });
                }
            }
            (Page::Project(rows), Op::Relink(i)) => {
                let Some(row) = rows.get(i) else { return };
                if row.kind == Kind::Plugin {
                    return self.repair(w, sim);
                }
                let Some(path) = pick else {
                    return self.library_picker(manager, op, Mode::NativeLibrary);
                };
                let Some(mut source) = w.project().circuit_libraries.get(i).cloned() else {
                    return;
                };
                let identities: Vec<_> = w
                    .project()
                    .circuits
                    .iter()
                    .filter_map(|c| c.library_origin.as_ref())
                    .filter(|o| o.library_id == source.id && !o.transitive)
                    .map(|o| o.source_circuit_agent_id.clone())
                    .collect();
                self.schedule(w, sim, Resume::None, move |_, _| {
                    let lib = inspect_circuit_library(&path)
                        .map_err(|e| tr(&e.to_string()).to_owned())?;
                    if source.content_sha256 != lib.source.content_sha256
                        && !lib
                            .circuits
                            .iter()
                            .any(|c| identities.contains(&c.agent_id))
                    {
                        return Err(tr(
                            "The selected library does not match any imported circuit.",
                        )
                        .into());
                    }
                    source.path = lib.source.path;
                    source.fallback = lib.source.fallback;
                    Ok(Prepared::Manager(Outcome::Relink(bind_source(
                        source, &path, &base,
                    ))))
                });
            }
            (Page::Project(rows), Op::Detach(i)) => {
                let Some(row) = rows.get(i).filter(|r| r.kind == Kind::Circuit) else {
                    return;
                };
                let name = row.name.clone();
                match w.editor.detach_library(&row.id) {
                    Ok(()) => {
                        self.scan_project_with(w, sim, Some(tf!("Detached {}.", name)));
                    }
                    Err(e) => self.error(tr(&e).into()),
                }
            }
            (Page::Project(rows), Op::Preview(i)) => {
                if let Some(row) = rows.get(i).filter(|r| r.status == Status::UpdateAvailable) {
                    self.review(&row.id, None, w, sim);
                }
            }
            (Page::Preview { id, digest, .. }, Op::Apply) => {
                self.review(id, Some(digest.clone()), w, sim)
            }
            _ => self.dialog = Some(Dialog::Libraries(manager)),
        }
    }
    fn review(
        &mut self,
        id: &str,
        expected: Option<String>,
        w: &mut Workspace,
        sim: &mut impl Host,
    ) {
        let Some(source) = w
            .project()
            .circuit_libraries
            .iter()
            .find(|s| s.id == id)
            .cloned()
        else {
            return;
        };
        let base = self.storage.library_base.clone();
        self.schedule(w, sim, Resume::None, move |mut sources, _| {
            sources.paths.project_dir = base;
            let hit = resolve_circuit_library(&source, &sources.paths)
                .map_err(|_| tr(OFFLINE).to_owned())?;
            if expected.as_ref().is_some_and(|d| *d != hit.sha256) {
                return Err(tr(CHANGED).into());
            }
            Ok(Prepared::Manager(Outcome::Review(
                source,
                Box::new(hit),
                expected.is_some(),
            )))
        });
    }

    pub(super) fn finish_manager(
        &mut self,
        result: Outcome,
        w: &mut Workspace,
        sim: &mut impl Host,
    ) -> Result<(), String> {
        match result {
            Outcome::Show(manager, resolution) => {
                if let Some(resolution) = resolution {
                    self.activate_plugins(&resolution, w, sim);
                }
                if let Page::Project(rows) = &manager.page {
                    w.host.available_libraries = rows
                        .iter()
                        .filter(|r| r.kind == Kind::Circuit && r.status != Status::Offline)
                        .map(|r| r.id.clone())
                        .collect();
                }
                self.dialog = Some(Dialog::Libraries(Box::new(manager)));
            }
            Outcome::Import(source, project) => {
                let id = source.id.clone();
                let name = source.name.clone();
                w.editor.import_circuit_library(source, &project, &[])?;
                w.host.available_libraries.insert(id);
                self.browse(w, sim, Some(tf!("Added {} to project.", name)));
                return Ok(());
            }
            Outcome::Relink(source) => {
                let before = w.editor.snapshot();
                let old = w
                    .editor
                    .session
                    .project
                    .circuit_libraries
                    .iter_mut()
                    .find(|s| s.id == source.id)
                    .ok_or(CHANGED)?;
                let name = source.name.clone();
                w.host.available_libraries.insert(source.id.clone());
                *old = source;
                w.editor.record(before);
                self.scan_project_with(w, sim, Some(tf!("Relinked {}.", name)));
                return Ok(());
            }
            Outcome::Review(source, hit, apply) => {
                if apply {
                    let name = source.name.clone();
                    w.editor
                        .apply_library_update(&source.id, &hit.project, &hit.sha256, true)
                        .map_err(|e| e.to_string())?;
                    self.scan_project_with(w, sim, Some(tf!("Updated {}.", name)));
                    return Ok(());
                } else {
                    let diff =
                        w.editor
                            .preview_library_update(&source.id, &hit.project, &hit.sha256)?;
                    if diff.status == LibraryStatus::Synced {
                        return Err(CHANGED.into());
                    }
                    let page = Page::Preview {
                        id: source.id,
                        name: source.name,
                        digest: hit.sha256,
                        diff,
                    };
                    self.dialog = Some(Dialog::Libraries(Box::new(Manager {
                        revision: w.document_revision(),
                        page,
                        notice: None,
                    })));
                }
            }
        }
        self.sync_sources(w, sim);
        Ok(())
    }
}
