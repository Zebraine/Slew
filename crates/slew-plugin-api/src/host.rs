//! Host-side dependency descriptors, independent of module loading and filesystem access.
//! These do not cross the guest ABI.
use std::path::PathBuf;

/// Document dependency, resolved by the desktop relative to the circuit's directory.
/// `fallback` normally retains the absolute location for files moved separately.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginSource {
    pub plugin: String,
    pub version: String,
    pub path: String,
    #[serde(default)]
    pub fallback: String,
}
impl PluginSource {
    pub fn validate(&self) -> Result<(), String> {
        let identity = |s: &str| {
            !s.is_empty()
                && s.len() <= 128
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        };
        if !identity(&self.plugin)
            || !identity(&self.version)
            || [&self.path, &self.fallback]
                .iter()
                .any(|p| p.len() > 4096 || p.contains('\0'))
        {
            return Err("Invalid plugin source.".into());
        }
        Ok(())
    }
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
    fn wasm_candidates(&self, source: &PluginSource) -> Vec<LibraryFile>;
}
