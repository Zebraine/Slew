//! File preparation owns its inputs. Only the foreground commit changes the
//! editor, active registry, recent paths, recovery ownership or simulation.
mod bundle;
pub(super) use bundle::Transfer;
mod libraries;
use super::*;
use crate::dialogs::libraries::{Busy, Stamp};
use crate::{
    background::{Cancellation, LatestWorker},
    plugins,
    preferences::recent,
    recovery::Autosave,
};
pub(super) use libraries::List;
use slew_core::{LibraryImport, Project, plugin::PluginSource};
use slew_editor::i18n::with_language;
use slew_file::libraries::LibrarySearchPaths;
use slew_plugin::Registry;

#[derive(Default)]
pub(super) struct Loading {
    worker: Option<LatestWorker<Result<Prepared, String>>>,
    pending: Option<(u64, Resume)>,
    session_id: u64,
    remote: libraries::repository::Jobs,
    // Exactly one of cancellation and the final rename may win this gate.
    delete_gate: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

// Preserve the continuation of a cancelled recovery or dependency dialog.
enum Resume {
    Manager(Stamp, Busy),
    Refresh,
    None,
    Recovery(Option<PathBuf>),
    Warnings(Vec<String>),
}

struct Document {
    available: std::collections::BTreeSet<String>,
    storage: Storage,
    project: Project,
    resolution: Resolution,
}

struct OpenError {
    message: String,
    remove_recent: Option<PathBuf>,
}
enum Opened {
    Project(Box<Document>),
    Bundle(Box<Transfer>),
}
type OpenResult = Result<Opened, OpenError>;

enum Prepared {
    Startup(Box<Autosave>, Option<PathBuf>, Option<OpenResult>),
    Open(OpenResult),
    Exported(PathBuf, Vec<u8>),
    Source(String, Option<PathBuf>),
    Manager(libraries::Outcome),
    Recovered(Box<Autosave>, Box<Document>),
    Library(PathBuf, Box<LibraryImport>, Resolution),
    Plugin(PathBuf, Registry, Vec<PluginSource>, Option<String>),
    Repair(Resolution),
    Refresh(Resolution, std::collections::BTreeSet<String>),
    Checked(Box<Resolution>, bool),
}

struct Sources {
    loader: PluginLoader,
    paths: LibrarySearchPaths,
    protected: Vec<PathBuf>,
}

impl Sources {
    fn resolve(
        self,
        project: &Project,
        base: PathBuf,
        warnings: Vec<String>,
        cancel: &Cancellation,
    ) -> Result<Resolution, String> {
        cancel.check()?;
        let resolution =
            Resolution::prepare(self.loader, project, base, self.paths, warnings, cancel);
        cancel.check()?;
        Ok(resolution)
    }

    fn available(
        &self,
        project: &Project,
        library_base: Option<PathBuf>,
        cancel: &Cancellation,
    ) -> Result<std::collections::BTreeSet<String>, String> {
        let mut paths = self.paths.clone();
        paths.project_dir = library_base;
        let mut available = std::collections::BTreeSet::new();
        for source in &project.circuit_libraries {
            cancel.check()?;
            if slew_file::libraries::resolve_circuit_library(source, &paths).is_ok() {
                available.insert(source.id.clone());
            }
        }
        Ok(available)
    }

    fn document(
        self,
        storage: Storage,
        project: Project,
        warnings: Vec<String>,
        cancel: &Cancellation,
    ) -> Result<Box<Document>, String> {
        let available = self.available(&project, storage.library_base.clone(), cancel)?;
        let resolution = self.resolve(
            &project,
            plugins::base(storage.path.as_deref()),
            warnings,
            cancel,
        )?;
        Ok(Box::new(Document {
            available,
            storage,
            project,
            resolution,
        }))
    }

