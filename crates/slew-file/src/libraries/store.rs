//! Cooperative serialization for every store writer. The sidecar must survive
//! release so a third process cannot acquire a different inode.
mod batch;
use super::{LibrarySearchPaths, MAX_BYTES, extension, parse_native, sha256};
pub use batch::{BatchWriter, StoreBatch, StorePublication};
use std::{
    fs,
    io::{self, Read},
    path::{Component, Path, PathBuf},
    time::SystemTime,
};

#[derive(Debug)]
pub enum StoreError {
    Busy,
    Protected,
    HardLinks,
    Invalid,
    Changed,
    Cancelled,
    Retained(PathBuf),
    Io(io::Error),
}

impl From<io::Error> for StoreError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}
impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Busy => "Another writer is using the library store. Try again.",
            Self::Protected => "This file or library location is protected.",
            Self::HardLinks => "Files with multiple hard links cannot be deleted from the store.",
            Self::Invalid => "The library is invalid or exceeds the size limit.",
            Self::Changed => "The library file changed. Review it again before deleting.",
            Self::Cancelled => "Cancelled",
            Self::Retained(path) => {
                return write!(f, "Could not restore the staged file at {}", path.display());
            }
            Self::Io(error) => return error.fmt(f),
        })
    }
}
impl std::error::Error for StoreError {}

type Result<T> = std::result::Result<T, StoreError>;

pub(crate) fn link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

#[derive(Debug)]
pub struct StoreWriter(fs::File);

