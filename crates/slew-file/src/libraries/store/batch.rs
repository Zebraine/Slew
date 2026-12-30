//! A batch retains backups and its writer lease until the foreground accepts
//! the matching project revision. Dropping a stale worker reply rolls it back.
use super::*;
use crate::libraries::{InstallError, install};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Default)]
pub struct StoreBatch {
    pub deletions: Vec<StoreEntry>,
    /// Absolute target paths and the exact bytes verified by the host.
    pub writes: BTreeMap<PathBuf, Arc<[u8]>>,
}

type InstallResult<T> = std::result::Result<T, InstallError>;
type PluginId = (String, String);

impl ManagedStore {
    /// Read-only preflight, also repeated under the writer lease. Only a
    /// verified deletion of the precise existing entry authorizes replacement.
    pub fn check_batch(
        &self,
        batch: &StoreBatch,
        identify: impl Fn(&[u8]) -> Option<PluginId>,
    ) -> InstallResult<()> {
        let exists = self.root.try_exists()?;
        if exists && link(&self.root.symlink_metadata()?) {
            return Err(InstallError::Store(StoreError::Protected));
        }
        for entry in &batch.deletions {
            self.verify(entry).map_err(InstallError::Store)?;
        }
        let mut names = std::collections::BTreeSet::new();
        let mut plugins = std::collections::BTreeSet::new();
        let mut modules = vec![];
        for (path, bytes) in &batch.writes {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or(InstallError::Store(StoreError::Protected))?;
            let max = limit(Path::new(name)).map_err(InstallError::Store)?;
            if path != &self.root.join(name) || bytes.is_empty() || bytes.len() as u64 > max {
                return Err(InstallError::Store(StoreError::Invalid));
            }
            if !names.insert(name.to_ascii_lowercase()) {
                return Err(InstallError::Conflict(path.clone()));
            }
            if !batch.deletions.iter().any(|entry| entry.path() == path) {
                match path.symlink_metadata() {
                    Ok(meta)
                        if link(&meta)
                            || !meta.is_file()
                            || meta.len() != bytes.len() as u64
                            || crate::libraries::read(path, max as usize)? != **bytes =>
                    {
                        return Err(InstallError::Conflict(path.clone()));
                    }
                    Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
                    _ => {}
                }
            }
            if extension(path, "lrs") {
                parse_native(bytes).map_err(|e| InstallError::Invalid(e.to_string()))?;
            } else {
                let id = identify(bytes).ok_or(InstallError::Store(StoreError::Invalid))?;
                if !plugins.insert(id.clone()) {
                    return Err(InstallError::Conflict(path.clone()));
                }
                modules.push(name);
            }
        }
        if exists && !modules.is_empty() {
            install::check_conflicts(
                &self.root,
                &modules,
                &batch.deletions,
                |other| identify(other).is_some_and(|id| plugins.contains(&id)),
                || false,
            )?;
        }
        Ok(())
    }

    /// Lock only after preflight. Hosts keep this lease while checking
    /// active dependencies again against the store they will publish to.
    pub fn prepare_batch<'a>(
        &'a self,
        batch: &'a StoreBatch,
        identify: impl Fn(&[u8]) -> Option<PluginId>,
    ) -> InstallResult<BatchWriter<'a>> {
        if batch.deletions.is_empty() {
            fs::create_dir_all(&self.root)?;
        } else {
            for entry in &batch.deletions {
                self.verify(entry).map_err(InstallError::Store)?;
            }
        }
        let writer = StoreWriter::acquire(&self.root).map_err(InstallError::Store)?;
        self.check_batch(batch, identify)?;
        Ok(BatchWriter {
            store: self,
            batch,
            writer,
        })
    }
}

pub struct BatchWriter<'a> {
    store: &'a ManagedStore,
    batch: &'a StoreBatch,
    writer: StoreWriter,
}

