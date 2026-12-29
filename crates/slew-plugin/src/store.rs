//! Explicit host lookup only. Every hit, including a cached compilation, is checked
//! against both the requested identity and all saved tool definitions.
use crate::{MAX_MODULE, Plugin};
use sha2::{Digest, Sha256};
use slew_plugin_api::{
    Component, Manifest,
    catalog_meta::CatalogMeta,
    host::{LibraryFile, LibraryTier, WasmSearch, WasmSource},
};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

fn read_module(path: &Path) -> Result<Vec<u8>, String> {
    if !path.metadata().map_err(crate::error)?.is_file() {
        return Err("Choose a regular .wasm file.".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(crate::error)?
        .take(MAX_MODULE as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(crate::error)?;
    crate::check_binary(&bytes)?;
    Ok(bytes)
}

pub fn validate_wasm(bytes: &[u8]) -> Result<(), String> {
    Plugin::load(bytes).map(drop)
}

/// Check the ABI, identity and all saved instances of this dependency before
/// accepting bytes from a portable bundle.
pub fn validate_bundled_wasm<'a>(
    tools: impl IntoIterator<Item = &'a Component>,
    id: &str,
    version: &str,
    bytes: &[u8],
) -> Result<(), String> {
    Plugin::load_dependency(bytes, id, version, tools).map(drop)
}

/// Export the exact bytes admitted by the normal resolver. Reopening the
/// winning path would let a concurrent replacement bypass validation.
pub fn resolve_bundled_wasm(
    source: &impl WasmSource,
    candidates: &[LibraryFile],
    tools: &[&Component],
) -> Result<(PathBuf, Vec<u8>), String> {
    let mut bytes = Vec::new();
    let hit = resolve_candidates(source, candidates, tools.iter().copied(), |path| {
        bytes = read_module(path)?;
        Plugin::load(&bytes)
    })
    .map_err(|error| error.to_string())?;
    Ok((hit.path, bytes))
}

pub fn inspect_wasm_library(
    path: &Path,
) -> Result<(Manifest, String, Option<CatalogMeta>), String> {
    let bytes = read_module(path)?;
    let plugin = Plugin::load(&bytes)?;
    Ok((
        plugin.manifest,
        format!("{:x}", Sha256::digest(&bytes)),
        plugin.catalog_meta,
    ))
}

pub struct ResolvedWasm {
    pub plugin: Plugin,
    pub path: PathBuf,
    pub tier: LibraryTier,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ResolutionError {
    Missing(Vec<(PathBuf, String)>),
    Mismatch(Vec<(PathBuf, String)>),
}

impl ResolutionError {
    pub fn message(&self, translate: impl Fn(&str) -> String) -> String {
        let errors = match self {
            Self::Missing(e) | Self::Mismatch(e) => e,
        };
        if errors.is_empty() {
            return translate("No plugin path is recorded.");
        }
        errors
            .iter()
            .map(|(path, message)| format!("{}: {}", path.display(), translate(message)))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl std::fmt::Display for ResolutionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message(str::to_owned))
    }
}
impl std::error::Error for ResolutionError {}

/// Resolve an identity for browsing. Document loads use `resolve_candidates`
/// with the complete saved instances and the host's compilation cache.
pub fn resolve_wasm_source(
    source: &impl WasmSource,
    paths: &impl WasmSearch,
) -> Result<ResolvedWasm, ResolutionError> {
    resolve_candidates(
        source,
        &paths.wasm_candidates(source),
        std::iter::empty(),
        |path| Plugin::load(&read_module(path)?),
    )
}

pub fn resolve_candidates<'a>(
    source: &impl WasmSource,
    candidates: &[LibraryFile],
    components: impl Iterator<Item = &'a Component> + Clone,
    mut probe: impl FnMut(&Path) -> Result<Plugin, String>,
) -> Result<ResolvedWasm, ResolutionError> {
    let (id, version) = source.identity();
    let (primary, fallback) = source.hints();
    let mut errors = vec![];
    let mut mismatch = false;
    for LibraryFile { path, tier } in candidates {
        let scanned = matches!(tier, LibraryTier::Global | LibraryTier::Bundled);
        let named = [primary, fallback]
            .iter()
            .any(|hint| Path::new(hint).file_name() == path.file_name());
        let reason = match probe(path) {
            Ok(plugin) => {
                // Other identities are expected in a store. Never mistake them
                // for a broken explicit hint or hide a same-ID version mismatch.
                if scanned && plugin.manifest().id != id && !named {
                    continue;
                }
                match plugin.check_dependency(id, version, components.clone()) {
                    Ok(()) => {
                        return Ok(ResolvedWasm {
                            plugin,
                            path: path.clone(),
                            tier: *tier,
                        });
                    }
                    Err(reason) => {
                        mismatch = true;
                        reason
                    }
                }
            }
            Err(_) if scanned && !named => continue,
            Err(reason) => reason,
        };
        if errors.len() < 16 {
            errors.push((path.clone(), reason));
        }
    }
    Err(if mismatch {
        ResolutionError::Mismatch(errors)
    } else {
        ResolutionError::Missing(errors)
    })
}
