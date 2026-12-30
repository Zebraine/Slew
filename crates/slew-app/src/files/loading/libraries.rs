mod deletion;
mod index;
pub(super) mod repository;
use super::*;
use crate::dialogs::libraries::{Busy, Kind, Manager, Op, Page, RowToken, Stamp, Status};
use slew_core::CircuitLibrarySource;
use slew_editor::libraries::{LibraryStatus, preview_library_update};
use slew_file::libraries::{self, InstallError, inspect_circuit_library, resolve_circuit_library};

const CHANGED: &str = "The library changed. Check updates and review it again.";
const OFFLINE: &str = "The library source is offline. The embedded circuits are still available.";

pub(super) enum Outcome {
    Show {
        page: Page,
        resolution: Option<Box<Resolution>>,
        available: Option<std::collections::BTreeSet<String>>,
        error: Option<String>,
    },
    StoreChanged(String),
    Import(CircuitLibrarySource, Box<Project>),
    Relink(CircuitLibrarySource),
    Plugin(Box<Resolution>, Vec<PluginSource>, String),
    Review(
        CircuitLibrarySource,
        Box<libraries::ResolvedCircuitLibrary>,
        bool,
    ),
}

fn bind_source(source: CircuitLibrarySource, path: &Path, base: &Path) -> CircuitLibrarySource {
    let mut hints = Project::default();
    hints.circuit_libraries.push(source);
    slew_file::rebase_circuit_libraries(&mut hints, path.parent().unwrap_or(base), base);
    hints.circuit_libraries.pop().unwrap()
}

pub(in crate::files) enum List {
    Project,
    Browse,
    Repositories,
}

impl Files {
    pub(in crate::files) fn scan_project(&mut self, w: &mut Workspace, sim: &mut impl Host) {
        self.loading.session_id += 1;
        self.dialog = Some(Dialog::Libraries(Box::new(Manager::new(
            self.loading.session_id,
            &w.host.libraries.repositories,
        ))));
        self.refresh_manager(List::Project, None, w, sim);
    }

    fn manager_mut(&mut self) -> &mut Manager {
        let Some(Dialog::Libraries(manager)) = &mut self.dialog else {
            unreachable!("mounted manager")
        };
        manager
    }

    pub(super) fn begin_manager(&mut self, phase: Busy) -> Resume {
        let m = self.manager_mut();
        m.busy = Some(phase);
        Resume::Manager(m.stamp, phase)
    }

    pub(super) fn manager_error(&mut self, error: String) {
        let m = self.manager_mut();
        if m.busy.take() == Some(Busy::Scanning) {
            m.scan_error = Some(error);
            m.show(match m.page {
                Page::Browse(_) => Page::Browse(Default::default()),
                Page::Repositories(_) => Page::Repositories(Default::default()),
                _ => Page::Project(Default::default()),
            });
        } else {
            m.notice = Some(error);
        }
    }

    pub(super) fn refresh_after_history(&mut self, w: &mut Workspace, sim: &mut impl Host) {
        let list = match self.manager_mut().page {
            Page::Repositories(_) => List::Repositories,
            Page::Browse(_) | Page::Deletion { .. } => List::Browse,
            _ => List::Project,
        };
        let notice = tr("The project changed. The library list was refreshed.").into();
        self.refresh_manager(list, Some(notice), w, sim);
    }

