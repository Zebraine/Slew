//! One publication plan for both layouts and the standalone bundle writer.
//! No writes during planning. Stage siblings and keep old inodes available
//! until every publish succeeds, including the project (always last).
use super::*;
use std::{
    fs,
    io::{self, ErrorKind, Write},
    path::Component,
};

fn io_error(error: io::Error) -> Error {
    Error(error.to_string())
}

fn metadata(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if crate::libraries::store::link(&meta) {
                return Err(Error(format!(
                    "Refusing symbolic link at {}",
                    path.display()
                )));
            }
            Ok(Some(meta))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Error(format!("{}: {e}", path.display()))),
    }
}

// Never use create_dir_all on an untrusted chain. Check every ancestor
// separately, including the user-selected root and dangling links.
fn directories(path: &Path, mut create: Option<&mut Vec<PathBuf>>) -> Result<PathBuf> {
    if path.as_os_str().is_empty() {
        return Err(Error("Missing bundle directory".into()));
    }
    let mut dir = PathBuf::new();
    for part in std::path::absolute(path).map_err(io_error)?.components() {
        match part {
            Component::Prefix(_) | Component::RootDir => {
                dir.push(part);
                continue;
            }
            Component::CurDir => continue,
            Component::ParentDir => {
                dir.pop();
                continue;
            }
            Component::Normal(name) => dir.push(name),
        }
        match metadata(&dir)? {
            Some(m) if !m.is_dir() => {
                return Err(Error(format!("Expected directory at {}", dir.display())));
            }
            None if let Some(created) = create.as_mut() => {
                fs::create_dir(&dir).map_err(io_error)?;
                created.push(dir.clone());
            }
            _ => {}
        }
    }
    Ok(dir)
}

pub(super) fn root(path: &Path) -> Result<PathBuf> {
    directories(path, None)
}

struct Target<'a> {
    path: PathBuf,
    bytes: &'a [u8],
    status: ImportStatus,
    dependency: bool,
    force: bool,
}

impl Target<'_> {
    fn check(path: &Path, bytes: &[u8], dependency: bool, force: bool) -> Result<ImportStatus> {
        root(
            path.parent()
                .ok_or_else(|| Error("Missing parent directory".into()))?,
        )?;
        let Some(meta) = metadata(path)? else {
            return Ok(ImportStatus::Written);
        };
        if !meta.is_file() {
            return Err(Error(format!(
                "Expected regular file at {}",
                path.display()
            )));
        }
        if dependency
            && meta.len() == bytes.len() as u64
            && crate::libraries::read(path, bytes.len()).map_err(io_error)? == bytes
        {
            return Ok(ImportStatus::Reused);
        }
        if force {
            return Ok(ImportStatus::Overwritten);
        }
        let reason = if dependency {
            "Dependency SHA-256 conflict"
        } else {
            "File already exists"
        };
        Err(Error(format!("{reason} at {}", path.display())))
    }
}

#[derive(Default)]
pub(super) struct Plan<'a> {
    files: Vec<Target<'a>>,
}

impl<'a> Plan<'a> {
    pub(super) fn add(
        &mut self,
        path: PathBuf,
        bytes: &'a [u8],
        dependency: bool,
        force: bool,
    ) -> Result<ImportStatus> {
        // Also reject a file planned at the root of another target's directory.
        let fold = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
        let key = fold(&path);
        for file in &self.files {
            let other = fold(&file.path);
            if key.starts_with(&other) || other.starts_with(&key) {
                return Err(Error(format!(
                    "Colliding bundle targets at {}",
                    path.display()
                )));
            }
        }
        let status = Target::check(&path, bytes, dependency, force)?;
        self.files.push(Target {
            path,
            bytes,
            status,
            dependency,
            force,
        });
        Ok(status)
    }

