//! Opt-in storage for Wasmtime compilations. The host supplies its private cache
//! directory, independently of document paths. The OS user and administrator are trusted.
use crate::{Declaration, Engine, Plugin, Result, WasmEngine};
use sha2::{Digest, Sha256};
use std::path::Path;

#[cfg(all(feature = "wasmtime-cache", target_os = "linux"))]
mod linux;
#[cfg(all(test, feature = "wasmtime-cache", target_os = "linux"))]
pub(crate) use linux::set_for_test;
mod memory;
pub use memory::ModuleMemoryCache;

// Only ABI 4 Wasmtime reaches either cache. The engine build, target, Speed,
// fuel metering, wasmi validation and import policy are fixed in this process.
// Persistent keys also include Wasmtime's compatibility hash.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    digest: [u8; 32],
    len: usize,
    fuel: u64,
}

impl Key {
    fn new(bytes: &[u8]) -> Self {
        Self {
            digest: Sha256::digest(bytes).into(),
            len: bytes.len(),
            fuel: crate::FUEL,
        }
    }
}

/// A hit comes from disk unless explicitly marked as a RAM hit. A miss compiled
/// from source. Bypass and rebuild report problems with the optional disk cache.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    LegacyWasmi,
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
            Self::LegacyWasmi => "legacy-wasmi",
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
            Self::LegacyWasmi | Self::RamHit | Self::Hit | Self::Miss => None,
        }
    }
}

/// Compile or open using Wasmtime, then run the usual manifest and ABI admission.
/// Project loaders must still call `Plugin::check_dependency` with their saved definitions.
#[cfg(feature = "wasmtime-cache")]
pub fn load(bytes: &[u8], directory: &Path) -> Result<(Plugin, Outcome)> {
    load_with_cache(bytes, Some(directory), None)
}

impl ModuleMemoryCache {
    /// Pass bytes freshly read from the selected path. The caller must still
    /// check the saved identity, version and definitions via `Plugin::check_dependency`.
    /// Supply a private host directory to enable disk reuse on RAM misses.
    pub fn load(&self, bytes: &[u8], directory: Option<&Path>) -> Result<(Plugin, Outcome)> {
        load_with_cache(bytes, directory, Some(self))
    }
}

fn load_with_cache(
    bytes: &[u8],
    directory: Option<&Path>,
    memory: Option<&ModuleMemoryCache>,
) -> Result<(Plugin, Outcome)> {
    let declaration = Declaration::read(bytes)?;
    if declaration.select(WasmEngine::Wasmtime)? == WasmEngine::Wasmi {
        return Ok((Plugin::load(bytes)?, Outcome::LegacyWasmi));
    }
    let key = Key::new(bytes);
    let load = || load_native(bytes, declaration, directory, key);
    match memory {
        Some(cache) => cache.get_or_load(key, declaration, load),
        None => load(),
    }
}

fn load_native(
    bytes: &[u8],
    declaration: Declaration,
    directory: Option<&Path>,
    key: Key,
) -> Result<(Plugin, Outcome)> {
    let compile = || {
        Plugin::from_module(
            Engine::new(WasmEngine::Wasmtime)?.compile(bytes)?,
            declaration,
        )
    };
    let Some(directory) = directory else {
        return Ok((compile()?, Outcome::Miss));
    };
    #[cfg(all(feature = "wasmtime-cache", target_os = "linux"))]
    let reason = match linux::prepare(directory, key) {
        Ok(cache) => return cache.load(bytes, declaration),
        Err(error) => error.to_string(),
    };
    #[cfg(not(all(feature = "wasmtime-cache", target_os = "linux")))]
    let reason = {
        let _ = (directory, key);
        "Private Wasmtime disk cache unavailable in this build".into()
    };
    Ok((compile()?, Outcome::Bypassed(reason)))
}