    fn open(
        self,
        path: PathBuf,
        reopen: bool,
        autosave: &Autosave,
        cancel: &Cancellation,
    ) -> OpenResult {
        if Mode::ImportBundle.accepts(&path) {
            return Transfer::inspect(&path, &self.loader, cancel)
                .map(Opened::Bundle)
                .map_err(|message| OpenError {
                    message,
                    remove_recent: None,
                });
        }
        let mut storage = Storage::new();
        let target = storage::destination(&path);
        if target
            .as_ref()
            .is_ok_and(|target| autosave.reserved(target))
        {
            return Err(OpenError {
                message: tr("Open the snapshot through recovery.").into(),
                remove_recent: reopen.then_some(path),
            });
        }
        let prepared = target
            .and_then(|target| storage.prepare(target, cancel))
            .and_then(|(project, warnings)| self.document(storage, project, warnings, cancel));
        prepared.map(Opened::Project).map_err(|error| {
            let remove = reopen || matches!(path.try_exists(), Ok(false));
            OpenError {
                message: format!("{}\n\n{}", path.display(), tr(&error)),
                remove_recent: remove.then_some(path),
            }
        })
    }
}

impl Workspace {
    pub fn library_paths(&self) -> LibrarySearchPaths {
        let config_dir = self.host.config_dir.as_deref();
        LibrarySearchPaths {
            user_dir: config_dir.map(|dir| dir.join("libraries")),
            extra_dirs: self
                .host
                .libraries
                .directories
                .iter()
                .map(|path| config_dir.unwrap_or(Path::new("")).join(path))
                .collect(),
            legacy_fallback_dir: self.host.fallback_directory.clone(),
            ..LibrarySearchPaths::bundled()
        }
    }
}

impl Files {
    pub(crate) fn set_repository_wake(&mut self, wake: std::sync::Arc<dyn Fn() + Send + Sync>) {
        self.loading.remote.wake = Some(wake);
    }

    pub fn enable_loading(&mut self, wake: impl Fn() + Send + 'static) -> std::io::Result<()> {
        self.loading.worker = Some(LatestWorker::new("slew-file-load", wake)?);
        Ok(())
    }

    pub fn loading(&self) -> bool {
        self.loading.pending.is_some() || self.loading.remote.active()
    }

    pub(super) fn refreshing_sources(&self) -> bool {
        matches!(self.loading.pending, Some((_, Resume::Refresh)))
    }

    pub fn load_ready(&self) -> bool {
        self.loading
            .worker
            .as_ref()
            .is_some_and(LatestWorker::ready)
            || self.loading.remote.ready()
    }

    // A publication may already have succeeded. Only scans can be replaced
    // while their dialog is mounted, including after the worker has woken us.
    pub(super) fn mutation_pending(&self) -> bool {
        matches!(
            self.loading.pending,
            Some((
                _,
                Resume::Manager(_, Busy::Preparing | Busy::Installing | Busy::Deleting)
            ))
        )
    }
    pub(super) fn cancel_deletion(&mut self) -> bool {
        if self
            .loading
            .delete_gate
            .as_ref()
            .is_some_and(|gate| gate.swap(true, std::sync::atomic::Ordering::AcqRel))
        {
            return false;
        }
        if matches!(
            self.loading.pending,
            Some((_, Resume::Manager(_, Busy::Deleting | Busy::Inspecting)))
        ) {
            if let Some(worker) = &self.loading.worker {
                worker.cancel();
            }
            self.loading.delete_gate = None;
            self.loading.pending = None;
        }
        true
    }
    pub fn cancel_load(&mut self) {
        if self.loading.remote.active() {
            self.loading.remote.cancel();
            self.dialog = None;
        }
        if self.loading.delete_gate.is_some() && self.cancel_deletion() {
            self.dialog = None;
            return;
        }
        if self.mutation_pending() {
            return;
        }

        if let Some(worker) = &self.loading.worker {
            worker.cancel();
        }
        if let Some((_, resume)) = self.loading.pending.take() {
            match resume {
                Resume::None | Resume::Refresh => {}
                Resume::Manager(..) => self.dialog = None,
                Resume::Recovery(cli) => self.prompt_recovery(cli),
                Resume::Warnings(warnings) => self.import_warnings(warnings),
            }
        }
    }

    pub fn shutdown_loading(&mut self) {
        self.cancel_load();
        self.loading.remote = Default::default();
        self.loading.worker = None;
    }

