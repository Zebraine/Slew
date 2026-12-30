use crate::{
    Error, Manifest, Progress, Result, Transport, check_cancelled, parse_manifest, parse_reference,
};
use slew_file::libraries::{self, InstallError, InstalledLibrary, StoreError};
use slew_plugin::Plugin;
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
use url::Url;

pub fn fetch_manifest(
    reference: &str,
    transport: &Transport,
    cancel: &AtomicBool,
    mut progress: impl FnMut(Progress),
) -> Result<Manifest> {
    let url = parse_reference(reference, transport.policy)?;
    let (source, bytes) = transport.download(url, None, None, cancel, &mut progress)?;
    parse_manifest(&bytes, source.as_str(), transport.policy)
}

pub(crate) fn verify_module(
    bytes: &[u8],
    size: usize,
    sha256: &str,
    id: &str,
    version: &str,
) -> Result<()> {
    if bytes.len() != size {
        return Err(Error::Size {
            expected: size,
            actual: bytes.len(),
        });
    }
    if libraries::sha256(bytes) != sha256 {
        return Err(Error::Digest);
    }
    // load_dependency admits import-free Wasm through wasmparser before
    // compiling, validating ABI 5 Describe and matching the exact identity.
    Plugin::load_dependency(bytes, id, version, [])
        .map(drop)
        .map_err(Error::Plugin)
}

/// Install only a selection from the already validated manifest. Callers supply
/// their host library directory explicitly. No project state is involved.
pub fn install_entry(
    manifest: &Manifest,
    index: usize,
    store_root: &Path,
    transport: &Transport,
    cancel: &AtomicBool,
    mut progress: impl FnMut(Progress),
) -> Result<InstalledLibrary> {
    let bytes = download_entry(manifest, index, transport, cancel, &mut progress)?;
    let entry = &manifest.entries()[index];
    progress(Progress::Publishing);
    let installed = libraries::install_wasm_bytes(
        store_root,
        &entry.filename,
        &bytes,
        |other| {
            Plugin::load(other).is_ok_and(|plugin| {
                plugin.manifest().id == entry.id && plugin.manifest().version == entry.version
            })
        },
        || cancel.load(Ordering::Relaxed),
    );
    match installed {
        Err(InstallError::Store(StoreError::Cancelled)) => Err(Error::Cancelled),
        result => Ok(result?),
    }
}

pub fn pull_from_repository(
    reference: &str,
    id: &str,
    version: &str,
    store_root: &Path,
    transport: &Transport,
    cancel: &AtomicBool,
    mut progress: impl FnMut(Progress),
) -> Result<InstalledLibrary> {
    let manifest = fetch_manifest(reference, transport, cancel, &mut progress)?;
    let index = manifest
        .entries()
        .iter()
        .position(|e| e.id == id && e.version == version)
        .ok_or(Error::Invalid(
            "Repository does not list the requested module and version",
        ))?;
    install_entry(&manifest, index, store_root, transport, cancel, progress)
}

/// Verify a selected module without creating a store, taking a lease or
/// publishing anything. Batch consumers may validate all downloads first.
pub fn download_entry(
    manifest: &Manifest,
    index: usize,
    transport: &Transport,
    cancel: &AtomicBool,
    mut progress: impl FnMut(Progress),
) -> Result<Vec<u8>> {
    check_cancelled(cancel)?;
    let entry = manifest
        .entries()
        .get(index)
        .ok_or(Error::Invalid("Unknown repository entry"))?;
    entry.compatibility()?;
    let source_path = manifest.source.to_file_path().ok();
    let directory = source_path.as_deref().and_then(Path::parent);
    let url = Url::parse(&entry.url).map_err(|_| Error::InvalidUrl)?;
    let (_, bytes) = transport.download(url, directory, Some(entry.size), cancel, &mut progress)?;
    progress(Progress::Verifying);
    check_cancelled(cancel)?;
    verify_module(&bytes, entry.size, &entry.sha256, &entry.id, &entry.version)?;
    check_cancelled(cancel)?;
    Ok(bytes)
}
