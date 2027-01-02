//! Portable transfers use the same validation and publication path for both transports.
use crate::{Error, Result, Service, io, memory, plugins};
use serde::Deserialize;
use serde_json::{Value, json};
use slew_file::bundle::{
    self, BundleDependencyMode, BundledWasm, ExportBundleOptions, ImportBundleOptions,
    MAX_BUNDLE_BYTES,
};
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DependencyMode {
    #[default]
    Local,
    Global,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundleImport {
    pub path: PathBuf,
    pub destination_dir: PathBuf,
    #[serde(default)]
    pub mode: DependencyMode,
    pub store_dir: Option<PathBuf>,
    pub project_name: Option<String>,
    #[serde(default)]
    pub force: bool,
}

fn bundle_error(e: slew_file::Error) -> Error {
    Error::new("invalid_bundle", e)
}

impl Service {
    fn validate_module(
        &self,
        project: &slew_core::Project,
        module: &BundledWasm,
    ) -> std::result::Result<(), String> {
        plugins::load(&module.bytes, self.wasm.cache.as_deref())?.check_dependency(
            &module.plugin,
            &module.version,
            module.tools(project),
        )
    }

    fn read_bundle(&self, path: &Path) -> Result<(Vec<u8>, memory::MemoryLease)> {
        let resolved = self.resolve_path(path)?;
        if ![path, &resolved].iter().all(|p| {
            p.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("lrsb"))
        }) {
            return Err(Error::invalid("Choose a .lrsb bundle file."));
        }
        let path = resolved;
        let size = path.metadata().map_err(io::file_error)?.len();
        if size > MAX_BUNDLE_BYTES as u64 {
            return Err(Error::new("too_large", "Bundle exceeds 64 MiB."));
        }
        let mut lease = self
            .cache
            .memory
            .try_reserve(size as usize, memory::Category::Batch)?;
        let bytes = io::read_limited(&path, MAX_BUNDLE_BYTES)?;
        lease.resize(bytes.len())?;
        Ok((bytes, lease))
    }

    pub(crate) fn inspect_bundle(&self, path: &Path) -> Result<Value> {
        let (bytes, _lease) = self.read_bundle(path)?;
        let summary = bundle::inspect_bundle(&bytes, |p, m| self.validate_module(p, m))
            .map_err(bundle_error)?;
        Ok(json!(summary))
    }

    pub(crate) fn import_bundle(&self, request: BundleImport) -> Result<Value> {
        let destination_dir = self.creation_path(&request.destination_dir)?;
        let mode = match request.mode {
            DependencyMode::Local if request.store_dir.is_some() => {
                return Err(Error::invalid("A store directory requires global mode."));
            }
            DependencyMode::Local => BundleDependencyMode::Local,
            DependencyMode::Global => BundleDependencyMode::Global {
                user_library_dir: self.store_dir(request.store_dir.as_deref())?,
            },
        };
        let (bytes, _lease) = self.read_bundle(&request.path)?;
        let result = bundle::import_bundle(
            &bytes,
            ImportBundleOptions {
                destination_dir,
                mode,
                force: request.force,
                project_name_override: request.project_name,
            },
            |p, m| self.validate_module(p, m),
        )
        .map_err(|e| match e {
            bundle::ImportError::Bundle(e) => bundle_error(e),
            bundle::ImportError::Store(e) => Error::new("conflict", e),
        })?;
        Ok(json!(result))
    }

    pub(crate) fn export_bundle(
        &self,
        session: &str,
        output: &Path,
        include_library_sources: bool,
        force: bool,
    ) -> Result<Value> {
        let mut paths = self.search_paths(Some(session))?;
        let doc = &self.sessions[session];
        let project_name = doc
            .path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| Error::invalid("Expected a native project filename."))?
            .to_owned();
        let output = self.creation_path(output)?;
        if !output
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lrsb"))
        {
            return Err(Error::invalid("Choose a .lrsb output file."));
        }
        // A transfer exposes original file bytes. Do not export external document
        // hints outside the root, even for sessions that can simulate with them.
        if include_library_sources && let Some(root) = &self.root {
            let allowed = |p: &PathBuf| root.check_candidate(p).is_ok();
            paths.user_dir = paths.user_dir.filter(allowed);
            paths.extra_dirs.retain(allowed);
            paths.bundled_dirs.retain(allowed);
            for source in &doc.project.circuit_libraries {
                for hint in [&source.path, &source.fallback]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                {
                    root.check_candidate(&doc.path.parent().unwrap().join(hint))?;
                }
            }
        }
        let (bytes, summary) = bundle::export_bundle(
            &doc.project,
            ExportBundleOptions {
                project_name,
                include_library_sources,
            },
            &paths,
            |source, candidates, tools| {
                let mut bytes = vec![];
                let hit = slew_plugin::store::resolve_candidates(
                    source,
                    candidates,
                    tools.iter().copied(),
                    |path| {
                        self.resolve_path(path).map_err(|e| e.message)?;
                        bytes = io::read_limited(path, slew_plugin::MAX_MODULE)
                            .map_err(|e| e.message)?;
                        plugins::load(&bytes, self.wasm.cache.as_deref())
                    },
                )
                .map_err(|e| e.to_string())?;
                Ok((hit.path, bytes))
            },
        )
        .map_err(bundle_error)?;
        let _lease = self
            .cache
            .memory
            .try_reserve(bytes.len(), memory::Category::Batch)?;
        bundle::write_bundle_file(&output, &bytes, force).map_err(bundle_error)?;
        Ok(
            json!({"path":output,"sha256":crate::digest::sha256(&bytes),"bytes":bytes.len(),"summary":summary}),
        )
    }
}
