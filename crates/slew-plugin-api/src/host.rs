//! Host-side dependency descriptors, independent of module loading and filesystem access.
//! These do not cross the guest ABI.
use std::path::PathBuf;

/// Borrow a document dependency without depending on the document model.
pub trait WasmSource {
    fn identity(&self) -> (&str, &str);
    fn hints(&self) -> (&str, &str);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryTier {
    Project,
    Global,
    Bundled,
    Fallback,
    LegacyDirectory,
}

impl LibraryTier {
    pub fn is_fallback(self) -> bool {
        matches!(self, Self::Fallback | Self::LegacyDirectory)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryFile {
    pub path: PathBuf,
    pub tier: LibraryTier,
}

/// The host controls search policy. Only the plugin runtime admits modules.
pub trait WasmSearch {
    fn wasm_candidates(&self, source: &impl WasmSource) -> Vec<LibraryFile>;
}
