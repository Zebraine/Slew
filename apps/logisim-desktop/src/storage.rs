//! Disk transactions. A failed load or save never advances the document baseline.
use logisim_core::Project;
use logisim_file::{MAX_BYTES, ProjectFormat, native::IdentityAssignments};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, String>;
pub(crate) enum SaveMode<'a> {
    Current,
    /// The file chooser observed absence, or the user confirmed these exact bytes.
    Selected(ProjectFormat, Option<&'a [u8]>),
}
#[derive(Default)]
pub(crate) struct Storage {
    pub path: Option<PathBuf>,
    pub protected: Option<PathBuf>,
    baseline: Project,
    saved_checkpoint: Option<u64>,
    partial_warnings: Vec<String>,
    format: ProjectFormat,
    identities: std::cell::RefCell<IdentityAssignments>,
    disk: Vec<u8>,
    // Explicit legacy exports include identities allocated for live editor objects.
    tagged_legacy: bool,
    recovered: bool,
    // The source changed between the last normal load/save and crash recovery.
    conflicting_source: Option<u64>,
}
impl Storage {
    pub fn source_checksum(&self) -> Option<u64> {
        self.path.as_ref().map(|_| {
            self.conflicting_source
                .unwrap_or_else(|| crate::recovery::checksum(&self.disk))
        })
    }
    pub fn new() -> Self {
        Self::default()
    }
    pub fn dirty(&self, project: &Project) -> bool {
        self.recovered || *project != self.baseline
    }
    /// Bind the working copy only after a successful load or save. An
    /// unbound storage (e.g. recovery) has no shared editor history.
    pub fn bind(&mut self, checkpoint: u64) {
        self.saved_checkpoint = Some(checkpoint);
    }
    pub fn dirty_at(&self, checkpoint: u64, project: &Project) -> bool {
        self.saved_checkpoint
            .map_or_else(|| self.dirty(project), |saved| saved != checkpoint)
    }
    pub fn recovered(
        source: Option<&Path>,
        expected: Option<u64>,
        format: ProjectFormat,
    ) -> Result<Self> {
        let mut state = Self {
            recovered: true,
            format,
            ..Default::default()
        };
        if let Some(path) = source {
            match fs::metadata(path) {
                Ok(_) => {
                    let disk = read(path)?;
                    state.conflicting_source =
                        expected.filter(|hash| *hash != crate::recovery::checksum(&disk));
                    state.path = Some(path.to_owned());
                    state.disk = disk;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        Ok(state)
    }
    #[cfg(test)]
    pub fn load(&mut self, path: &Path) -> Result<(Project, Vec<String>)> {
        self.prepare(destination(path)?, &Default::default())
    }
    pub fn prepare(
        &mut self,
        path: PathBuf,
        cancel: &crate::background::Cancellation,
    ) -> Result<(Project, Vec<String>)> {
        cancel.check()?;
        let bytes = read(&path)?;
        cancel.check()?;
        let format = ProjectFormat::binding(&path);
        let mut import = format.parse(&bytes).map_err(|e| e.to_string())?;
        cancel.check()?;
        let mut identities = IdentityAssignments::default();
        if format == ProjectFormat::Circ {
            identities
                .reserve(&import.document)
                .map_err(|e| e.to_string())?;
        }
        self.identities = identities.into();
        self.format = format;
        self.tagged_legacy = false;
        self.partial_warnings = if import.partial {
            import.warnings.clone()
        } else {
            vec![]
        };
        crate::plugins::absolutize(&mut import.document, &crate::plugins::base(Some(&path)));
        self.recovered = false;
        self.conflicting_source = None;
        self.saved_checkpoint = None;
        self.baseline = import.document.clone();
        self.protected = (!import.warnings.is_empty()).then(|| path.clone());
        self.path = Some(path);
        self.disk = bytes;
        Ok((import.document, import.warnings))
    }
    pub fn bound_format(&self) -> ProjectFormat {
        self.format
    }
    pub fn encode(&self, format: ProjectFormat, p: &mut Project) -> Result<Vec<u8>> {
        if format == ProjectFormat::Lrs || self.tagged_legacy {
            self.identities
                .borrow_mut()
                .complete(p)
                .map_err(|e| e.to_string())?;
        }
        format.serialize(p).map_err(|e| e.to_string())
    }
    fn require_complete(&self) -> Result<()> {
        if !self.partial_warnings.is_empty() {
            return Err(format!(
                "{}\n{}",
                logisim_editor::i18n::tr("Cannot convert a partial project."),
                self.partial_warnings.join("\n")
            ));
        }
        Ok(())
    }
    pub fn export(
        &self,
        project: &Project,
        path: &Path,
        format: ProjectFormat,
        expected: Option<&[u8]>,
        backup: bool,
    ) -> Result<()> {
        self.require_complete()?;
        let path = destination(path)?;
        if self.path.as_ref() == Some(&path) || ProjectFormat::from_extension(&path) != Some(format)
        {
            return Err("Choose a separate file with the requested extension.".into());
        }
        let mut portable = project.clone();
        crate::plugins::rebase(
            &mut portable,
            &crate::plugins::base(self.path.as_deref()),
            &crate::plugins::base(Some(&path)),
        );
        self.identities
            .borrow_mut()
            .complete(&mut portable)
            .map_err(|e| e.to_string())?;
        let bytes = format.export(&portable).map_err(|e| e.to_string())?;
        logisim_preferences::storage::write_project_copy(&path, &bytes, expected, backup, MAX_BYTES)
            .map_err(|e| e.to_string())
    }
    pub fn save(
        &mut self,
        project: &Project,
        path: &Path,
        mode: SaveMode<'_>,
        backup_before_save: bool,
    ) -> Result<()> {
        let path = destination(path)?;
        if self.protected.as_ref() == Some(&path) {
            return Err("This import omitted unsupported content. Save to a different file to protect the original.".into());
        }
        let (format, expected) = match mode {
            SaveMode::Current => {
                if self.path.as_ref() != Some(&path) || self.conflicting_source.is_some() {
                    return Err(CHANGED.into());
                }
                (self.format, Some(self.disk.as_slice()))
            }
            SaveMode::Selected(format, expected) => {
                if ProjectFormat::from_extension(&path) != Some(format) {
                    return Err("Choose a project file with the indicated extension.".into());
                }
                if format == ProjectFormat::Lrs {
                    self.require_complete()?;
                }
                (format, expected)
            }
        };
        let mut portable = project.clone();
        crate::plugins::rebase(
            &mut portable,
            &crate::plugins::base(self.path.as_deref()),
            &crate::plugins::base(Some(&path)),
        );
        let legacy_export = matches!(mode, SaveMode::Selected(ProjectFormat::Circ, _));
        let bytes = if legacy_export {
            self.identities
                .borrow_mut()
                .complete(&mut portable)
                .map_err(|e| e.to_string())?;
            format.export(&portable).map_err(|e| e.to_string())?
        } else {
            self.encode(format, &mut portable)?
        };
        if backup_before_save
            && expected.is_some()
            && let Some(protected) = &self.protected
        {
            let mut backup = path.as_os_str().to_owned();
            backup.push(".bak");
            if protected == Path::new(&backup) {
                return Err("The backup would replace the protected source. Choose a different destination.".into());
            }
        }
        use logisim_preferences::storage::{CopyError, WriteError, write_project_copy};
        write_project_copy(&path, &bytes, expected, backup_before_save, MAX_BYTES).map_err(
            |error| match error {
                CopyError::Destination(WriteError::Conflict) => CHANGED.into(),
                CopyError::Destination(e) => e.to_string(),
                CopyError::Backup(path, e) => logisim_editor::tf!(
                    "Could not write backup {}. Save stopped.\n{}",
                    path.display(),
                    logisim_editor::i18n::tr(&e.to_string())
                ),
            },
        )?;
        self.tagged_legacy = format == ProjectFormat::Circ && (legacy_export || self.tagged_legacy);
        self.partial_warnings.clear();
        self.format = format;
        self.path = Some(path);
        self.disk = bytes;
        self.recovered = false;
        self.conflicting_source = None;
        self.saved_checkpoint = None;
        self.baseline = project.clone();
        self.protected = None;
        Ok(())
    }
}
pub(crate) fn read(path: &Path) -> Result<Vec<u8>> {
    read_file(path, "Choose a regular project file.")
}
pub(crate) fn read_file(path: &Path, regular_file_message: &str) -> Result<Vec<u8>> {
    if !fs::metadata(path).map_err(|e| e.to_string())?.is_file() {
        return Err(regular_file_message.into());
    }
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    read_bytes(file, regular_file_message)
}
fn read_bytes(file: fs::File, regular_file_message: &str) -> Result<Vec<u8>> {
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err(regular_file_message.into());
    }
    let mut bytes = vec![];
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_BYTES {
        return Err("File exceeds the 8 MiB limit.".into());
    }
    Ok(bytes)
}
pub(crate) fn destination(path: &Path) -> Result<PathBuf> {
    if path.exists() {
        if !path.is_file() {
            return Err("Choose a file, not a directory.".into());
        }
        return path.canonicalize().map_err(|e| e.to_string());
    }
    // Do not follow dangling symlinks or overwrite them as if they were new files.
    if fs::symlink_metadata(path).is_ok() {
        return Err("Cannot save through a dangling symlink.".into());
    }
    let name = path.file_name().ok_or("Missing file name")?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    Ok(parent.canonicalize().map_err(|e| e.to_string())?.join(name))
}
const CHANGED: &str = "The destination changed, cannot be read, or needs overwrite confirmation. Use Save As and choose the file again.";
fn check_expected(path: &Path, expected: Option<&[u8]>) -> Result<()> {
    match (read(path), expected) {
        (Ok(actual), Some(expected)) if actual == expected => Ok(()),
        (Err(_), None)
            if fs::symlink_metadata(path)
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
        {
            Ok(())
        }
        _ => Err(CHANGED.into()),
    }
}
pub(crate) fn atomic_write(path: &Path, bytes: &[u8], expected: Option<&[u8]>) -> Result<()> {
    atomic_replace(path, bytes, None, || check_expected(path, expected))
}
pub(crate) use logisim_preferences::storage::atomic_replace;