    pub(in crate::files) fn refresh_manager(
        &mut self,
        list: List,
        notice: Option<String>,
        w: &mut Workspace,
        sim: &mut impl Host,
    ) {
        let m = self.manager_mut();
        m.stamp.revision = w.document_revision();
        m.stamp.scan_token += 1;
        let stamp = m.stamp;
        if notice.is_some() {
            m.notice = notice;
        }
        m.scan_error = None;
        m.busy = Some(Busy::Scanning);
        match list {
            List::Project if !matches!(m.page, Page::Project(_)) => {
                m.show(Page::Project(Default::default()))
            }
            List::Browse if !matches!(m.page, Page::Browse(_)) => {
                m.show(Page::Browse(Default::default()))
            }
            List::Repositories if !matches!(m.page, Page::Repositories(_)) => {
                m.show(Page::Repositories(Default::default()))
            }
            _ => {}
        }
        let manifest = m.manifest.clone();
        let browse = !matches!(list, List::Project);
        let sync_plugins = self.active_epoch != self.store_epoch
            || self.active_sources != Dependencies::capture(w.project());
        let project = (!browse || sync_plugins).then(|| w.project().clone());
        let document = self.storage.path.clone();
        let library_base = self.storage.library_base.clone();
        self.schedule(
            w,
            sim,
            Resume::Manager(stamp, Busy::Scanning),
            move |mut sources, cancel| {
                let base = plugins::base(document.as_deref());
                sources.paths.project_dir = library_base;
                let result = if browse {
                    let store = sources
                        .paths
                        .managed_store(std::mem::take(&mut sources.protected));
                    // Remote badges only describe modules in this user's store.
                    let mut browse_paths = if matches!(list, List::Repositories) {
                        LibrarySearchPaths {
                            user_dir: sources
                                .paths
                                .user_dir
                                .clone()
                                .filter(|_| manifest.is_some()),
                            ..Default::default()
                        }
                    } else {
                        sources.paths.clone()
                    };
                    browse_paths.legacy_fallback_dir = None;
                    let discovery = libraries::discover(&browse_paths);
                    let error = discovery
                        .error
                        .map(|(p, e)| format!("{} · {e}", p.display()));
                    let mut rows = vec![];
                    for file in discovery.files {
                        cancel.check()?;
                        if matches!(list, List::Repositories) && !Mode::Plugin.accepts(&file.path) {
                            continue;
                        }
                        rows.push(index::discover(
                            stamp,
                            file,
                            &sources.loader,
                            store.as_ref(),
                        ));
                    }
                    let available = project
                        .as_ref()
                        .map(|p| sources.available(p, sources.paths.project_dir.clone(), cancel))
                        .transpose()?;
                    let resolution = project
                        .map(|p| sources.resolve(&p, base, vec![], cancel).map(Box::new))
                        .transpose()?;
                    Outcome::Show {
                        page: if matches!(list, List::Repositories) {
                            repository::page(stamp, manifest.as_deref(), &rows)
                        } else {
                            Page::Browse(rows.into())
                        },
                        resolution,
                        available,
                        error,
                    }
                } else {
                    let project = project.expect("project scan");
                    let mut rows = vec![];
                    for source in &project.circuit_libraries {
                        cancel.check()?;
                        rows.push(index::circuit(stamp, source, &project, &sources.paths));
                    }
                    let resolution = sources.resolve(&project, base, vec![], cancel)?;
                    for row in &resolution.rows {
                        cancel.check()?;
                        rows.push(index::plugin(stamp, row));
                    }
                    let available = rows
                        .iter()
                        .filter(|r| r.kind == Kind::Circuit && r.status != Status::Offline)
                        .map(|r| r.id.clone())
                        .collect();
                    Outcome::Show {
                        page: Page::Project(rows.into()),
                        resolution: sync_plugins.then(|| Box::new(resolution)),
                        available: Some(available),
                        error: None,
                    }
                };
                Ok(Prepared::Manager(result))
            },
        );
    }

    fn library_picker(&mut self, op: Op, mode: Mode) {
        let Some(Dialog::Libraries(manager)) = self.dialog.take() else {
            unreachable!()
        };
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
        let enabled = manager.enabled(op);
        self.dialog = Some(Dialog::Libraries(manager));
        if !enabled {
            return;
        }
        if let Err(error) = self.manager_action(op, pick, w, sim) {
            self.manager_error(tr(&error).into());
        }
    }