    fn schedule(
        &mut self,
        workspace: &mut Workspace,
        _sim: &mut impl Host,
        resume: Resume,
        prepare: impl FnOnce(Sources, &Cancellation) -> Result<Prepared, String> + Send + 'static,
    ) -> bool {
        if self.mutation_pending() {
            return false;
        }
        let sources = Sources {
            loader: self.loader.clone(),
            paths: workspace.library_paths(),
            protected: [
                self.storage.path.clone(),
                self.storage.protected.clone(),
                self.storage
                    .path
                    .as_deref()
                    .and_then(Path::parent)
                    .map(Path::to_owned),
                self.autosave.directory(),
            ]
            .into_iter()
            .flatten()
            .collect(),
        };
        let language = workspace.language();
        let run = move |cancel: &Cancellation| with_language(language, || prepare(sources, cancel));
        self.loading.pending = Some((workspace.document_revision(), resume));
        #[cfg(any(test, feature = "test-support"))]
        if self.loading.worker.is_none() {
            // Existing transaction tests run the same preparation and commit inline.
            return self.commit_load(run(&Default::default()), workspace, _sim);
        }
        self.loading
            .worker
            .as_mut()
            .expect("file worker initialized")
            .submit(run);
        true
    }

    pub fn receive_load(&mut self, workspace: &mut Workspace, sim: &mut impl Host) -> bool {
        if self.receive_repository(workspace, sim) {
            return true;
        }
        if let Some((revision, Resume::Manager(_, Busy::Deleting | Busy::Inspecting))) =
            &self.loading.pending
            && *revision != workspace.document_revision()
            && self.cancel_deletion()
        {
            self.refresh_after_history(workspace, sim);
            return true;
        }
        if self
            .loading
            .pending
            .as_ref()
            .is_some_and(|(revision, resume)| {
                *revision != workspace.document_revision()
                    && !matches!(
                        resume,
                        Resume::Manager(_, Busy::Installing | Busy::Deleting)
                    )
            })
        {
            if workspace.editor.session.checkpoint() != workspace.document_revision()
                && let Some(Dialog::Libraries(m)) = &self.dialog
                && m.busy == Some(Busy::Scanning)
            {
                // A restored checkpoint supersedes the running scan. Keep
                // the same session and reject the superseded worker result.
                self.refresh_after_history(workspace, sim);
                return true;
            }
            if self.mutation_pending() {
                // A prepared document edit has no side effects before commit.
                self.loading.pending = None;
                self.dialog = None;
            }
            self.cancel_load();
            return true;
        }
        let Some(result) = self.loading.worker.as_ref().and_then(LatestWorker::take) else {
            return false;
        };
        let result = result.unwrap_or_else(|_| Err(tr("File operation failed").into()));
        self.commit_load(result, workspace, sim);
        true
    }

    fn prompt_recovery(&mut self, cli: Option<PathBuf>) {
        self.dialog = Some(Dialog::Recovery {
            cli,
            view: self.autosave.view(),
        });
    }

