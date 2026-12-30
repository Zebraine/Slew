//! File workflow: unsaved actions, protected imports and transactional saves.
mod dialog;
pub(crate) mod image;
mod loading;
mod settings;
#[cfg(test)]
mod tests;

use crate::dialogs::{Format, Mode, Picker, Response};
use crate::plugins::{Dependencies, PluginLoader, Resolution};
use crate::simulation::Host;
use crate::storage::{self, SaveMode, Storage};
use crate::workspace::{Workspace, WorkspaceExt};
use dialog::Dialog;
use slew_editor::{DocumentView, FileAction};
use slew_editor::{i18n::tr, tf};
use slew_file::ProjectFormat;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub(super) enum NextDocument {
    New,
    Browse,
    Recent(PathBuf),
    Close,
}

pub struct Files {
    loader: PluginLoader,
    loading: loading::Loading,
    pub plugins: slew_plugin::Registry,
    active_sources: Dependencies,
    active_paths: crate::plugins::Provenance,
    store_epoch: u64,
    active_epoch: u64,
    checked_revision: Option<u64>,
    pub storage: Storage,
    pub(crate) autosave: crate::recovery::Autosave,
    dialog: Option<Dialog>,
    after_save: Option<NextDocument>,
    pub directory: PathBuf,
    pub allow_close: bool,
    recovery_page_open: bool,
    replaced: bool,
}
impl Default for Files {
    fn default() -> Self {
        Self {
            loading: Default::default(),
            loader: PluginLoader::default(),
            plugins: Default::default(),
            active_sources: Default::default(),
            active_paths: Default::default(),
            store_epoch: 0,
            active_epoch: 0,
            checked_revision: None,
            storage: Storage::new(),
            autosave: Default::default(),
            dialog: None,
            after_save: None,
            directory: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            allow_close: false,
            recovery_page_open: false,
            replaced: false,
        }
    }
}
impl Files {
    pub fn for_desktop(directory: Option<PathBuf>, workspace: &mut Workspace) -> Self {
        let loader = PluginLoader {
            cache_directory: directory
                .as_deref()
                .filter(|_| cfg!(target_os = "linux"))
                .map(|recovery| recovery.with_file_name("wasmtime-cache-v1")),
        };
        let mut files = Self {
            loader,
            autosave: crate::recovery::Autosave::unobserved(directory),
            ..Default::default()
        };
        if !files.storage.dirty(workspace.project()) {
            files.storage.bind(workspace.editor.session.checkpoint());
        }
        files
    }