impl StoreWriter {
    /// The caller owns creation of a missing store. Never create it on deletion.
    pub fn acquire(root: &Path) -> Result<Self> {
        let dir = root.symlink_metadata()?;
        if link(&dir) || !dir.is_dir() {
            return Err(StoreError::Protected);
        }
        let path = root.join(".slew-store.lock");
        let regular = |m: &fs::Metadata| m.is_file() && !link(m);
        match path.symlink_metadata() {
            Ok(m) if !regular(&m) => return Err(StoreError::Protected),
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)?;
        file.try_lock().map_err(|e| match e {
            fs::TryLockError::WouldBlock => StoreError::Busy,
            fs::TryLockError::Error(e) => StoreError::Io(e),
        })?;
        let lease = Self(file);
        let meta = path.symlink_metadata()?;
        if !regular(&meta) || !regular(&lease.0.metadata()?) {
            return Err(StoreError::Protected);
        }
        #[cfg(unix)]
        if identity(&meta)? != identity(&lease.0.metadata()?)? {
            return Err(StoreError::Changed);
        }
        Ok(lease)
    }
}
impl Drop for StoreWriter {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

type Identity = (u64, u64);
#[cfg(unix)]
fn identity(meta: &fs::Metadata) -> Result<Identity> {
    use std::os::unix::fs::MetadataExt;
    if meta.is_file() && meta.nlink() != 1 {
        return Err(StoreError::HardLinks);
    }
    Ok((meta.dev(), meta.ino()))
}

// Stable std does not expose Windows file index and link count. Do not
// authorize a destructive operation with size and timestamps alone.
#[cfg(not(unix))]
fn identity(_: &fs::Metadata) -> Result<Identity> {
    Err(StoreError::Protected)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Stamp {
    id: Identity,
    len: u64,
    modified: SystemTime,
    permissions: fs::Permissions,
}
impl Stamp {
    fn read(meta: fs::Metadata, limit: u64) -> Result<Self> {
        if link(&meta) || !meta.is_file() {
            return Err(StoreError::Protected);
        }
        if meta.len() == 0 || meta.len() > limit {
            return Err(StoreError::Invalid);
        }
        Ok(Self {
            id: identity(&meta)?,
            len: meta.len(),
            modified: meta.modified()?,
            permissions: meta.permissions(),
        })
    }
}

/// Immutable evidence bound to the managed root, exact basename and bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreEntry {
    path: PathBuf,
    root: Identity,
    file: Stamp,
    digest: String,
}
impl StoreEntry {
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn digest(&self) -> &str {
        &self.digest
    }
}

pub struct ManagedStore {
    root: PathBuf,
    protected: Vec<PathBuf>,
}

impl LibrarySearchPaths {
    /// Use host configuration, never a discovery tier or candidate directory.
    /// Include the open and protected documents and recovery directory here.
    pub fn managed_store(
        &self,
        additional: impl IntoIterator<Item = PathBuf>,
    ) -> Option<ManagedStore> {
        let root = self.user_dir.clone()?;
        if !root.is_absolute() || !root.ends_with("libraries") || root.to_str().is_none() {
            return None;
        }
        let mut protected: Vec<_> = self
            .extra_dirs
            .iter()
            .chain(&self.bundled_dirs)
            .chain(&self.project_dir)
            .chain(&self.legacy_fallback_dir)
            .cloned()
            .collect();
        protected.extend(additional);
        Some(ManagedStore { root, protected })
    }
}

fn directory(dir: &Path) -> Result<Identity> {
    let meta = dir.symlink_metadata()?;
    if !meta.is_dir() || link(&meta) {
        return Err(StoreError::Protected);
    }
    identity(&meta)
}

fn limit(name: &Path) -> Result<u64> {
    if !matches!(name.components().next(), Some(Component::Normal(n)) if n == name.as_os_str())
        || name
            .to_str()
            .is_none_or(|s| s.contains(['/', '\\', ':']) || s.chars().any(char::is_control))
    {
        return Err(StoreError::Protected);
    }
    if extension(name, "lrs") {
        Ok(MAX_BYTES as u64)
    } else if extension(name, "wasm") {
        Ok(4 * 1024 * 1024)
    } else {
        Err(StoreError::Protected)
    }
}

impl ManagedStore {
    fn authority(&self, path: &Path) -> Result<Identity> {
        if path.parent() != Some(&self.root)
            || self.root.components().any(|c| c == Component::ParentDir)
        {
            return Err(StoreError::Protected);
        }
        for dir in self.root.ancestors() {
            directory(dir)?;
        }
        let root = directory(&self.root)?;
        let file = path.symlink_metadata()?;
        if link(&file) || !file.is_file() {
            return Err(StoreError::Protected);
        }
        let id = identity(&file)?;
        for p in &self.protected {
            match p.metadata() {
                Ok(meta) => {
                    if (meta.is_dir() && identity(&meta)? == root)
                        || (meta.is_file() && identity(&meta).ok() == Some(id))
                    {
                        return Err(StoreError::Protected);
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(root)
    }

    /// Read-only inspection. The host checks the ABI against exactly these bytes.
    pub fn inspect(
        &self,
        name: &Path,
        validate_wasm: impl FnOnce(&[u8]) -> bool,
    ) -> Result<StoreEntry> {
        let limit = limit(name)?;
        let path = self.root.join(name);
        let root = self.authority(&path)?;
        let (file, bytes) = read_entry(&path, limit)?;
        if extension(name, "lrs") {
            parse_native(&bytes).map_err(|_| StoreError::Invalid)?;
        } else if !bytes.starts_with(b"\0asm\x01\0\0\0") || !validate_wasm(&bytes) {
            return Err(StoreError::Invalid);
        }
        Ok(StoreEntry {
            path,
            root,
            file,
            digest: sha256(&bytes),
        })
    }

    pub fn verify(&self, entry: &StoreEntry) -> Result<()> {
        if self.authority(&entry.path)? != entry.root {
            return Err(StoreError::Changed);
        }
        verify_bytes(&entry.path, entry)
    }

    /// Keep the writer lease across fresh project resolution and commit.
    pub fn prepare<'a>(&'a self, entry: &'a StoreEntry) -> Result<Deletion<'a>> {
        self.verify(entry)?;
        let writer = StoreWriter::acquire(&self.root)?;
        self.verify(entry)?;
        Ok(Deletion {
            store: self,
            entry,
            _writer: writer,
        })
    }
}

fn read_entry(path: &Path, limit: u64) -> Result<(Stamp, Vec<u8>)> {
    let before = Stamp::read(path.symlink_metadata()?, limit)?;
    let file = fs::File::open(path)?;
    if Stamp::read(file.metadata()?, limit)? != before {
        return Err(StoreError::Changed);
    }
    let mut bytes = Vec::new();
    (&file).take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != before.len
        || Stamp::read(file.metadata()?, limit)? != before
        || Stamp::read(path.symlink_metadata()?, limit)? != before
    {
        return Err(StoreError::Changed);
    }
    Ok((before, bytes))
}

fn verify_bytes(path: &Path, entry: &StoreEntry) -> Result<()> {
    let limit = limit(entry.path.file_name().unwrap().as_ref())?;
    let (stamp, bytes) = read_entry(path, limit)?;
    // Hashing a large file can take longer than the read. Check that the
    // name still refers to the verified inode after the digest completes.
    if stamp != entry.file
        || sha256(&bytes) != entry.digest
        || Stamp::read(path.symlink_metadata()?, limit)? != stamp
    {
        return Err(StoreError::Changed);
    }
    Ok(())
}

pub struct Deletion<'a> {
    store: &'a ManagedStore,
    entry: &'a StoreEntry,
    _writer: StoreWriter,
}

impl Deletion<'_> {
    /// The caller atomically accepts or cancels immediately before the rename.
    pub fn commit(self, begin: impl FnOnce() -> bool) -> Result<()> {
        self.stage(begin, |_| {})
    }

    fn stage(self, begin: impl FnOnce() -> bool, staged: impl FnOnce(&Path)) -> Result<()> {
        let root = &self.store.root;
        let original = &self.entry.path;
        // Project inspection may have taken time under the advisory lock.
        // Recheck authority before even creating the private staging directory.
        if self.store.authority(original)? != self.entry.root {
            return Err(StoreError::Changed);
        }
        let nonce = getrandom::u64().map_err(|e| io::Error::other(e.to_string()))?;
        let dir = root.join(format!(".slew-delete-{nonce:016x}"));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&dir)?;
        let temp = dir.join("pending");
        let stage_id = directory(&dir)?;
        let intact = || {
            directory(root).ok() == Some(self.entry.root) && directory(&dir).ok() == Some(stage_id)
        };
        let result = (|| {
            self.store.verify(self.entry)?;
            if !intact() {
                return Err(StoreError::Changed);
            }
            if !begin() {
                return Err(StoreError::Cancelled);
            }
            fs::rename(original, &temp)?;
            staged(&temp);
            if !intact() {
                return Err(StoreError::Retained(temp.clone()));
            }
            let removed = verify_bytes(&temp, self.entry).and_then(|()| {
                if !intact() {
                    return Err(StoreError::Changed);
                }
                Ok(fs::remove_file(&temp)?)
            });
            // hard_link is a no-clobber restore. Never replace a new arrival.
            if removed.is_err()
                && (!intact()
                    || fs::hard_link(&temp, original)
                        .and_then(|()| fs::remove_file(&temp))
                        .is_err())
            {
                return Err(StoreError::Retained(temp.clone()));
            }
            removed
        })();
        if intact() {
            let _ = fs::remove_dir(dir);
        }
        result
    }

    #[cfg(all(test, unix))]
    pub(super) fn with_staging_hook(self, staged: impl FnOnce(&Path)) -> Result<()> {
        self.stage(|| true, staged)
    }
}
