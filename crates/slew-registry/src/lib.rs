//! Explicit, synchronous repository operations. Never invoked by project resolution.
#![forbid(unsafe_code)]

mod install;
mod lock;
mod manifest;
#[cfg(test)]
mod tests;
mod transport;
mod urls;

pub use install::{download_entry, fetch_manifest, install_entry, pull_from_repository};
pub use lock::{
    LockedModule, Lockfile, OFFICIAL_MODULES, OFFICIAL_REPOSITORY, SyncReport, parse_lockfile,
    read_lockfile, sync_lockfile, verify_lockfile_offline,
};
pub use manifest::{Entry, Manifest, parse_manifest};
use std::sync::atomic::{AtomicBool, Ordering};
pub use transport::{Progress, Transport};
pub use urls::{TransportPolicy, parse_reference};

pub const MAX_MANIFEST: usize = 1024 * 1024;
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Invalid or disallowed repository URL")]
    InvalidUrl,
    #[error("Too many redirects")]
    RedirectLimit,
    #[error("Unsupported HTTP response encoding")]
    Encoding,
    #[error("Download failed: {0}")]
    Http(#[from] ureq::Error),
    #[error("Unexpected HTTP status {0}")]
    Status(u16),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("Invalid repository JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Invalid(&'static str),
    #[error("Unsupported repository entry kind: {0}")]
    UnsupportedKind(String),
    #[error("Requires ABI {0}")]
    RequiresAbi(u32),
    #[error("Requires Slew {0} or later")]
    RequiresSlew(String),
    #[error("Exceeded {0} byte limit")]
    TooLarge(usize),
    #[error("Expected {expected} bytes, received {actual}")]
    Size { expected: usize, actual: usize },
    #[error("Module SHA-256 mismatch")]
    Digest,
    #[error("Invalid plugin: {0}")]
    Plugin(String),
    #[error(transparent)]
    Install(#[from] slew_file::libraries::InstallError),
    #[error("Locked module {name}: {source}")]
    LockedModule { name: String, source: Box<Error> },
    #[error("Could not publish locked module: {0}")]
    Publication(String),
    #[error("Cancelled")]
    Cancelled,
}

fn check_cancelled(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    Ok(())
}