impl BatchWriter<'_> {
    pub fn publish(self, cancelled: impl Fn() -> bool) -> InstallResult<StorePublication> {
        let Self {
            store,
            batch,
            writer,
        } = self;
        let mut publication = StorePublication {
            _writer: writer,
            staging: None,
            removed: vec![],
            added: vec![],
        };
        let result = (|| {
            for entry in &batch.deletions {
                if cancelled() {
                    return Err(InstallError::Store(StoreError::Cancelled));
                }
                publication
                    .stage(store, entry)
                    .map_err(InstallError::Store)?;
            }
            for (path, bytes) in &batch.writes {
                publication.check_directory().map_err(InstallError::Store)?;
                let added = install::publish(&store.root, path.clone(), bytes, false, &cancelled)?;
                if added.changed {
                    publication.added.push((path.clone(), added.sha256));
                }
            }
            Ok(())
        })();
        if let Err(error) = result {
            publication.rollback().map_err(InstallError::Store)?;
            return Err(error);
        }
        Ok(publication)
    }
}

struct Staging {
    dir: PathBuf,
    root: Identity,
    id: Identity,
}

#[must_use = "dropping the publication restores the previous store"]
pub struct StorePublication {
    _writer: StoreWriter,
    staging: Option<Staging>,
    removed: Vec<(PathBuf, PathBuf)>,
    added: Vec<(PathBuf, String)>,
}

impl StorePublication {
    fn check_directory(&self) -> Result<()> {
        if let Some(stage) = &self.staging
            && (directory(stage.dir.parent().unwrap())? != stage.root
                || directory(&stage.dir)? != stage.id)
        {
            return Err(StoreError::Changed);
        }
        Ok(())
    }

    fn stage(&mut self, store: &ManagedStore, entry: &StoreEntry) -> Result<()> {
        store.verify(entry)?;
        if self.staging.is_none() {
            let nonce = getrandom::u64().map_err(|e| io::Error::other(e.to_string()))?;
            let dir = store.root.join(format!(".slew-delete-{nonce:016x}"));
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            builder.create(&dir)?;
            self.staging = Some(Staging {
                id: directory(&dir)?,
                root: entry.root,
                dir,
            });
        }
        let temp = self
            .staging
            .as_ref()
            .unwrap()
            .dir
            .join(self.removed.len().to_string());
        self.check_directory()?;
        store.verify(entry)?;
        fs::rename(entry.path(), &temp)?;
        self.removed.push((entry.path.clone(), temp.clone()));
        self.check_directory()?;
        verify_bytes(&temp, entry)
    }

    fn rollback(&mut self) -> Result<()> {
        self.check_directory()?;
        let mut error = None;
        for (path, digest) in self.added.drain(..).rev() {
            if path
                .symlink_metadata()
                .is_ok_and(|m| !link(&m) && m.is_file())
                && crate::libraries::read(&path, MAX_BYTES).is_ok_and(|b| sha256(&b) == digest)
                && fs::remove_file(&path).is_ok()
            {
                continue;
            }
            error = Some(StoreError::Changed);
        }
        for (path, temp) in self.removed.drain(..).rev() {
            // A new arrival always wins. Retain the backup for recovery.
            if fs::hard_link(&temp, path)
                .and_then(|()| fs::remove_file(&temp))
                .is_err()
            {
                error = Some(StoreError::Retained(temp));
            }
        }
        error.map_or(Ok(()), Err)
    }

    pub fn commit(mut self) {
        self.added.clear();
        // At this point all destination names have been published successfully.
        // Private backup cleanup cannot undo part of a committed batch.
        let intact = self.check_directory().is_ok();
        for (_, temp) in self.removed.drain(..) {
            if intact {
                let _ = fs::remove_file(temp);
            }
        }
    }
}
impl Drop for StorePublication {
    fn drop(&mut self) {
        let _ = self.rollback();
        if self.check_directory().is_ok()
            && let Some(stage) = self.staging.take()
        {
            let _ = fs::remove_dir(stage.dir);
        }
    }
}