    fn commit_load(
        &mut self,
        result: Result<Prepared, String>,
        workspace: &mut Workspace,
        sim: &mut impl Host,
    ) -> bool {
        self.loading.delete_gate = None;
        let Some((_, resume)) = self.loading.pending.take() else {
            return false;
        };
        if let Resume::Manager(stamp, phase) = resume
            && !matches!(&self.dialog,Some(Dialog::Libraries(m)) if m.stamp == stamp && m.busy == Some(phase))
        {
            return false;
        }
        match result {
            Err(error) => {
                if matches!(resume, Resume::Manager(..)) {
                    self.manager_error(error);
                } else if let Resume::Recovery(cli) = resume {
                    self.autosave.report(error);
                    self.prompt_recovery(cli);
                } else {
                    self.error(error);
                }
                return false;
            }
            Ok(Prepared::Startup(autosave, cli, opened)) => {
                self.autosave = *autosave;
                if self.autosave.pending() {
                    self.prompt_recovery(cli);
                } else if let Some(result) = opened {
                    return self.commit_open(result, workspace, sim);
                }
            }
            Ok(Prepared::Exported(path, bytes)) => self.publish_export(path, &bytes),
            Ok(Prepared::Manager(result)) => {
                if let Err(e) = self.finish_manager(result, workspace, sim) {
                    self.manager_error(tr(&e).into());
                    return false;
                }
            }
            Ok(Prepared::Source(id, path)) => {
                if let Some(path) = path {
                    workspace.host.available_libraries.insert(id);
                    self.navigate(NextDocument::Recent(path), workspace, sim);
                } else {
                    workspace.host.available_libraries.remove(&id);
                    self.error(tr("The library source is offline. The embedded circuits are still available.").into());
                }
            }
            Ok(Prepared::Open(result)) => return self.commit_open(result, workspace, sim),
            Ok(Prepared::Recovered(autosave, document)) => {
                self.autosave = *autosave;
                self.install(*document, true, workspace, sim);
            }
            Ok(Prepared::Library(path, import, resolution)) => {
                workspace.apply_library_import(*import);
                self.finish_resolution(resolution, false, workspace, sim);
                self.remember_parent(&path);
            }
            Ok(Prepared::Plugin(path, registry, sources, reopen_notice)) => {
                self.plugins = registry;
                let added = sources.last().expect("appended plugin source");
                self.active_paths.insert(
                    (added.plugin.clone(), added.version.clone()),
                    PathBuf::from(&added.path),
                );
                workspace.set_plugin_sources(sources);
                self.active_sources = Dependencies::capture(workspace.project());
                self.checked_revision = Some(workspace.document_revision());
                workspace.libraries = self.plugins.libraries().collect();
                sim.set_plugins(self.plugins.clone());
                self.remember_parent(&path);
                if let Some(notice) = reopen_notice {
                    self.refresh_manager(List::Browse, Some(notice), workspace, sim);
                }
            }
            Ok(Prepared::Refresh(resolution, available)) => {
                workspace.host.available_libraries = available;
                self.finish_resolution(resolution, false, workspace, sim)
            }
            Ok(Prepared::Repair(resolution)) => {
                self.finish_resolution(resolution, true, workspace, sim)
            }
            Ok(Prepared::Checked(resolution, confirm)) => {
                if confirm {
                    workspace.set_plugin_sources(
                        resolution.sources(&workspace.project().plugin_sources),
                    );
                    self.activate_plugins(&resolution, workspace, sim);
                    self.import_warnings(resolution.warnings);
                } else {
                    self.dialog = Some(Dialog::Plugins(resolution));
                }
            }
        }
        true
    }

    fn remember_parent(&mut self, path: &Path) {
        if let Some(parent) = path.parent() {
            self.directory = parent.into();
        }
    }

    fn commit_open(
        &mut self,
        result: OpenResult,
        workspace: &mut Workspace,
        sim: &mut impl Host,
    ) -> bool {
        match result {
            Ok(Opened::Bundle(transfer)) => {
                self.dialog = Some(Dialog::Bundle(transfer));
                true
            }
            Ok(Opened::Project(document)) => {
                self.autosave.finish_document();
                recent::record(
                    workspace,
                    document.storage.path.as_deref().expect("loaded path"),
                );
                self.install(*document, false, workspace, sim);
                true
            }
            Err(error) => {
                if let Some(path) = error.remove_recent {
                    recent::remove(workspace, &path);
                }
                self.error(error.message);
                false
            }
        }
    }

    fn install(
        &mut self,
        document: Document,
        recovered: bool,
        workspace: &mut Workspace,
        sim: &mut impl Host,
    ) {
        if let Some(path) = &document.storage.path {
            self.remember_parent(path);
        }
        self.storage = document.storage;
        workspace.replace_project(document.project);
        workspace.host.available_libraries = document.available;
        if !recovered {
            self.storage.bind(workspace.editor.session.checkpoint());
        }
        sim.new_document();
        self.replaced = true;
        self.finish_resolution(document.resolution, false, workspace, sim);
    }

    fn startup_path(cli: Option<PathBuf>, workspace: &Workspace) -> Option<(PathBuf, bool)> {
        match cli {
            Some(path) => Some((path, false)),
            None if workspace.preferences().workspace.reopen_last => {
                workspace.recent().first().map(|p| (PathBuf::from(p), true))
            }
            None => None,
        }
    }

