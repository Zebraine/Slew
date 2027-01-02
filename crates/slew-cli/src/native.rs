//! Explicit offline file operations; no session is opened or rebound.
use crate::{Error, Result, Service, digest, io};
use serde_json::{Value, json};
use slew_file::native;
use slew_preferences::storage::{
    CopyError, WriteError, atomic_replace, lock_target, write_project_copy,
};
use std::path::{Path, PathBuf};

pub(crate) fn require_project(path: &Path) -> Result<()> {
    if !slew_file::is_project_path(path) {
        return Err(Error::invalid("Choose a .lrs project file."));
    }
    Ok(())
}

impl Service {
    pub(crate) fn project_path(&self, path: &Path) -> Result<PathBuf> {
        let resolved = self.resolve_path(path)?;
        require_project(path)?;
        require_project(&resolved)?;
        Ok(resolved)
    }

    pub(crate) fn new_output(&self, output: &Path, extension: &str) -> Result<PathBuf> {
        self.output_path(output, Some(extension))
    }

    pub(crate) fn output_path(&self, output: &Path, extension: Option<&str>) -> Result<PathBuf> {
        let path = std::path::absolute(self.resolve_path(output)?).map_err(io::file_error)?;
        if let Some(extension) = extension
            && !path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case(extension))
        {
            return Err(Error::invalid(format!(
                "Expected a .{extension} output file."
            )));
        }
        if let Some(root) = &self.root {
            root.check_sidecars(&path, false)?;
        }
        let dir = path
            .parent()
            .ok_or_else(|| Error::invalid("Expected a destination directory."))?
            .canonicalize()
            .map_err(io::file_error)?;
        Ok(dir.join(
            path.file_name()
                .ok_or_else(|| Error::invalid("Expected a file name."))?,
        ))
    }

    pub fn migrate_lrs(&self, input: &Path, output: &Path) -> Result<Value> {
        let input = self
            .project_path(input)?
            .canonicalize()
            .map_err(io::file_error)?;
        require_project(&input)?;
        require_project(output)?;
        let path = self.new_output(output, "lrs")?;
        if input == path {
            return Err(Error::invalid(
                "Choose a new destination for the binary copy.",
            ));
        }
        let mut project = native::parse_legacy_json(&io::read(&input)?).map_err(invalid)?;
        let from = input.parent().expect("absolute source file");
        let to = path.parent().expect("absolute destination file");
        if from != to {
            slew_file::rebase_plugin_sources(&mut project, from, to);
        }
        write_new(&path, &native::serialize_native(&project).map_err(invalid)?)
    }

    pub fn inspect_lrs(&self, input: &Path, output: Option<&Path>) -> Result<Value> {
        let input = self
            .project_path(input)?
            .canonicalize()
            .map_err(io::file_error)?;
        require_project(&input)?;
        let project = slew_file::parse_native(&io::read(&input)?).map_err(invalid)?;
        let bytes = native::diagnostic_json(&project).map_err(invalid)?;
        match output {
            Some(output) => write_new(&self.new_output(output, "json")?, &bytes),
            None => serde_json::from_slice(&bytes).map_err(Error::invalid),
        }
    }
}
fn invalid(e: slew_file::Error) -> Error {
    Error::new("invalid_project", e)
}

pub(crate) fn check_target(path: &Path, force: bool) -> Result<()> {
    if path.try_exists().map_err(io::file_error)? && (!force || !path.is_file()) {
        return Err(Error::new(
            "conflict",
            format!("Output already exists: {}", path.display()),
        ));
    }
    Ok(())
}

pub(crate) fn write_output(path: &Path, bytes: &[u8], force: bool) -> Result<Value> {
    if !force {
        return write_new(path, bytes);
    }
    let _lock = lock_target(path).map_err(|e| Error::new("io", e))?;
    atomic_replace(path, bytes, None, || Ok(())).map_err(|e| Error::new("io", e))?;
    Ok(json!({"path":path,"sha256":digest::sha256(bytes)}))
}

pub(crate) fn write_new(path: &Path, bytes: &[u8]) -> Result<Value> {
    publish(path, bytes, slew_file::MAX_BYTES)?;
    Ok(json!({"path":path,"sha256":digest::sha256(bytes)}))
}

pub(crate) fn publish(path: &Path, bytes: &[u8], limit: usize) -> Result<()> {
    write_project_copy(path, bytes, None, false, limit).map_err(|e| match e {
        CopyError::Destination(WriteError::Conflict) => {
            Error::new("conflict", "Choose a new output file.")
        }
        _ => Error::new("io", e),
    })
}
