//! Disk transactions. A failed load or save never advances the document baseline.
use slew_core::Project;
use slew_file::{MAX_BYTES, native::IdentityAssignments};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, String>;
pub enum SaveMode<'a> {
    Current,
    /// The file chooser observed absence, or the user confirmed these exact bytes.
    Selected(Option<&'a [u8]>),
}
#[derive(Default)]
pub struct Storage {
    pub path: Option<PathBuf>,
    // Relative circuit hints in the undo history keep their original base across Save As.
    pub(crate) library_base: Option<PathBuf>,
    baseline: Project,
    saved_checkpoint: Option<u64>,
    identities: std::cell::RefCell<IdentityAssignments>,
    disk: Vec<u8>,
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
    pub fn recovered(source: Option<&Path>, expected: Option<u64>) -> Result<Self> {
        let mut state = Self {
            recovered: true,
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
    #[cfg(any(test, feature = "test-support"))]
    pub fn load(&mut self, path: &Path) -> Result<Project> {
        self.prepare(project_destination(path)?, &Default::default())
    }
    pub(crate) fn prepare(
        &mut self,
        path: PathBuf,
        cancel: &crate::background::Cancellation,
    ) -> Result<Project> {
        cancel.check()?;
        let bytes = read(&path)?;
        cancel.check()?;
        let mut project = slew_file::parse_native(&bytes).map_err(|e| e.to_string())?;
        cancel.check()?;
        self.identities = Default::default();
        crate::plugins::absolutize(&mut project, &crate::plugins::base(Some(&path)));
        self.recovered = false;
        self.conflicting_source = None;
        self.saved_checkpoint = None;
        self.library_base = path.parent().map(Path::to_owned);
        self.baseline = project.clone();
        self.path = Some(path);
        self.disk = bytes;
        Ok(project)
    }
    pub fn encode(&self, p: &mut Project) -> Result<Vec<u8>> {
        self.identities
            .borrow_mut()
            .complete(p)
            .map_err(|e| e.to_string())?;
        slew_file::serialize_native(p).map_err(|e| e.to_string())
    }
    pub(crate) fn bundle_project(&self, project: &Project) -> Result<Project> {
        let mut copy = project.clone();
        self.identities
            .borrow_mut()
            .complete(&mut copy)
            .map_err(|e| e.to_string())?;
        Ok(copy)
    }
    pub(crate) fn portable(&self, project: &Project, to: &Path) -> Project {
        let mut portable = project.clone();
        let base = crate::plugins::base(self.path.as_deref());
        crate::plugins::rebase(&mut portable, &base, to);
        slew_file::rebase_circuit_libraries(
            &mut portable,
            self.library_base.as_deref().unwrap_or(&base),
            to,
        );
        portable
    }
    pub fn save(
        &mut self,
        project: &Project,
        path: &Path,
        mode: SaveMode<'_>,
        backup_before_save: bool,
    ) -> Result<()> {
        let path = project_destination(path)?;
        let expected = match mode {
            SaveMode::Current => {
                if self.path.as_ref() != Some(&path) || self.conflicting_source.is_some() {
                    return Err(CHANGED.into());
                }
                Some(self.disk.as_slice())
            }
            SaveMode::Selected(expected) => expected,
        };
        let mut portable = self.portable(project, &crate::plugins::base(Some(&path)));
        let bytes = self.encode(&mut portable)?;
        use slew_preferences::storage::{CopyError, WriteError, write_project_copy};
        write_project_copy(&path, &bytes, expected, backup_before_save, MAX_BYTES).map_err(
            |error| match error {
                CopyError::Destination(WriteError::Conflict) => CHANGED.into(),
                CopyError::Destination(e) => e.to_string(),
                CopyError::Backup(path, e) => slew_editor::tf!(
                    "Could not write backup {}. Save stopped.\n{}",
                    path.display(),
                    slew_editor::i18n::tr(&e.to_string())
                ),
            },
        )?;
        self.library_base
            .get_or_insert_with(|| crate::plugins::base(self.path.as_deref()));
        self.path = Some(path);
        self.disk = bytes;
        self.recovered = false;
        self.conflicting_source = None;
        self.saved_checkpoint = None;
        self.baseline = project.clone();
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
pub(crate) fn project_destination(path: &Path) -> Result<PathBuf> {
    const INVALID: &str = "Choose a .lrs project file.";
    if !slew_file::is_project_path(path) {
        return Err(INVALID.into());
    }
    let target = destination(path)?;
    if !slew_file::is_project_path(&target) {
        return Err(INVALID.into());
    }
    Ok(target)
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
pub(crate) use slew_preferences::storage::atomic_replace;
