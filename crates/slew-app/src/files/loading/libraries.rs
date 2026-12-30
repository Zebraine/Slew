mod batch;
mod index;
pub(super) mod repository;
use super::*;
use crate::dialogs::libraries::{
    Available, Busy, Change, Downloads, Guard, Identity, Kind, Manager, Op, Origin, Page,
    PendingChanges, Remote, Repository, RowToken, Stamp, Status,
};
use slew_core::CircuitLibrarySource;
use slew_editor::libraries::{LibraryStatus, preview_library_update};
use slew_file::libraries::{self, InstallError, inspect_circuit_library, resolve_circuit_library};

const CHANGED: &str = "The library changed. Check updates and review it again.";
const OFFLINE: &str = "The library source is offline. The embedded circuits are still available.";

pub(super) enum Listing {
    Local(Page),
    Repositories(Vec<Repository>),
}

pub(super) enum Outcome {
    Show {
        listing: Listing,
        resolution: Option<Box<Resolution>>,
        available: Option<std::collections::BTreeSet<String>>,
        error: Option<String>,
    },
    Review(CircuitLibrarySource, Box<libraries::ResolvedCircuitLibrary>),
    Guard(Guard, Downloads),
    Commit(Box<batch::Commit>),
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

impl Page {
    pub(crate) fn browse(mut rows: Vec<Available>) -> Self {
        rows.sort_by_cached_key(|row| {
            let kind = match row.kind {
                Kind::Circuit => 0,
                Kind::Plugin => 1,
            };
            let origin = match row.authority.origin {
                Origin::Project => 0,
                Origin::UserStore => 1,
                Origin::ConfiguredDirectory => 2,
                Origin::Bundled => 3,
                Origin::SavedFallback => 4,
                Origin::LegacyFallback => 5,
            };
            (kind, origin, row.title.to_lowercase(), row.path.clone())
        });
        Self::Browse(rows.into())
    }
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
                Page::Repositories => Page::Repositories,
                _ => Page::Project(Default::default()),
            });
        } else {
            m.guard = None;
            m.verified.clear();
            m.error = Some(error);
        }
    }

    pub(super) fn refresh_after_history(&mut self, w: &mut Workspace, sim: &mut impl Host) {
        let m = self.manager_mut();
        m.guard = None;
        m.verified.clear();
        let list = match m.page {
            Page::Repositories => List::Repositories,
            Page::Browse(_) => List::Browse,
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
            List::Repositories if !matches!(m.page, Page::Repositories) => {
                m.show(Page::Repositories)
            }
            _ => {}
        }
        let repositories = matches!(list, List::Repositories).then(|| m.repositories.clone());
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
                    let mut browse_paths = if let Some(repos) = &repositories {
                        LibrarySearchPaths {
                            user_dir: sources
                                .paths
                                .user_dir
                                .clone()
                                .filter(|_| repos.iter().any(|r| r.manifest.is_some())),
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
                        listing: if let Some(mut repos) = repositories {
                            for (i, repo) in repos.iter_mut().enumerate() {
                                cancel.check()?;
                                if let Some(manifest) = &repo.manifest {
                                    repo.rows = repository::rows(stamp, i, manifest, &rows);
                                }
                            }
                            Listing::Repositories(repos)
                        } else {
                            Listing::Local(Page::browse(rows))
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
                        listing: Listing::Local(Page::Project(rows.into())),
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
        let m = self.manager_mut();
        m.generation += 1;
        if !matches!(
            op,
            Op::Browse | Op::Project | Op::Repositories | Op::Next | Op::Previous
        ) {
            m.error = None;
            m.notice = None;
        }
        if op == Op::DiscardClose {
            self.dialog = None;
            return Ok(());
        }
        if op == Op::Discard {
            m.pending = PendingChanges::default();
            return Ok(());
        }
        if op == Op::CancelRemote {
            m.cancel_remote();
            m.notice = Some(tr("Cancelled").into());
            self.loading.remote.cancel();
            return Ok(());
        }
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
                Page::Repositories => matches!(op, Op::Download(_) | Op::Stage(_)) && m.enabled(op),
                Page::Preview { .. } => false,
            };
            if !valid && !matches!(op, Op::Undo(_)) {
                return Err(CHANGED.into());
            }
            m.select(op);
        }
        match (&m.page, op) {
            (_, Op::Repositories) => {
                m.notice = None;
                self.refresh_manager(List::Repositories, None, w, sim);
            }
            (Page::Repositories, Op::ToggleRepository(i)) => {
                let repo = m.repositories.get_mut(i).ok_or(CHANGED)?;
                repo.expanded = !repo.expanded;
                let fetch = repo.expanded && repo.manifest.is_none() && !repo.busy;
                m.select(op);
                m.show(Page::Repositories);
                if fetch {
                    self.start_repository(Op::RefreshRepository(i), w)?;
                }
            }
            (Page::Repositories, Op::Fetch | Op::RefreshRepository(_)) => {
                self.start_repository(op, w)?;
            }
            (_, Op::Confirm | Op::Commit) => {
                w.commands().finish_edit();
                if m.stamp.revision != w.document_revision() {
                    return Err(CHANGED.into());
                }
                if op == Op::Confirm && !m.pending.downloads.is_empty() {
                    self.start_repository(op, w)?;
                } else {
                    let downloads = std::mem::take(&mut m.verified);
                    self.validate_changes(downloads, op == Op::Commit, w, sim)?;
                }
            }
            (Page::Repositories, Op::Download(token) | Op::Stage(token)) => {
                let row = m.repository_row(token).ok_or(CHANGED)?;
                let id = row.identity();
                let remote = row.remote.clone();
                let digest = remote.entry().sha256.clone();
                let path = if let Some(installed) = &row.installed
                    && !m.pending.deletions.contains_key(installed)
                {
                    let path = installed.clone();
                    m.pending.downloads.remove(&id);
                    path
                } else {
                    let dir = w
                        .library_paths()
                        .user_dir
                        .ok_or("User configuration directory is unavailable.")?;
                    let path = dir.join(&row.filename);
                    m.pending.downloads.insert(id.clone(), remote);
                    path
                };
                if matches!(op, Op::Stage(_))
                    || matches!(m.pending.project.get(&id), Some(Change::Remove))
                {
                    m.pending.bind(id, path, digest, w.project());
                }
            }
            (Page::Repositories, Op::Undo(token)) => {
                let row = m.repository_row(token).ok_or(CHANGED)?;
                let id = row.identity();
                let digest = row.remote.entry().sha256.clone();
                if matches!(m.pending.project.get(&id),Some(Change::Bind{digest: bound,..}) if *bound==digest)
                {
                    m.pending.project.remove(&id);
                }
                m.pending.downloads.remove(&id);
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
            (Page::Browse(_), Op::Install) => {
                m.select(op);
                let Some(path) = pick else {
                    self.library_picker(op, Mode::InstallLibrary);
                    return Ok(());
                };
                if !m.pending.installs.contains(&path) {
                    m.pending.installs.push(path);
                }
            }
            (Page::Browse(_), Op::UndoInstall(i)) => {
                m.pending.installs.remove(i);
            }
            (Page::Browse(rows), Op::Delete(token) | Op::Add(token) | Op::Undo(token)) => {
                let row = m.unique(token, rows, |r| r.token).ok_or(CHANGED)?;
                let path = row.path.clone();
                if matches!(op, Op::Undo(_)) && m.pending.deletions.remove(&path).is_some() {
                    return Ok(());
                }
                let id = row.identity.clone().ok_or(CHANGED)?;
                match op {
                    Op::Delete(_) => {
                        let entry = row.store_entry.clone().ok_or(CHANGED)?;
                        m.pending.deletions.insert(path, (entry, id));
                    }
                    Op::Add(_) => m.pending.bind(id, path, row.digest.clone(), w.project()),
                    _ => {
                        m.pending.project.remove(&id);
                    }
                }
            }
            (
                Page::Project(rows),
                Op::Relink(token) | Op::Detach(token) | Op::Remove(token) | Op::Undo(token),
            ) => {
                let row = m.unique(token, rows, |r| r.token).ok_or(CHANGED)?;
                let id = row.identity();
                let change = match op {
                    Op::Relink(_) => {
                        let Some(path) = pick else {
                            let mode = if row.kind == Kind::Plugin {
                                Mode::Plugin
                            } else {
                                Mode::NativeLibrary
                            };
                            self.library_picker(op, mode);
                            return Ok(());
                        };
                        Change::Relink(path)
                    }
                    Op::Remove(_) => Change::Remove,
                    Op::Detach(_) => Change::Detach,
                    _ => {
                        m.pending.project.remove(&id);
                        return Ok(());
                    }
                };
                m.pending.project.insert(id, change);
            }
            (Page::Project(rows), Op::Preview(token)) => {
                let row = m.unique(token, rows, |r| r.token).ok_or(CHANGED)?;
                let id = row.id.clone();
                let digest = row.resolved_digest.clone().ok_or(CHANGED)?;
                self.review(&id, digest, w, sim)?;
            }
            (Page::Preview { id, digest, .. }, Op::Apply) => {
                let (id, digest) = (id.clone(), digest.clone());
                m.pending
                    .project
                    .insert(Identity::Circuit(id), Change::Update(digest));
                self.refresh_manager(List::Project, None, w, sim);
            }
            _ => return Err(CHANGED.into()),
        }
        Ok(())
    }

    fn review(
        &mut self,
        id: &str,
        expected: String,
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
            Ok(Prepared::Manager(Outcome::Review(source, Box::new(hit))))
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
                listing,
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
                match listing {
                    Listing::Local(page) => m.show(page),
                    Listing::Repositories(repos) => {
                        m.repositories = repos;
                        m.show(Page::Repositories);
                    }
                }
            }
            Outcome::Guard(guard, downloads) => {
                let m = self.manager_mut();
                m.busy = None;
                m.guard = Some(guard);
                m.verified = downloads;
                m.generation += 1;
            }
            Outcome::Commit(commit) => {
                let batch::Commit {
                    project,
                    publication,
                    resolution,
                    available,
                } = *commit;
                w.commit_libraries(project);
                if let Some(store) = publication {
                    store.commit();
                    self.store_epoch += 1;
                }
                self.activate_plugins(&resolution, w, sim);
                w.host.available_libraries = available;
                let m = self.manager_mut();
                let count = m.pending_count();
                m.pending = Default::default();
                m.generation += 1;
                m.guard = None;
                let list = match m.page {
                    Page::Browse(_) => List::Browse,
                    Page::Repositories => List::Repositories,
                    _ => List::Project,
                };
                self.refresh_manager(
                    list,
                    Some(if count == 1 {
                        tr("Applied 1 library change.").into()
                    } else {
                        tf!("Applied {} library changes.", count)
                    }),
                    w,
                    sim,
                );
            }
            Outcome::Review(source, hit) => {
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
        Ok(())
    }
}

impl PendingChanges {
    fn bind(&mut self, id: Identity, path: PathBuf, digest: String, project: &Project) {
        let switch = match &id {
            Identity::Circuit(id) => project.circuit_libraries.iter().any(|s| &s.id == id),
            Identity::Plugin(id, version) => {
                project
                    .plugin_sources
                    .iter()
                    .any(|s| &s.plugin == id && &s.version == version)
                    || project
                        .circuits
                        .iter()
                        .flat_map(|d| &d.circuit.components)
                        .filter_map(|c| c.plugin.as_ref())
                        .any(|c| &c.plugin == id && &c.version == version)
            }
        };
        self.project.insert(
            id,
            Change::Bind {
                path,
                digest,
                switch,
            },
        );
    }
}