    pub fn startup(
        &mut self,
        cli: Option<PathBuf>,
        workspace: &mut Workspace,
        sim: &mut impl Host,
    ) {
        let directory = self.autosave.directory();
        let path = Self::startup_path(cli.clone(), workspace);
        self.schedule(workspace, sim, Resume::None, move |sources, cancel| {
            // Inspect the slot first. Even a damaged pair must veto CLI/reopen.
            let autosave = Box::new(Autosave::at(directory));
            cancel.check()?;
            let opened = if autosave.pending() {
                None
            } else {
                path.map(|(path, reopen)| sources.open(path, reopen, &autosave, cancel))
            };
            Ok(Prepared::Startup(autosave, cli, opened))
        });
    }

    pub(super) fn open_startup(
        &mut self,
        cli: Option<PathBuf>,
        workspace: &mut Workspace,
        sim: &mut impl Host,
    ) {
        if let Some((path, reopen)) = Self::startup_path(cli, workspace) {
            self.open(path, reopen, workspace, sim);
        }
    }

    pub fn load(&mut self, path: &Path, workspace: &mut Workspace, sim: &mut impl Host) -> bool {
        self.open(path.to_owned(), false, workspace, sim)
    }

    fn open(
        &mut self,
        path: PathBuf,
        reopen: bool,
        workspace: &mut Workspace,
        sim: &mut impl Host,
    ) -> bool {
        let reserved = Autosave::unobserved(self.autosave.directory());
        self.schedule(workspace, sim, Resume::None, move |sources, cancel| {
            Ok(Prepared::Open(
                sources.open(path, reopen, &reserved, cancel),
            ))
        })
    }

    pub(super) fn recover(
        &mut self,
        cli: Option<PathBuf>,
        workspace: &mut Workspace,
        sim: &mut impl Host,
    ) {
        let mut attempt = Box::new(self.autosave.attempt());
        self.schedule(
            workspace,
            sim,
            Resume::Recovery(cli),
            move |sources, cancel| {
                let mut storage = Storage::new();
                let project = attempt.recover(&mut storage)?;
                let document = sources.document(storage, project, vec![], cancel)?;
                Ok(Prepared::Recovered(attempt, document))
            },
        );
    }

    pub(super) fn open_library_source(&mut self, workspace: &mut Workspace, sim: &mut impl Host) {
        let Some(banner) = workspace.library_banner() else {
            return;
        };
        let source = workspace
            .project()
            .circuit_libraries
            .iter()
            .find(|s| s.id == banner.library_id)
            .unwrap()
            .clone();
        let base = self.storage.library_base.clone();
        self.schedule(workspace, sim, Resume::None, move |mut sources, _| {
            sources.paths.project_dir = base;
            let path = slew_file::libraries::resolve_circuit_library(&source, &sources.paths)
                .ok()
                .map(|hit| hit.path);
            Ok(Prepared::Source(source.id, path))
        });
    }

    // Check once per published revision. A history restore can change only
    // circuit sources or inferred plugin identities. Reuse the manager scan
    // when mounted, otherwise publish availability and registry together.
    pub(crate) fn sync_sources(&mut self, workspace: &mut Workspace, sim: &mut impl Host) {
        let revision = workspace.document_revision();
        if self.allow_close
            || self.checked_revision == Some(revision) && self.active_epoch == self.store_epoch
            || self.loading()
        {
            return;
        }
        if let Some(Dialog::Libraries(m)) = &self.dialog {
            if m.stamp.revision != revision {
                self.refresh_after_history(workspace, sim);
            }
            return;
        }
        if self.dialog.is_some() {
            return;
        }
        if self.active_epoch == self.store_epoch
            && self.active_sources == Dependencies::capture(workspace.project())
        {
            self.checked_revision = Some(revision);
            return;
        }
        let project = workspace.project().clone();
        let current = self.storage.path.clone();
        let library_base = self.storage.library_base.clone();
        self.schedule(workspace, sim, Resume::Refresh, move |sources, cancel| {
            let available = sources.available(&project, library_base, cancel)?;
            let resolution =
                sources.resolve(&project, plugins::base(current.as_deref()), vec![], cancel)?;
            Ok(Prepared::Refresh(resolution, available))
        });
    }

    pub(super) fn repair(&mut self, workspace: &mut Workspace, sim: &mut impl Host) {
        let project = workspace.project().clone();
        let current = self.storage.path.clone();
        self.schedule(workspace, sim, Resume::None, move |sources, cancel| {
            sources
                .resolve(&project, plugins::base(current.as_deref()), vec![], cancel)
                .map(Prepared::Repair)
        });
    }

