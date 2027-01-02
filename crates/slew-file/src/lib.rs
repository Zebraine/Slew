//! Native v1–v4 CBOR projects, portable bundles and library storage.
pub mod bundle;
mod format;
mod hex;
pub mod libraries;
pub mod native;
#[cfg(test)]
mod tests;
mod validate;

pub use format::{is_project_path, rebase_plugin_sources, rebase_portable_plugin_sources};
pub use hex::{HexError, parse_hex, serialize_hex, visit_hex};
pub use libraries::rebase_circuit_libraries;
pub use native::{parse_native, serialize_native, validate_component};
pub use slew_core::Project as Document;

pub const MAX_BYTES: usize = 8 * 1024 * 1024;
/// Project-wide budget, independent of the per-circuit topology budget.
pub use slew_core::{MAX_CIRCUIT_ITEMS, MAX_PROJECT_ITEMS as MAX_ITEMS};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(pub String);
impl From<validate::Invalid> for Error {
    fn from(invalid: validate::Invalid) -> Self {
        Self(invalid.0.into())
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}
type Result<T> = std::result::Result<T, Error>;

fn valid_point(p: slew_core::Point) -> bool {
    (-1_000_000..=1_000_000).contains(&p.x) && (-1_000_000..=1_000_000).contains(&p.y)
}
