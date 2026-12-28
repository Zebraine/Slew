//! A session advances its disk baseline only after atomic replacement succeeds.
use super::Session;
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

impl Session {
    pub fn save(&mut self, id: &str, expected: Option<&str>, with_backup: bool) -> Result<Value> {
        // Before first publication an explicit hash guards the destination, not a session baseline.
        if self.sha256.is_some() {
            self.check_editable(expected)?;
        } else if let Some(hash) = expected {
            validate_hash(hash)?;
        }
        let bytes = super::saveable(&self.project, &self.path)?;
        let next = self.next_revision()?;
        let _guard = lock_target(&self.path).map_err(write_error)?;
        let original = self
            .sha256
            .as_deref()
            .or(expected)
            .map(|hash| self.original(hash))
            .transpose()?;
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
        Ok(
            json!({"session_id":id,"saved":true,"path":self.path,"source_sha256":self.sha256,"backup_path":backup_path}),
        )
    }

    fn original(&self, hash: &str) -> Result<Vec<u8>> {
        let meta = fs::symlink_metadata(&self.path).map_err(|e| {
            if e.kind() == ErrorKind::NotFound {
                Error::new("conflict", "Source file was removed.")
            } else {
                io::file_error(e)
            }
        })?;
        if !meta.is_file() {
            return Err(Error::new(
                "conflict",
                "Source is no longer a regular file.",
            ));
        }
        let original = io::read(&self.path)?;
        if !digest::sha256(&original).eq_ignore_ascii_case(hash) {
            return Err(Error::new("conflict", "Source bytes changed on disk."));
        }
        if meta.permissions().readonly() {
            return Err(Error::new("io", "Source file is read-only."));
        }
        fs::OpenOptions::new()
            .write(true)
            .open(&self.path)
            .map_err(io::file_error)?;
        Ok(original)
    }

    pub fn convert(
        &self,
        id: &str,
        target: &Path,
        format: slew_file::ProjectFormat,
        expected: Option<&str>,
        backup: bool,
    ) -> Result<Value> {
        self.check_editable(None)?;
        let path = destination(target)?;
        let parent = path.parent().expect("absolute destination");
        if path == self.path || slew_file::ProjectFormat::from_extension(&path) != Some(format) {
            return Err(Error::invalid(
                "Choose a separate destination with the requested extension.",
            ));
        }
        if let Some(hash) = &self.sha256
            && *hash != digest::sha256(&io::read(&self.path)?)
        {
            return Err(Error::new("conflict", "Source bytes changed on disk."));
        }
        let old = if let Some(hash) = expected {
            validate_hash(hash)?;
            let old = io::read(&path)?;
            if !hash.eq_ignore_ascii_case(&digest::sha256(&old)) {
                return Err(Error::new("conflict", "Destination SHA-256 differs."));
            }
            Some(old)
        } else {
            None
        };
        let mut portable = (*self.project).clone();
        let from = self.path.parent().expect("absolute source file");
        if from != parent {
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
        Ok(
            json!({"session_id":id,"path":path,"format":format.extension(),"sha256":digest::sha256(&bytes)}),
        )
    }
}