    pub(super) fn check_plugins(
        &mut self,
        mut resolution: Box<Resolution>,
        index: Option<usize>,
        confirm: bool,
        workspace: &mut Workspace,
        sim: &mut impl Host,
    ) {
        self.schedule(
            workspace,
            sim,
            Resume::Warnings(resolution.warnings.clone()),
            move |_, cancel| {
                resolution.recheck(index, cancel);
                Ok(Prepared::Checked(resolution, confirm))
            },
        );
    }

    pub(super) fn import_library(
        &mut self,
        path: PathBuf,
        workspace: &mut Workspace,
        sim: &mut impl Host,
    ) {
        let project = workspace.project().clone();
        let current = self.storage.path.clone();
        self.schedule(workspace, sim, Resume::None, move |sources, cancel| {
            let import = crate::library_import::prepare(&path, &project, cancel)
                .map_err(|error| format!("{}\n\n{error}", path.display()))?;
            let resolution = sources.resolve(
                &import.project,
                plugins::base(current.as_deref()),
                vec![],
                cancel,
            )?;
            Ok(Prepared::Library(path, Box::new(import), resolution))
        });
    }

    pub(super) fn load_plugin(
        &mut self,
        path: PathBuf,
        workspace: &mut Workspace,
        sim: &mut impl Host,
    ) {
        self.load_plugin_checked(path, None, None, workspace, sim)
    }
    fn load_plugin_checked(
        &mut self,
        path: PathBuf,
        digest: Option<String>,
        reopen_notice: Option<String>,
        workspace: &mut Workspace,
        sim: &mut impl Host,
    ) {
        let mut project = workspace.project().clone();
        let mut registry = self.plugins.clone();
        let current = self.storage.path.clone();
        let resume = if reopen_notice.is_some() {
            self.begin_manager(Busy::Preparing)
        } else {
            Resume::None
        };
        self.schedule(workspace, sim, resume, move |sources, cancel| {
            let prepare = move |path: &Path| {
                let bytes = storage::read_file(path, "Choose a regular .wasm file.")?;
                cancel.check()?;
                if digest.is_some_and(|d| d != slew_file::libraries::sha256(&bytes)) {
                    return Err(
                        tr("The library changed. Check updates and review it again.").into(),
                    );
                }
                let plugin = sources.loader.load(&bytes)?;
                cancel.check()?;
                let manifest = plugin.manifest();
                for c in project
                    .circuits
                    .iter()
                    .flat_map(|d| &d.circuit.components)
                    .filter_map(|c| c.plugin.as_ref())
                    .filter(|c| c.plugin == manifest.id && c.version == manifest.version)
                {
                    plugin.check_component(c)?;
                }
                let absolute = path.canonicalize().map_err(|e| e.to_string())?;
                let source = plugins::located(
                    &manifest.id,
                    &manifest.version,
                    &absolute,
                    &plugins::base(current.as_deref()),
                );
                project
                    .plugin_sources
                    .retain(|s| s.plugin != source.plugin || s.version != source.version);
                project.plugin_sources.push(source);
                project.validate()?;
                registry.insert(plugin)?;
                Ok::<_, String>(Prepared::Plugin(
                    path.to_owned(),
                    registry,
                    project.plugin_sources,
                    reopen_notice,
                ))
            };
            prepare(&path).map_err(|error| format!("{}\n\n{error}", path.display()))
        });
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Files {
    pub(crate) fn block_preparation(
        &mut self,
        model: &mut Workspace,
        sim: &mut impl Host,
        started: std::sync::mpsc::Sender<std::thread::ThreadId>,
        finished: std::sync::mpsc::Sender<()>,
    ) {
        self.schedule(model, sim, Resume::None, move |_, cancel| {
            started.send(std::thread::current().id()).unwrap();
            crate::test_support::wait_until(|| cancel.is_cancelled());
            finished.send(()).unwrap();
            Err("cancelled".into())
        });
    }
    pub(crate) fn loader_stopped(&self) -> bool {
        self.loading.worker.is_none()
    }
}
