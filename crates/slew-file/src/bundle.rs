//! Portable, bounded transfers of native projects and their external dependencies.
//! The host supplies the Wasm runtime. Inspection never resolves a filesystem hint.
mod codec;
mod import;
mod publish;
mod validate;
pub use import::{
    BundleDependencyMode, ImportBundleOptions, ImportError, ImportStatus, ImportedBundle,
    ImportedFile, import_bundle, write_bundle_file,
};

use crate::{
    Error, MAX_BYTES, Result,
    libraries::{LibraryFile, LibrarySearchPaths, WasmSearch, resolve_circuit_file, sha256},
    parse_native, serialize_native,
};
use serde::{Deserialize, Serialize};
use slew_core::{
    Project,
    plugin::{PluginSource, api},
};
use std::path::{Path, PathBuf};

pub const MAX_BUNDLE_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_BUNDLED_WASM: usize = 32;
pub const MAX_WASM_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_BUNDLED_CIRCUIT_LIBRARIES: usize = 64;
const FORMAT: &str = "slew-bundle";
const VERSION: u16 = 1;

// The declaration order fixes the packed CBOR field numbers for v1.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    format: String,
    version: u16,
    project_name: String,
    #[serde(with = "codec")]
    project_bytes: Vec<u8>,
    wasm_modules: Vec<BundledWasm>,
    circuit_libraries: Vec<BundledCircuitLibrary>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundledWasm {
    pub plugin: String,
    pub version: String,
    pub filename: String,
    pub sha256: String,
    #[serde(with = "codec")]
    pub bytes: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BundledCircuitLibrary {
    id: String,
    name: String,
    filename: String,
    sha256: String,
    #[serde(with = "codec")]
    bytes: Vec<u8>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct BundleSummary {
    pub project_name: String,
    pub project_version: u16,
    pub project_bytes: usize,
    pub project_sha256: String,
    pub circuits: BundleCircuits,
    pub wasm_modules: Vec<WasmSummary>,
    pub circuit_libraries: Vec<CircuitLibrarySummary>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct BundleCircuits {
    pub count: usize,
    pub main: String,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct WasmSummary {
    pub plugin: String,
    pub version: String,
    pub filename: String,
    pub sha256: String,
    pub bytes: usize,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct CircuitLibrarySummary {
    pub id: String,
    pub name: String,
    pub filename: String,
    pub sha256: String,
    pub bytes: usize,
}

fn tools(project: &Project) -> impl Iterator<Item = &api::Component> {
    project
        .circuits
        .iter()
        .flat_map(|c| &c.circuit.components)
        .filter_map(|c| c.plugin.as_ref())
}

impl BundledWasm {
    /// Pass this iterator to `slew_plugin::store::validate_bundled_wasm`.
    pub fn tools<'a>(&'a self, project: &'a Project) -> impl Iterator<Item = &'a api::Component> {
        tools(project).filter(|c| c.plugin == self.plugin && c.version == self.version)
    }

    fn local_hint(&self) -> String {
        format!(
            "plugins/{}/{}",
            validate::plugin_directory(&self.plugin),
            self.filename
        )
    }
}

impl Bundle {
    fn summary(&self, project: &Project) -> BundleSummary {
        BundleSummary {
            project_name: self.project_name.clone(),
            project_version: u16::from_be_bytes([self.project_bytes[4], self.project_bytes[5]]),
            project_bytes: self.project_bytes.len(),
            project_sha256: sha256(&self.project_bytes),
            circuits: BundleCircuits {
                count: project.circuits.len(),
                main: project.main_circuit().name.clone(),
            },
            wasm_modules: self
                .wasm_modules
                .iter()
                .map(|m| WasmSummary {
                    plugin: m.plugin.clone(),
                    version: m.version.clone(),
                    filename: m.filename.clone(),
                    sha256: m.sha256.clone(),
                    bytes: m.bytes.len(),
                })
                .collect(),
            circuit_libraries: self
                .circuit_libraries
                .iter()
                .map(|m| CircuitLibrarySummary {
                    id: m.id.clone(),
                    name: m.name.clone(),
                    filename: m.filename.clone(),
                    sha256: m.sha256.clone(),
                    bytes: m.bytes.len(),
                })
                .collect(),
        }
    }

    fn open(
        bytes: &[u8],
        mut validate_wasm: impl FnMut(&Project, &BundledWasm) -> std::result::Result<(), String>,
    ) -> Result<(Self, Project)> {
        let bundle = codec::decode(bytes)?;
        let project = bundle.validate()?;
        for module in &bundle.wasm_modules {
            validate_wasm(&project, module)
                .map_err(|e| Error(format!("{}: {e}", module.filename)))?;
        }
        Ok((bundle, project))
    }
}

/// The validator must check ABI 5, identity and every saved tool in the project.
pub fn inspect_bundle(
    bytes: &[u8],
    validate_wasm: impl FnMut(&Project, &BundledWasm) -> std::result::Result<(), String>,
) -> Result<BundleSummary> {
    let (bundle, project) = Bundle::open(bytes, validate_wasm)?;
    Ok(bundle.summary(&project))
}

#[derive(Clone, Debug)]
pub struct ExportBundleOptions {
    pub project_name: String,
    pub include_library_sources: bool,
}

fn basename(path: &Path) -> Result<String> {
    path.file_name()
        .and_then(|s| s.to_str())
        .map(str::to_owned)
        .ok_or_else(|| Error("Missing or non-UTF-8 dependency filename".into()))
}

/// Supply `slew_plugin::store::resolve_bundled_wasm` or a host resolver that
/// admits the exact returned bytes against the source and all supplied tools.
pub fn export_bundle(
    project: &Project,
    options: ExportBundleOptions,
    search_paths: &LibrarySearchPaths,
    mut resolve_wasm: impl FnMut(
        &PluginSource,
        &[LibraryFile],
        &[&api::Component],
    ) -> std::result::Result<(PathBuf, Vec<u8>), String>,
) -> Result<(Vec<u8>, BundleSummary)> {
    validate::filename(&options.project_name, "lrs")?;
    project.validate().map_err(Error)?;
    if project.plugin_sources.len() > MAX_BUNDLED_WASM {
        return Err(Error("Too many bundled Wasm dependencies".into()));
    }
    let mut portable = project.clone();
    let mut remaining = MAX_BUNDLE_BYTES;
    let mut wasm_modules = Vec::new();
    let index = std::cell::LazyCell::new(|| search_paths.wasm_index());
    for source in &mut portable.plugin_sources {
        let candidates = index.wasm_candidates(source);
        let saved = tools(project)
            .filter(|c| c.plugin == source.plugin && c.version == source.version)
            .collect::<Vec<_>>();
        let (path, bytes) = resolve_wasm(source, &candidates, &saved).map_err(|e| {
            Error(format!(
                "Cannot bundle {} {}: {e}",
                source.plugin, source.version
            ))
        })?;
        if bytes.len() > MAX_WASM_BYTES || bytes.len() > remaining {
            return Err(Error("Wasm member or bundle byte limit exceeded".into()));
        }
        remaining -= bytes.len();
        let module = BundledWasm {
            plugin: source.plugin.clone(),
            version: source.version.clone(),
            filename: basename(&path)?,
            sha256: sha256(&bytes),
            bytes,
        };
        validate::filename(&module.filename, "wasm")?;
        source.path = module.local_hint();
        source.fallback.clear();
        wasm_modules.push(module);
    }
    let mut circuit_libraries = Vec::new();
    for source in &mut portable.circuit_libraries {
        if options.include_library_sources {
            let unavailable = || {
                Error(format!(
                    "Circuit library '{}' is offline or differs from its locked SHA-256. Update or relink first, or export with include_library_sources = false.",
                    source.name
                ))
            };
            let (hit, bytes) =
                resolve_circuit_file(source, search_paths).map_err(|_| unavailable())?;
            if hit.sha256 != source.content_sha256 {
                return Err(unavailable());
            }
            let filename = basename(&hit.path)?;
            validate::filename(&filename, "lrs")?;
            remaining = remaining
                .checked_sub(bytes.len())
                .ok_or_else(|| Error("Portable bundle exceeds 64 MiB".into()))?;
            source.path = format!("libraries/{filename}");
            circuit_libraries.push(BundledCircuitLibrary {
                id: source.id.clone(),
                name: source.name.clone(),
                filename,
                sha256: source.content_sha256.clone(),
                bytes,
            });
        } else {
            // Retain a portable discovery hint even when the locked source is offline.
            let hint = [&source.path, &source.fallback]
                .into_iter()
                .filter_map(|s| s.rsplit(['/', '\\']).next())
                .find(|s| validate::filename(s, "lrs").is_ok());
            source.path = hint
                .map(|name| format!("libraries/{name}"))
                .unwrap_or_default();
        }
        source.fallback.clear();
    }
    wasm_modules.sort_by(|a, b| (&a.plugin, &a.version).cmp(&(&b.plugin, &b.version)));
    circuit_libraries.sort_by(|a, b| a.id.cmp(&b.id));
    let bundle = Bundle {
        format: FORMAT.into(),
        version: VERSION,
        project_name: options.project_name,
        project_bytes: serialize_native(&portable)?,
        wasm_modules,
        circuit_libraries,
    };
    let project = bundle.validate()?;
    Ok((codec::encode(&bundle)?, bundle.summary(&project)))
}

#[cfg(test)]
mod tests;