    pub(super) fn publish_global(self, root: &Path) -> std::result::Result<(), ImportError> {
        // Validate even cross-target collisions before creating a missing store.
        directories(root, Some(&mut Vec::new()))?;
        let _writer = crate::libraries::StoreWriter::acquire(root).map_err(ImportError::Store)?;
        // Planning precedes the lease. Recheck even reused dependencies.
        for target in &self.files {
            if Target::check(&target.path, target.bytes, target.dependency, target.force)?
                != target.status
            {
                return Err(Error(format!("Target changed at {}", target.path.display())).into());
            }
        }
        self.publish()?;
        Ok(())
    }

    pub(super) fn publish(self) -> Result<()> {
        let mut transaction = Transaction::default();
        let result = transaction
            .stage(&self)
            .and_then(|()| transaction.publish());
        transaction.finish(result)
    }
}

struct Staged {
    target: PathBuf,
    temp: PathBuf,
    backup: Option<PathBuf>,
    published: bool,
}

#[derive(Default)]
struct Transaction {
    created_dirs: Vec<PathBuf>,
    staged: Vec<Staged>,
}

impl Transaction {
    fn stage(&mut self, plan: &Plan<'_>) -> Result<()> {
        for target in &plan.files {
            if target.status == ImportStatus::Reused {
                continue;
            }
            let dir = directories(target.path.parent().unwrap(), Some(&mut self.created_dirs))?;
            let id = getrandom::u64().map_err(|e| Error(e.to_string()))?;
            let temp = dir.join(format!(".slew-{id:016x}.tmp"));
            let mut file = fs::File::create_new(&temp).map_err(io_error)?;
            let staged = self.staged.push_mut(Staged {
                target: target.path.clone(),
                temp,
                backup: None,
                published: false,
            });
            file.write_all(target.bytes).map_err(io_error)?;
            file.sync_all().map_err(io_error)?;
            if target.status == ImportStatus::Overwritten {
                let backup = dir.join(format!(".slew-{id:016x}.bak"));
                if !metadata(&target.path)?.is_some_and(|m| m.is_file()) {
                    return Err(Error(format!(
                        "Target changed at {}",
                        target.path.display()
                    )));
                }
                fs::hard_link(&target.path, &backup).map_err(io_error)?;
                staged.backup = Some(backup);
            }
        }
        Ok(())
    }

    fn publish(&mut self) -> Result<()> {
        for item in &mut self.staged {
            root(item.target.parent().unwrap())?;
            if item.backup.is_some() {
                fs::rename(&item.temp, &item.target).map_err(io_error)?;
            } else {
                // Do not replace an arrival between preflight and publication.
                fs::hard_link(&item.temp, &item.target).map_err(io_error)?;
            }
            item.published = true;
        }
        Ok(())
    }

    fn finish(self, result: Result<()>) -> Result<()> {
        let mut errors = Vec::new();
        let mut cleanup = |path: &Path, op: io::Result<()>| {
            if let Err(e) = op {
                errors.push(format!("{}: {e}", path.display()));
            }
        };
        for item in self.staged.into_iter().rev() {
            let restore = result.is_err() && item.published;
            if !item.published || item.backup.is_none() {
                cleanup(&item.temp, fs::remove_file(&item.temp));
            }
            if let Some(backup) = item.backup {
                // If restoring the old file fails, retain the backup for recovery.
                if restore {
                    cleanup(&backup, fs::rename(&backup, item.target));
                } else {
                    cleanup(&backup, fs::remove_file(&backup));
                }
            } else if restore {
                cleanup(&item.target, fs::remove_file(&item.target));
            }
        }
        if result.is_err() {
            for dir in self.created_dirs.into_iter().rev() {
                cleanup(&dir, fs::remove_dir(&dir));
            }
        }
        if errors.is_empty() {
            return result;
        }
        let status = match result {
            Err(e) => e.0,
            Ok(()) => "Files published".into(),
        };
        Err(Error(format!(
            "{status}. Cleanup failed for {}",
            errors.join(", ")
        )))
    }
}
