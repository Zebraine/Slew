//! Opt-in storage for Wasmtime compilations. The host supplies its private cache
//! directory, independently of document paths. The OS user and administrator are trusted.
use crate::{Plugin, Result};
use sha2::{Digest, Sha256};
use std::path::Path;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use linux::set_for_test;
mod memory;
pub use memory::ModuleMemoryCache;

// Only ABI 4 Wasmtime reaches either cache. The engine build, target, Speed,
// fuel metering, admission validation and import policy are fixed in this process.
// Persistent keys also include Wasmtime's compatibility hash.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    digest: [u8; 32],
    len: usize,
    fuel: u64,
    compact: bool,
}

impl Key {
    fn new(bytes: &[u8]) -> Self {
        Self {
            digest: Sha256::digest(bytes).into(),
            len: bytes.len(),
            fuel: crate::FUEL,
            compact: false,
        }
    }
}

/// A hit comes from disk unless explicitly marked as a RAM hit. A miss compiled
/// from source. Bypass and rebuild report problems with the optional disk cache.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    RamHit,
    Hit,
    Miss,
    Rebuilt(String),
    Bypassed(String),
}

impl Outcome {
    /// Path-free labels for opt-in load telemetry.
    pub fn label(&self) -> &'static str {
        match self {
            Self::RamHit => "ram-hit",
            Self::Hit => "disk-hit",
            Self::Miss => "miss",
            Self::Rebuilt(_) => "rebuilt",
            Self::Bypassed(_) => "bypass",
        }
    }

    pub fn warning(&self) -> Option<&str> {
        match self {
            Self::Rebuilt(reason) | Self::Bypassed(reason) => Some(reason),
            Self::RamHit | Self::Hit | Self::Miss => None,
        }
    }
}

/// Compile or open using Wasmtime, then run the usual manifest and ABI admission.
/// Project loaders must still call `Plugin::check_dependency` with their saved definitions.
pub fn load(bytes: &[u8], directory: &Path) -> Result<(Plugin, Outcome)> {
    load_with_cache(bytes, Some(directory), None, false)
}

impl ModuleMemoryCache {
    /// RAM-only loading for many concurrent instances, reserving 16 MiB per
    /// linear memory plus guard pages. The guest limits and ABI are unchanged.
    pub fn load_compact(&self, bytes: &[u8]) -> Result<Plugin> {
        self.load_compact_with_cache(bytes, None)
            .map(|(plugin, _)| plugin)
    }

    /// Compact reservations apply on disk hits, misses and all uncached fallback paths.
    pub fn load_compact_with_cache(
        &self,
        bytes: &[u8],
        directory: Option<&Path>,
    ) -> Result<(Plugin, Outcome)> {
        load_with_cache(bytes, directory, Some(self), true)
    }

    /// Pass bytes freshly read from the selected path. The caller must still
    /// check the saved identity, version and definitions via `Plugin::check_dependency`.
    /// Supply a private host directory to enable disk reuse on RAM misses.
    pub fn load(&self, bytes: &[u8], directory: Option<&Path>) -> Result<(Plugin, Outcome)> {
        load_with_cache(bytes, directory, Some(self), false)
    }
}

fn load_with_cache(
    bytes: &[u8],
    directory: Option<&Path>,
    memory: Option<&ModuleMemoryCache>,
    compact: bool,
) -> Result<(Plugin, Outcome)> {
    crate::check_binary(bytes)?;
    let key = Key {
        compact,
        ..Key::new(bytes)
    };
    let load = || load_native(bytes, directory, key);
    match memory {
        Some(cache) => cache.get_or_load(key, load),
        None => load(),
    }
}

fn compile_uncached(module: crate::admission::Validated<'_>, compact: bool) -> Result<Plugin> {
    if !compact {
        return Plugin::compile(module);
    }
    let engine = crate::backend::Engine::new(&crate::backend::compact_wasmtime_config())
        .map_err(crate::error)?;
    Plugin::from_module(crate::backend::compile(&engine, module)?)
}

fn load_native(bytes: &[u8], directory: Option<&Path>, key: Key) -> Result<(Plugin, Outcome)> {
    let module = crate::admission::validate(bytes)?;
    let compile = || compile_uncached(module, key.compact);
    let Some(directory) = directory else {
        return Ok((compile()?, Outcome::Miss));
    };
    #[cfg(target_os = "linux")]
    let reason = match linux::prepare(directory, key) {
        Ok(cache) => return cache.load(module),
        Err(error) => error.to_string(),
    };
    #[cfg(not(target_os = "linux"))]
    let reason = {
        let _ = (directory, key);
        "Private Wasmtime disk cache unavailable in this build".into()
    };
    Ok((compile()?, Outcome::Bypassed(reason)))
}
