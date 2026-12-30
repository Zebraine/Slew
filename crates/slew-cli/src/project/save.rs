//! A session advances its disk baseline only after atomic replacement succeeds.
use super::{Guard, Session, guard::conflict};
use crate::{Error, Result, digest, io};
use serde_json::{Value, json};
use slew_preferences::storage::{WriteError, lock_target, replace_checked};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

pub(super) fn validate_hash(hash: &str) -> Result<()> {
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::invalid("Expected 64 hexadecimal SHA-256 digits."));
    }
    Ok(())
}

fn write_error(e: WriteError) -> Error {
    match e {
        WriteError::Conflict => Error::new(
            "conflict",
            "Target changed or another writer holds the lock.",
        ),
        WriteError::Io(s) => Error::new("io", s),
    }
}
fn backup(path: &Path, original: &[u8]) -> Result<PathBuf> {
    let mut name = path.as_os_str().to_owned();
    name.push(".bak");
    let backup = PathBuf::from(name);
    slew_preferences::storage::write_backup(path, &backup, original, slew_file::MAX_BYTES)
        .map_err(|cause| {
            let mut error = Error::new("backup_failed", write_error(cause).message);
            error.details["path"] = json!(backup);
            error
        })?;
    Ok(backup)
}
pub(super) fn destination(target: &Path) -> Result<PathBuf> {
    let path = std::path::absolute(target).map_err(io::file_error)?;
    let parent = path
        .parent()
        .ok_or_else(|| Error::invalid("Missing destination directory."))?
        .canonicalize()
        .map_err(io::file_error)?;
    if !parent.is_dir() {
        return Err(Error::invalid("Expected a destination directory."));
    }
    Ok(parent.join(
        path.file_name()
            .ok_or_else(|| Error::invalid("Missing destination name."))?,
    ))
}

// A missing file and a different digest are both failed comparisons. Reject
// links before reading bytes, even when publication was explicitly authorized.
fn original(path: &Path, field: &str, expected: Option<&str>) -> Result<Option<Vec<u8>>> {
    let meta = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return if expected.is_none() {
                Ok(None)
            } else {
                Err(conflict(field, expected, Value::Null))
            };
        }
        Err(e) => return Err(io::file_error(e)),
        Ok(meta) => meta,
    };
    if !meta.is_file() || meta.len() > slew_file::MAX_BYTES as u64 {
        return Err(conflict(field, expected, "unavailable"));
    }
    let bytes = io::read(path)?;
    let actual = digest::sha256(&bytes);
    if !expected.is_some_and(|hash| hash.eq_ignore_ascii_case(&actual)) {
        return Err(conflict(field, expected, actual));
    }
    Ok(Some(bytes))
}

impl Session {
    pub fn save(&mut self, id: &str, guard: &Guard, with_backup: bool) -> Result<Value> {
        self.check_guard(guard, self.sha256.is_none())?;
        let bytes = super::saveable(&self.project, &self.path)?;
        let next = self.next_revision()?;
        let _guard = lock_target(&self.path).map_err(write_error)?;
        let original = if let Some(hash) = &self.sha256 {
            original(&self.path, "source_sha256", Some(hash))?
        } else {
            original(
                &self.path,
                "destination_sha256",
                guard.destination_sha256.as_deref(),
            )?
        };
        if original.is_some() {
            if fs::metadata(&self.path)
                .map_err(io::file_error)?
                .permissions()
                .readonly()
            {
                return Err(Error::new("io", "Source file is read-only."));
            }
            fs::OpenOptions::new()
                .write(true)
                .open(&self.path)
                .map_err(io::file_error)?;
        }
        let backup_path = if with_backup && let Some(old) = &original {
            Some(backup(&self.path, old)?)
        } else {
            None
        };
        // None requires absence at publication, even if another session created the target.
        replace_checked(&self.path, &bytes, original.as_deref(), None).map_err(write_error)?;
        let hash = digest::sha256(&bytes);
        if self.dirty || self.sha256.as_ref() != Some(&hash) {
            self.revision = next;
        }
        self.dirty = false;
        self.sha256 = Some(hash);
        let mut result =
            json!({"session_id":id,"saved":true,"path":self.path,"backup_path":backup_path});
        self.metadata(&mut result);
        Ok(result)
    }

    pub fn convert(
        &self,
        id: &str,
        target: &Path,
        format: slew_file::ProjectFormat,
        guard: &Guard,
        backup: bool,
    ) -> Result<Value> {
        self.check_guard(guard, true)?;
        let path = destination(target)?;
        let parent = path.parent().expect("absolute destination");
        if path == self.path || slew_file::ProjectFormat::from_extension(&path) != Some(format) {
            return Err(Error::invalid(
                "Choose a separate destination with the requested extension.",
            ));
        }
        if let Some(hash) = &self.sha256 {
            original(&self.path, "source_sha256", Some(hash))?;
        }
        let old = original(
            &path,
            "destination_sha256",
            guard.destination_sha256.as_deref(),
        )?;
        let mut portable = (*self.project).clone();
        let from = self.path.parent().expect("absolute source file");
        if from != parent {
            slew_file::rebase_circuit_libraries(&mut portable, from, parent);
            // Keep explicit fallbacks on existing documents, but do not invent
            // an absolute path when copying a portable library reference.
            for (old, new) in self
                .project
                .circuit_libraries
                .iter()
                .zip(&mut portable.circuit_libraries)
            {
                if old.fallback.is_empty() {
                    super::libraries::portable_hint(new);
                }
            }
            if self.sha256.is_none() {
                slew_file::rebase_portable_plugin_sources(&mut portable, from, parent);
            } else {
                slew_file::rebase_plugin_sources(&mut portable, from, parent);
            }
        }
        let bytes = format
            .export(&portable)
            .map_err(|e| Error::new("invalid_project", format!("{}: {e}", path.display())))?;
        slew_preferences::storage::write_project_copy(
            &path,
            &bytes,
            old.as_deref(),
            backup,
            slew_file::MAX_BYTES,
        )
        .map_err(|error| match error {
            slew_preferences::storage::CopyError::Destination(cause) => write_error(cause),
            slew_preferences::storage::CopyError::Backup(path, cause) => {
                let mut e = Error::new("backup_failed", write_error(cause).message);
                e.details["path"] = json!(path);
                e
            }
        })?;
        let mut result = json!({"session_id":id,"path":path,"format":format.extension(),"sha256":digest::sha256(&bytes)});
        self.metadata(&mut result);
        Ok(result)
    }
}