    #[cfg(test)]
    pub fn with_recovery(directory: Option<PathBuf>) -> Self {
        Self {
            autosave: crate::recovery::Autosave::at(directory),
            ..Default::default()
        }
    }
    pub fn present_recovery(&mut self, w: &mut Workspace, open: bool) {
        if open && !self.recovery_page_open {
            self.autosave.refresh();
        }
        self.recovery_page_open = open;
        self.autosave.publish(w);
    }
    pub fn busy(&self) -> bool {
        self.loading() || self.dialog.is_some()
    }
    pub(crate) fn needs_source_check(&self, w: &Workspace) -> bool {
        self.active_epoch != self.store_epoch
            || self.checked_revision != Some(w.document_revision())
                && (w.editor.session.checkpoint() != w.document_revision()
                    || self.active_sources.may_have_lost_sources(w.project()))
    }
    pub fn suspends_simulation(&self) -> bool {
        self.refreshing_sources()
            || self
                .dialog
                .as_ref()
                .is_some_and(|dialog| !dialog.is_settings() && !dialog.is_image())
    }
    pub fn present(&self, workspace: &Workspace) -> DocumentView {
        DocumentView {
            path: self.storage.path.clone(),
            untitled: self.storage.path.is_none(),
            title: self
                .storage
                .path
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Untitled".into()),
            circuit_name: workspace.circuit_name().to_owned(),
            dirty: self
                .storage
                .dirty_at(workspace.editor.session.checkpoint(), workspace.project()),
            partial: self.storage.protected.is_some(),
        }
    }
    fn error(&mut self, error: String) {
        self.after_save = None;
        self.dialog = Some(Dialog::Message {
            title: "File operation failed".into(),
            body: error,
        });
    }
    fn import_warnings(&mut self, warnings: Vec<String>) {
        if !warnings.is_empty() {
            self.dialog = Some(Dialog::Message {
                title: "Imported supported content only".into(),
                body: tf!(
                    "The original file is protected. To keep the imported subset, use Save As and choose Legacy Logisim (*.circ) for a separate file.\n\n{}",
                    warnings.join("\n")
                ),
            });
        }
    }
    fn finish_resolution(
        &mut self,
        resolution: Resolution,
        repair: bool,
        workspace: &mut Workspace,
        sim: &mut impl Host,
    ) {
        let needs_confirmation =
            resolution.missing() || (repair && resolution.rows.iter().any(|r| r.from_directory));
        // A new document needs its own registry immediately. A repair can be cancelled.
        if !repair || !needs_confirmation {
            self.activate_plugins(&resolution, workspace, sim);
        }
        if needs_confirmation {
            self.dialog = Some(Dialog::Plugins(Box::new(resolution)));
        } else {
            self.import_warnings(resolution.warnings);
        }
    }
    fn activate_plugins(
        &mut self,
        resolution: &Resolution,
        workspace: &mut Workspace,
        sim: &mut impl Host,
    ) {
        self.active_sources = Dependencies::capture(workspace.project());
        self.active_paths = resolution.provenance();
        self.active_epoch = self.store_epoch;
        self.checked_revision = Some(workspace.document_revision());
        self.plugins = resolution.registry();
        workspace.host.fallback_sources = resolution
            .rows
            .iter()
            .filter(|row| row.from_directory)
            .map(|row| row.source.clone())
            .collect();
        workspace.libraries = self.plugins.libraries().collect();
        sim.set_plugins(self.plugins.clone());
    }
    pub fn request(&mut self, action: FileAction, workspace: &mut Workspace, sim: &mut impl Host) {
        if self.loading()
            && matches!(
                action,
                FileAction::Open | FileAction::OpenRecent(_) | FileAction::Close | FileAction::New
            )
        {
            self.cancel_load();
        }
        if action == FileAction::Close && matches!(self.dialog, Some(Dialog::Recovery { .. })) {
            self.proceed(NextDocument::Close, workspace, sim);
            return;
        }
        let clear_recovery = matches!(action, FileAction::ClearRecovery { .. });
        if self.busy() && !clear_recovery {
            return;
        }
        if !clear_recovery
            && !matches!(
                action,
                FileAction::ClearRecent
                    | FileAction::Settings(_)
                    | FileAction::AddLibraryDirectory
                    | FileAction::ChoosePluginFallback
                    | FileAction::ExportImage
            )
        {
            workspace.commands().finish_edit();
        }
        match action {
            FileAction::New => self.navigate(NextDocument::New, workspace, sim),
            FileAction::Open => self.navigate(NextDocument::Browse, workspace, sim),
            FileAction::Close => self.navigate(NextDocument::Close, workspace, sim),
            FileAction::OpenRecent(i) => {
                if let Some(path) = workspace.recent().get(i).map(PathBuf::from) {
                    self.navigate(NextDocument::Recent(path), workspace, sim);
                }
            }
            FileAction::ManageLibraries => self.scan_project(workspace, sim),
            FileAction::OpenLibrarySource => self.open_library_source(workspace, sim),
            FileAction::ImportLibrary => self.picker(Mode::Library),
            FileAction::LoadPlugin => self.picker(Mode::Plugin),
            FileAction::ResolvePlugins => {
                if workspace.needs_plugin_resolution() {
                    self.repair(workspace, sim);
                }
            }
            FileAction::ImportPlugin { component, import } => {
                if let Some(target) = workspace.plugin_import_target(component, import) {
                    self.dialog = Some(Dialog::PluginImportPicker {
                        picker: Picker::new(Mode::Memory, self.directory.clone(), ""),
                        target: Box::new(target),
                    });
                }
            }
            FileAction::ExportMemory => {
                if let Some(target) = workspace.editor.memory_import_target() {
                    let c = target.component();
                    let data = if c.kind == slew_core::Kind::Ram {
                        workspace.editor.simulation.view.memories.get(&c.id)
                    } else {
                        Some(&c.memory.contents)
                    };
                    let Some(data) = data else {
                        self.error(tr("Memory unavailable").into());
                        return;
                    };
                    match slew_file::serialize_hex(data) {
                        Ok(text) => {
                            self.dialog = Some(Dialog::MemoryExport {
                                picker: Picker::new(
                                    Mode::ExportMemory,
                                    self.directory.clone(),
                                    "memory.hex",
                                ),
                                bytes: text.into_bytes(),
                            })
                        }
                        Err(_) => self.error(tr("File exceeds the 8 MiB limit.").into()),
                    }
                }
            }
            FileAction::ImportMemory => {
                if let Some(target) = workspace.editor.memory_import_target() {
                    self.dialog = Some(Dialog::MemoryPicker {
                        picker: Picker::new(Mode::Memory, self.directory.clone(), ""),
                        target: Box::new(target),
                    });
                }
            }
            FileAction::AddLibraryDirectory => self.picker(Mode::LibraryDirectory),
            FileAction::ChoosePluginFallback => {
                let dir = workspace
                    .host
                    .fallback_directory
                    .as_ref()
                    .unwrap_or(&self.directory);
                self.dialog = Some(Dialog::Picker(Picker::new(
                    Mode::Directory,
                    dir.clone(),
                    "",
                )));
            }
            FileAction::Settings(action) => self.picker(Mode::Settings(action)),
            FileAction::ImportBundle => self.picker(Mode::ImportBundle),
            FileAction::ExportBundle => self.begin_export(),
            FileAction::ExportImage => self.dialog = Some(Dialog::ExportPreview(None)),
            FileAction::SaveAs => self.picker(Mode::Save(Format::Lrs)),
            FileAction::ClearRecovery { disabled_autosave } => {
                let result = if self.busy() {
                    Err("Recovery storage is busy.".into())
                } else {
                    self.autosave.clear_from_settings()
                };
                if let Err(error) = result {
                    if disabled_autosave {
                        let mut settings = workspace.preferences();
                        settings.files.autosave = true;
                        workspace.apply_settings(settings);
                    }
                    self.autosave.report(error);
                }
                self.autosave.publish(workspace);
            }
            FileAction::ClearRecent => workspace.recent.clear(),
            FileAction::Save => {
                if let Some(path) = self
                    .storage
                    .path
                    .clone()
                    .filter(|_| self.storage.protected.is_none())
                {
                    self.save(&path, SaveMode::Current, workspace, sim);
                } else {
                    self.picker(Mode::Save(Format::Lrs));
                }
            }
        }
    }
    fn navigate(&mut self, target: NextDocument, workspace: &mut Workspace, sim: &mut impl Host) {
        if self.storage.dirty(workspace.project()) {
            self.dialog = Some(Dialog::Unsaved(target));
        } else {
            self.proceed(target, workspace, sim);
        }
    }
    fn proceed(&mut self, target: NextDocument, workspace: &mut Workspace, sim: &mut impl Host) {
        match target {
            NextDocument::New => {
                self.autosave.finish_document();
                self.plugins = Default::default();
                self.active_sources = Default::default();
                self.active_paths.clear();
                self.active_epoch = self.store_epoch;
                self.checked_revision = None;
                self.storage = Storage::new();
                workspace.replace_project(Default::default());
                self.storage.bind(workspace.editor.session.checkpoint());
                sim.new_document();
                self.replaced = true;
            }
            NextDocument::Browse => self.picker(Mode::Open),
            NextDocument::Recent(path) => {
                self.load(&path, workspace, sim);
            }
            NextDocument::Close => self.close(),
        }
    }

