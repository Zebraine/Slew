//! Host policy and bounded discovery shared by shell commands and sessions.
use crate::{Error, Result, Service, io, plugins};
use serde::Deserialize;
use serde_json::{Value, json};
use slew_file::libraries::{
    InstallError, LibrarySearchPaths, LibraryTier, discover_library_files, inspect_circuit_library,
    install_library_file,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LibraryKind {
    Circuit,
    Plugin,
}

pub(crate) fn tier(tier: LibraryTier) -> &'static str {
    match tier {
        LibraryTier::Project => "project",
        LibraryTier::Global => "global",
        LibraryTier::Bundled => "bundled",
        LibraryTier::Fallback => "fallback",
        LibraryTier::LegacyDirectory => "legacy_directory",
    }
}

pub(crate) fn kind(path: &Path) -> Result<LibraryKind> {
    match path.extension().and_then(|s| s.to_str()) {
        Some(s) if s.eq_ignore_ascii_case("wasm") => Ok(LibraryKind::Plugin),
        Some(s) if s.eq_ignore_ascii_case("lrs") => Ok(LibraryKind::Circuit),
        _ => Err(Error::invalid("Expected a .lrs or .wasm library.")),
    }
}

fn describe(path: &Path, kind: LibraryKind, cache: Option<&Path>) -> Result<Value> {
    match kind {
        LibraryKind::Circuit => {
            let lib =
                inspect_circuit_library(path).map_err(|e| Error::new("invalid_project", e))?;
            let circuits: Vec<_> = lib.circuits.iter().map(|c| json!({
                "name": c.name, "agent_id": c.agent_id, "pin_count": c.ports.len(),
                "interface_fingerprint": c.interface_fingerprint, "custom_appearance": c.custom_appearance
            })).collect();
            Ok(
                json!({"kind":"circuit", "id":lib.source.id, "name":lib.source.name,
                "content_sha256":lib.source.content_sha256, "circuits":circuits,
                "plugin_sources":lib.plugin_sources}),
            )
        }
        LibraryKind::Plugin => {
            let bytes = io::read_limited(path, slew_plugin::MAX_MODULE)?;
            let plugin = plugins::load(&bytes, cache).map_err(plugins::unavailable)?;
            let m = plugin.manifest();
            let tools: Vec<_> = m.tools.iter().map(|t| &t.id).collect();
            Ok(
                json!({"kind":"plugin", "id":m.id, "name":m.name, "version":m.version,
                "sha256":crate::digest::sha256(&bytes), "tools":tools}),
            )
        }
    }
}

impl Service {
    pub fn library_paths(&self) -> Value {
        let paths = &self.wasm.paths;
        json!({"user_dir":paths.user_dir, "extra_dirs":paths.extra_dirs, "bundled_dirs":paths.bundled_dirs,
            "legacy_fallback_dir":paths.legacy_fallback_dir})
    }

    pub(crate) fn search_paths(&self, session: Option<&str>) -> Result<LibrarySearchPaths> {
        let mut paths = self.wasm.paths.clone();
        if let Some(session) = session {
            let doc = self
                .sessions
                .get(session)
                .ok_or_else(crate::unknown_session)?;
            let path = self.resolve_path(&doc.path)?;
            paths.project_dir = path.parent().map(Path::to_owned);
        }
        Ok(paths)
    }

    pub(crate) fn library_catalog(
        &self,
        session: Option<&str>,
        filter: Option<LibraryKind>,
    ) -> Result<Value> {
        let paths = self.search_paths(session)?;
        let mut libraries = vec![];
        let mut errors = vec![];
        for file in discover_library_files(&paths) {
            let path = &file.path;
            if path.to_str().is_none() {
                errors.push(json!({"path":path.to_string_lossy(),"tier":tier(file.tier),"error":"Non-UTF-8 library path."}));
                continue;
            }
            let kind = kind(path)?;
            if filter.is_some_and(|k| k != kind) {
                continue;
            }
            let tier = tier(file.tier);
            match describe(path, kind, self.wasm.cache.as_deref()) {
                Ok(mut value) => {
                    value["path"] = json!(path);
                    value["tier"] = tier.into();
                    libraries.push(value);
                }
                Err(error) => errors.push(json!({"path":path,"tier":tier,"error":error.message})),
            }
        }
        Ok(json!({"libraries":libraries, "errors":errors}))
    }

    /// Check an output path against the startup root, allowing missing parents.
    pub fn creation_path(&self, path: &Path) -> Result<PathBuf> {
        if path.as_os_str().is_empty() || path.to_str().is_none() {
            return Err(Error::invalid("Provide a nonempty UTF-8 path."));
        }
        match &self.root {
            Some(root) => root.resolve_for_creation(path),
            None => std::path::absolute(path).map_err(io::file_error),
        }
    }

    pub(crate) fn store_dir(&self, store: Option<&Path>) -> Result<PathBuf> {
        let dir = store
            .or(self.wasm.paths.user_dir.as_deref())
            .ok_or_else(|| {
                Error::invalid("Specify a store directory or start with --library-config.")
            })?;
        self.creation_path(dir)
    }

    /// Only an explicit shell --user-store can select the system location.
    /// Never load preferences implicitly or change project search paths.
    pub fn user_store(&self) -> Result<PathBuf> {
        if self.wasm.paths.user_dir.is_some() {
            return self.store_dir(None);
        }
        let path = slew_preferences::host::config_path()
            .filter(|p| p.is_absolute())
            .ok_or_else(|| Error::invalid("Cannot locate the user store. Specify --store DIR."))?;
        self.creation_path(&path.with_file_name("libraries"))
    }

    pub fn install_library(&self, path: &Path, store: Option<&Path>, force: bool) -> Result<Value> {
        let path = self.resolve_path(path)?;
        if path.to_str().is_none() {
            return Err(Error::invalid("Expected a UTF-8 library path."));
        }
        let dir = self.store_dir(store)?;
        let installed = install_library_file(&path, &dir, force, |bytes| {
            plugins::load(bytes, self.wasm.cache.as_deref()).map(drop)
        })
        .map_err(|err| match err {
            InstallError::Store(slew_file::libraries::StoreError::Busy)
            | InstallError::Conflict(_) => Error::new("conflict", err),
            InstallError::Invalid(message) => Error::invalid(message),
            InstallError::Io(e) => io::file_error(e),
            InstallError::Store(e) => Error::invalid(e.to_string()),
        })?;
        Ok(json!({"path":installed.path, "sha256":installed.sha256, "changed":installed.changed}))
    }

    pub fn remove_library(&self, name: &str, store: Option<&Path>) -> Result<Value> {
        let file = Path::new(name);
        if file.file_name() != Some(name.as_ref()) || name.contains(['/', '\\', ':']) {
            return Err(Error::invalid("Specify one installed library basename."));
        }
        kind(file)?;
        // Never canonicalize the final component. Even an in-store link must be rejected.
        let root = self.store_dir(store)?;
        let _writer = slew_file::libraries::StoreWriter::acquire(&root)
            .map_err(|e| Error::new("conflict", e))?;
        let path = root.join(file);
        if !fs::symlink_metadata(&path)
            .map_err(io::file_error)?
            .is_file()
        {
            return Err(Error::invalid("Remove only regular library files."));
        }
        fs::remove_file(&path).map_err(io::file_error)?;
        Ok(json!({"path":path, "removed":true}))
    }
}