    fn manager_action(
        &mut self,
        op: Op,
        pick: Option<PathBuf>,
        w: &mut Workspace,
        sim: &mut impl Host,
    ) -> Result<(), String> {
        if matches!(op, Op::ClearSearch | Op::ClearMatches) {
            self.manager_mut().search("");
            return Ok(());
        }
        let base = self.storage.library_base.clone();
        let document = self.storage.path.clone();
        let m = self.manager_mut();
        if m.stamp.revision != w.document_revision() {
            return Err("The project changed. Reopen Manage Libraries.".into());
        }
        if let Some(token) = op.row() {
            let valid = match &m.page {
                Page::Project(rows) => m
                    .unique(token, rows, |r| r.token)
                    .is_some_and(|row| row.actions().any(|a| a == op)),
                Page::Browse(rows) => m
                    .unique(token, rows, |r| r.token)
                    .is_some_and(|row| row.actions().any(|a| a == op)),
                Page::Repositories(_) => matches!(op, Op::Download(_)) && m.enabled(op),
                Page::Deletion {
                    token: reviewed, ..
                } => token == *reviewed && m.deletion_row().is_some() && m.enabled(op),
                Page::Removal {
                    token: reviewed, ..
                } => token == *reviewed && m.removal_row().is_some() && m.enabled(op),
                Page::Preview { .. } => false,
            };
            if !valid {
                return Err(CHANGED.into());
            }
            if matches!(
                op,
                Op::Remove(_)
                    | Op::ConfirmRemove(_)
                    | Op::Detach(_)
                    | Op::Delete(_)
                    | Op::ConfirmDelete(_)
            ) {
                w.commands().finish_edit();
                if m.stamp.revision != w.document_revision() {
                    return Err("The project changed. Reopen Manage Libraries.".into());
                }
            }
            if m.list_key().is_some() {
                m.select(op);
            }
        }
        // Relink from a blocked plugin returns to the same project list.
        if let Page::Removal { rows, .. } = &m.page
            && matches!(op, Op::Relink(_))
        {
            m.show(Page::Project(rows.clone()));
        }
        match (&m.page, op) {
            (_, Op::Repositories) => {
                m.notice = None;
                self.refresh_manager(List::Repositories, None, w, sim);
            }
            (Page::Repositories(_), Op::ChooseRepository(i)) => {
                let reference = m.repositories.get(i).ok_or(CHANGED)?.clone();
                m.set_reference(&reference);
                m.select(op);
            }
            (Page::Repositories(_), Op::Fetch | Op::Download(_)) => {
                self.start_repository(op, w)?;
            }
            (Page::Repositories(_), Op::CancelRemote) => {
                m.remote_serial += 1;
                m.busy = None;
                m.progress = None;
                m.notice = Some(tr("Cancelled").into());
                self.loading.remote.cancel();
            }
            (_, Op::Next | Op::Previous) => m.turn(op == Op::Next),
            (_, Op::Project | Op::Check | Op::Browse) => {
                if op == Op::Check {
                    m.select(op);
                }
                self.refresh_manager(
                    if op == Op::Browse {
                        List::Browse
                    } else {
                        List::Project
                    },
                    None,
                    w,
                    sim,
                )
            }
            (Page::Browse(_), Op::Delete(token))
            | (Page::Deletion { .. }, Op::ConfirmDelete(token)) => {
                self.review_deletion(token, w, sim)?;
            }
            (Page::Browse(_), Op::Install) => {
                m.select(op);
                let Some(path) = pick else {
                    self.library_picker(op, Mode::InstallLibrary);
                    return Ok(());
                };
                let resume = self.begin_manager(Busy::Installing);
                self.schedule(w, sim, resume, move |sources, _| {
                    let dir = sources.paths.user_dir.ok_or_else(|| {
                        tr("User configuration directory is unavailable.").to_owned()
                    })?;
                    let notice = match crate::install_library_file(&path, &dir, false) {
                        Ok(r) if r.changed => tf!("Library installed at {}", r.path.display()),
                        Ok(r) => tf!("Already installed at {}", r.path.display()),
                        Err(InstallError::Conflict(path)) => {
                            return Err(tf!(
                                "A different library already exists at {}.",
                                path.display()
                            ));
                        }
                        Err(e) => {
                            return Err(tf!("Could not install library. {}", tr(&e.to_string())));
                        }
                    };
                    Ok(Prepared::Manager(Outcome::StoreChanged(notice)))
                });
            }
            (Page::Browse(rows), Op::Add(token)) => {
                let row = m.unique(token, rows, |r| r.token).ok_or(CHANGED)?;
                let path = row.path.clone();
                let digest = row.digest.clone();
                if row.kind == Kind::Plugin {
                    let notice = tf!("Added {} to project.", row.title);
                    self.load_plugin_checked(path, Some(digest), Some(notice), w, sim);
                } else {
                    let resume = self.begin_manager(Busy::Preparing);
                    self.schedule(w, sim, resume, move |_, _| {
                        let base = base.unwrap_or_else(|| plugins::base(document.as_deref()));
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
            (Page::Project(rows), Op::Relink(token)) => {
                let row = m.unique(token, rows, |r| r.token).ok_or(CHANGED)?;
                let Some(path) = pick else {
                    let mode = if row.kind == Kind::Plugin {
                        Mode::Plugin
                    } else {
                        Mode::NativeLibrary
                    };
                    self.library_picker(op, mode);
                    return Ok(());
                };
                if row.kind == Kind::Plugin {
                    let (id, version) = (row.id.clone(), row.version.clone());
                    let mut project = w.project().clone();
                    let resume = self.begin_manager(Busy::Preparing);
                    self.schedule(w, sim, resume, move |sources, cancel| {
                        let base = plugins::base(document.as_deref());
                        let mut resolution = sources.resolve(&project, base, vec![], cancel)?;
                        let i = resolution
                            .rows
                            .iter()
                            .position(|r| r.source.plugin == id && r.source.version == version)
                            .ok_or(CHANGED)?;
                        resolution.rows[i].location = path.to_string_lossy().into_owned();
                        resolution.recheck(Some(i), cancel);
                        let checked = &resolution.rows[i];
                        let path = checked.found.as_deref().ok_or_else(|| {
                            checked.error.clone().unwrap_or_else(|| tr(CHANGED).into())
                        })?;
                        let source = plugins::located(&id, &version, path, &resolution.base);
                        if let Some(old) = project
                            .plugin_sources
                            .iter_mut()
                            .find(|s| s.plugin == id && s.version == version)
                        {
                            *old = source;
                        } else {
                            project.plugin_sources.push(source);
                        }
                        project.validate()?;
                        Ok(Prepared::Manager(Outcome::Plugin(
                            Box::new(resolution),
                            project.plugin_sources,
                            id,
                        )))
                    });
                    return Ok(());
                }
                let mut source = w
                    .project()
                    .circuit_libraries
                    .iter()
                    .find(|s| s.id == row.id)
                    .cloned()
                    .ok_or(CHANGED)?;
                let identities: Vec<_> = w
                    .project()
                    .circuits
                    .iter()
                    .filter_map(|c| c.library_origin.as_ref())
                    .filter(|o| o.library_id == source.id && !o.transitive)
                    .map(|o| o.source_circuit_agent_id.clone())
                    .collect();
                let resume = self.begin_manager(Busy::Preparing);
                self.schedule(w, sim, resume, move |_, _| {
                    let base = base.unwrap_or_else(|| plugins::base(document.as_deref()));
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
            (Page::Project(rows), Op::Remove(token)) => {
                let row = m.unique(token, rows, |r| r.token).ok_or(CHANGED)?;
                let impact = w.inspect_library_removal(row)?;
                m.notice = None;
                m.show(Page::Removal {
                    token,
                    rows: rows.clone(),
                    impact: impact.into(),
                });
            }
            (Page::Removal { impact, .. }, Op::ConfirmRemove(_)) => {
                let row = m.removal_row().ok_or(CHANGED)?;
                // The retained impact is for presentation only. The editor
                // checks the live graph again after finishing pending edits.
                w.remove_project_library(impact)?;
                let notice = tf!("Removed {} from this project.", row.name);
                self.refresh_manager(List::Project, Some(notice), w, sim);
            }
            (Page::Project(rows) | Page::Removal { rows, .. }, Op::Detach(token)) => {
                let row = m.unique(token, rows, |r| r.token).ok_or(CHANGED)?;
                if let Page::Removal { impact, .. } = &m.page
                    && w.inspect_library_removal(row)? != **impact
                {
                    return Err(CHANGED.into());
                }
                w.editor.detach_library(&row.id)?;
                let notice = tf!("Detached {}.", row.name);
                self.refresh_manager(List::Project, Some(notice), w, sim);
            }
            (Page::Project(rows), Op::Preview(token)) => {
                let row = m.unique(token, rows, |r| r.token).ok_or(CHANGED)?;
                let id = row.id.clone();
                let digest = row.resolved_digest.clone().ok_or(CHANGED)?;
                self.review(&id, digest, false, w, sim)?;
            }
            (Page::Preview { id, digest, .. }, Op::Apply) => {
                let (id, digest) = (id.clone(), digest.clone());
                self.review(&id, digest, true, w, sim)?;
            }
            _ => return Err(CHANGED.into()),
        }
        Ok(())
    }

    fn review(
        &mut self,
        id: &str,
        expected: String,
        apply: bool,
        w: &mut Workspace,
        sim: &mut impl Host,
    ) -> Result<(), String> {
        let source = w
            .project()
            .circuit_libraries
            .iter()
            .find(|s| s.id == id)
            .cloned()
            .ok_or(CHANGED)?;
        let base = self.storage.library_base.clone();
        let resume = self.begin_manager(Busy::Preparing);
        self.schedule(w, sim, resume, move |mut sources, _| {
            sources.paths.project_dir = base;
            let hit = resolve_circuit_library(&source, &sources.paths)
                .map_err(|_| tr(OFFLINE).to_owned())?;
            if expected != hit.sha256 {
                return Err(tr(CHANGED).into());
            }
            Ok(Prepared::Manager(Outcome::Review(
                source,
                Box::new(hit),
                apply,
            )))
        });
        Ok(())
    }

    pub(super) fn finish_manager(
        &mut self,
        result: Outcome,
        w: &mut Workspace,
        sim: &mut impl Host,
    ) -> Result<(), String> {
        match result {
            Outcome::Show {
                page,
                resolution,
                available,
                error,
            } => {
                if let Some(resolution) = resolution {
                    self.activate_plugins(&resolution, w, sim);
                }
                if let Some(available) = available {
                    w.host.available_libraries = available;
                }
                let m = self.manager_mut();
                m.busy = None;
                m.scan_error = error;
                m.show(page);
            }
            Outcome::StoreChanged(notice) => {
                self.store_epoch += 1;
                self.refresh_manager(List::Browse, Some(notice), w, sim);
            }
            Outcome::Import(source, project) => {
                let id = source.id.clone();
                let name = source.name.clone();
                w.editor.import_circuit_library(source, &project, &[])?;
                w.host.available_libraries.insert(id);
                self.refresh_manager(
                    List::Browse,
                    Some(tf!("Added {} to project.", name)),
                    w,
                    sim,
                );
            }
            Outcome::Plugin(resolution, sources, name) => {
                w.set_plugin_sources(sources);
                self.activate_plugins(&resolution, w, sim);
                self.refresh_manager(List::Project, Some(tf!("Relinked {}.", name)), w, sim);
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
                self.refresh_manager(List::Project, Some(tf!("Relinked {}.", name)), w, sim);
            }
            Outcome::Review(source, hit, apply) => {
                if apply {
                    w.editor
                        .apply_library_update(&source.id, &hit.project, &hit.sha256, true)
                        .map_err(|e| e.to_string())?;
                    self.refresh_manager(
                        List::Project,
                        Some(tf!("Updated {}.", source.name)),
                        w,
                        sim,
                    );
                } else {
                    let diff =
                        w.editor
                            .preview_library_update(&source.id, &hit.project, &hit.sha256)?;
                    if diff.status == LibraryStatus::Synced {
                        return Err(CHANGED.into());
                    }
                    let m = self.manager_mut();
                    m.busy = None;
                    m.show(Page::Preview {
                        id: source.id,
                        name: source.name,
                        digest: hit.sha256,
                        diff: diff.into(),
                    });
                }
            }
        }
        Ok(())
    }
}