    fn close(&mut self) {
        self.autosave.finish_document();
        self.allow_close = true;
    }

    fn picker(&mut self, mode: Mode) {
        let suggested = if let Mode::Save(format) = mode {
            let stem = self
                .storage
                .path
                .as_deref()
                .and_then(Path::file_stem)
                .unwrap_or(std::ffi::OsStr::new("Untitled"));
            let ext = project_format(format).extension();
            format!("{}.{ext}", stem.to_string_lossy())
        } else if mode == Mode::Settings(slew_editor::SettingsFileAction::Export) {
            "slew-settings.json".into()
        } else {
            String::new()
        };
        self.dialog = Some(Dialog::Picker(Picker::new(
            mode,
            self.directory.clone(),
            &suggested,
        )));
    }
    fn save(
        &mut self,
        path: &Path,
        mode: SaveMode<'_>,
        workspace: &mut Workspace,
        sim: &mut impl Host,
    ) {
        let save_as = matches!(mode, SaveMode::Selected(..));
        if storage::destination(path).is_ok_and(|p| self.autosave.reserved(&p)) {
            self.error(tr("Recovery files cannot be used as a project destination.").into());
            return;
        }
        match self.storage.save(
            workspace.project(),
            path,
            mode,
            workspace.preferences().files.backup_before_save,
        ) {
            Ok(()) => {
                self.storage.bind(workspace.editor.session.checkpoint());
                self.autosave.finish_document();
                if save_as {
                    crate::preferences::recent::record(
                        workspace,
                        self.storage.path.as_deref().expect("saved document path"),
                    );
                }
                if let Some(parent) = path.parent() {
                    self.directory = parent.to_path_buf();
                }
                if let Some(action) = self.after_save.take() {
                    self.proceed(action, workspace, sim);
                }
            }
            Err(e) => self.error(format!("{}\n\n{}", path.display(), tr(&e))),
        }
    }
    pub fn take_replacement(&mut self) -> bool {
        std::mem::take(&mut self.replaced)
    }
    pub fn present_dialog(
        &mut self,
        preview: impl FnOnce() -> crate::dialogs::ExportPreview,
    ) -> Option<crate::dialogs::HostDialog> {
        self.dialog
            .as_mut()
            .map(|dialog| dialog.presentation(preview))
    }
    pub fn answer(
        &mut self,
        (view, response): (crate::dialogs::HostDialog, Response),
        workspace: &mut Workspace,
        sim: &mut impl Host,
        preferences: &mut crate::preferences::Preferences,
    ) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        if !dialog.accepts_view(&view) {
            self.dialog = Some(dialog);
            return;
        }
        dialog.accept_edits(view);
        if dialog.is_image() {
            self.respond_to_image(dialog, response, preferences, workspace.circuit_name());
        } else if dialog.is_settings() {
            self.respond_to_settings(dialog, response, preferences, workspace);
        } else {
            match (dialog, response) {
                (Dialog::MemoryExport { bytes, .. }, Response::Pick(path)) => {
                    match self.export_target(Mode::ExportMemory, &path, preferences) {
                        Ok(target) if target.existing.is_some() => {
                            self.dialog = Some(Dialog::ReplaceMemory { target, bytes });
                        }
                        Ok(target) => {
                            if let Err(error) = target.write(&bytes) {
                                self.error(tr(&error).into());
                            }
                        }
                        Err(error) => self.error(tr(&error).into()),
                    }
                }
                (Dialog::ReplaceMemory { target, bytes }, Response::Replace) => {
                    if let Err(error) = target.write(&bytes) {
                        self.error(tr(&error).into());
                    }
                }
                (dialog, response) => self.respond(dialog, response, workspace, sim),
            }
        }
    }
    fn respond(
        &mut self,
        dialog: Dialog,
        response: Response,
        workspace: &mut Workspace,
        sim: &mut impl Host,
    ) {
        if matches!(response, Response::Cancel) {
            self.after_save = None;
            match dialog {
                d @ Dialog::Recovery { .. } => self.dialog = Some(d),
                Dialog::PluginPicker { resolution, .. } => {
                    self.dialog = Some(Dialog::Plugins(resolution))
                }
                Dialog::BundlePicker(_, transfer) => self.dialog = Some(Dialog::Bundle(transfer)),
                Dialog::Libraries(manager) => {
                    if matches!(
                        manager.page,
                        crate::dialogs::libraries::Page::Deletion { .. }
                    ) || manager.busy == Some(crate::dialogs::libraries::Busy::Inspecting)
                    {
                        self.dialog = Some(Dialog::Libraries(manager));
                        if self.cancel_deletion() {
                            self.refresh_manager(loading::List::Browse, None, workspace, sim);
                        }
                    } else if self.mutation_pending() {
                        self.dialog = Some(Dialog::Libraries(manager));
                    } else if matches!(
                        manager.page,
                        crate::dialogs::libraries::Page::Removal { .. }
                    ) {
                        self.dialog = Some(Dialog::Libraries(manager));
                        self.refresh_manager(loading::List::Project, None, workspace, sim);
                    } else {
                        // Also retire remote requests. Their worker joins on
                        // completion without blocking dismissal on socket I/O.
                        self.cancel_load();
                        // Dismissing a post-import scan must not leave newly
                        // required modules out of the simulation registry.
                        self.sync_sources(workspace, sim);
                    }
                }
                Dialog::LibraryPicker(_, manager, _) => {
                    self.dialog = Some(Dialog::Libraries(manager))
                }
                Dialog::Plugins(resolution) => self.import_warnings(resolution.warnings),
                _ => {}
            }
            return;
        }
        match (dialog, response) {
            (
                Dialog::Plugins(resolution),
                Response::Library(crate::dialogs::libraries::Op::Project),
            ) => {
                if resolution.warnings.is_empty() {
                    self.scan_project(workspace, sim);
                } else {
                    self.import_warnings(resolution.warnings);
                }
            }
            (Dialog::Libraries(manager), Response::Library(op)) => {
                self.manage(manager, op, None, workspace, sim)
            }
            (d @ Dialog::Libraries(_), _) => self.dialog = Some(d),
            (Dialog::LibraryPicker(_, manager, op), Response::Pick(path)) => {
                self.manage(manager, op, Some(path), workspace, sim)
            }
            (Dialog::Recovery { cli, .. }, Response::Recover) => {
                self.recover(cli, workspace, sim);
            }
            (Dialog::Recovery { cli, .. }, Response::Discard) => {
                if let Err(error) = self.autosave.discard() {
                    self.autosave.report(error);
                }
                self.open_startup(cli, workspace, sim);
            }
            (Dialog::Bundle(transfer), Response::Bundle(op)) => {
                self.transfer(transfer, op, workspace, sim)
            }
            (Dialog::BundlePicker(_, mut transfer), Response::Pick(path)) => {
                transfer.select(path);
                self.dialog = Some(Dialog::Bundle(transfer));
            }
            (Dialog::Plugins(resolution), Response::ConfirmPlugins) => {
                self.check_plugins(resolution, None, true, workspace, sim)
            }
            (Dialog::Plugins(resolution), Response::CheckAll) => {
                self.check_plugins(resolution, None, false, workspace, sim)
            }
            (Dialog::Plugins(resolution), Response::CheckPlugin(index)) => {
                self.check_plugins(resolution, Some(index), false, workspace, sim)
            }
            (Dialog::Plugins(resolution), Response::BrowsePlugin(index)) => {
                self.dialog = Some(Dialog::PluginPicker {
                    picker: Picker::new(Mode::Plugin, resolution.base.clone(), ""),
                    resolution,
                    index,
                });
            }
            (
                Dialog::PluginPicker {
                    mut resolution,
                    index,
                    ..
                },
                Response::Pick(path),
            ) => {
                resolution.rows[index].location = path.to_string_lossy().into_owned();
                self.check_plugins(resolution, Some(index), false, workspace, sim);
            }
            (Dialog::Unsaved(action), Response::Save) => {
                self.after_save = Some(action);
                self.request(FileAction::Save, workspace, sim);
            }
            (Dialog::Unsaved(action), Response::Discard) => self.proceed(action, workspace, sim),
            (
                Dialog::Replace {
                    path,
                    bytes,
                    format,
                },
                Response::Replace,
            ) => self.save(
                &path,
                SaveMode::Selected(format, Some(&bytes)),
                workspace,
                sim,
            ),
            (Dialog::ConfirmLegacy(path), Response::Save) => self.save(
                &path,
                SaveMode::Selected(ProjectFormat::Circ, None),
                workspace,
                sim,
            ),
            (Dialog::PluginImportPicker { target, .. }, Response::Pick(path)) => {
                match crate::memory_import::load_plugin(&path, &target, workspace) {
                    Ok(()) => {
                        if let Some(parent) = path.parent() {
                            self.directory = parent.to_path_buf();
                        }
                    }
                    Err(e) => self.error(format!("{}\n\n{}", path.display(), e)),
                }
            }
            (Dialog::MemoryPicker { target, .. }, Response::Pick(path)) => {
                match crate::memory_import::load(&path, &target, workspace, sim) {
                    Ok(()) => {
                        if let Some(parent) = path.parent() {
                            self.directory = parent.to_path_buf();
                        }
                    }
                    Err(e) => self.error(format!("{}\n\n{}", path.display(), e)),
                }
            }
            (Dialog::Picker(picker), Response::Pick(path)) => {
                if picker.mode == Mode::Plugin {
                    self.load_plugin(path, workspace, sim);
                } else if picker.mode == Mode::Library {
                    self.import_library(path, workspace, sim);
                } else if matches!(picker.mode, Mode::Open | Mode::ImportBundle) {
                    self.load(&path, workspace, sim);
                } else if let Mode::Save(format) = picker.mode {
                    let format = project_format(format);
                    match storage::destination(&path) {
                        Ok(target) if ProjectFormat::from_extension(&path) != Some(format) || ProjectFormat::from_extension(&target) != Some(format) => self.error(tr("Choose a project file with the indicated extension.").into()),
                        Ok(path) if self.storage.protected.as_ref() == Some(&path) => self.error(
                            tr("Choose a different file: this source contains unsupported content.")
                                .into(),
                        ),
                        Ok(path) if path.exists() => match storage::read(&path) {
                            Ok(bytes) => self.dialog = Some(Dialog::Replace { path, bytes, format }),
                            Err(e) => self.error(e),
                        },
                        Ok(path) if format == ProjectFormat::Circ => self.dialog = Some(Dialog::ConfirmLegacy(path)),
                        Ok(path) => self.save(&path, SaveMode::Selected(format, None), workspace, sim),
                        Err(e) => self.error(e),
                    }
                }
            }
            (dialog, _) => self.dialog = Some(dialog),
        }
    }
}

fn project_format(format: Format) -> ProjectFormat {
    match format {
        Format::Lrs => ProjectFormat::Lrs,
        Format::Circ => ProjectFormat::Circ,
    }
}

#[cfg(feature = "test-support")]
impl Files {
    pub fn image_picker(&self) -> Option<(&crate::dialogs::ExportPreview, &[u8])> {
        match &self.dialog {
            Some(Dialog::ImagePicker { preview, png, .. }) => Some((preview, png)),
            _ => None,
        }
    }
    pub fn replacement_image(&self) -> Option<&[u8]> {
        match &self.dialog {
            Some(Dialog::ReplaceImage { png, .. }) => Some(png),
            _ => None,
        }
    }
}
