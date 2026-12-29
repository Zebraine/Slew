//! Strict, transactional .circ library snapshots. Never execute an external library.
use slew_core::{LibraryImport, Project};
use slew_editor::{i18n::tr, tf};
use std::path::Path;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) fn load(path: &Path, destination: &Project) -> Result<LibraryImport, String> {
    prepare(path, destination, &Default::default())
}

pub(crate) fn prepare(
    path: &Path,
    destination: &Project,
    cancel: &crate::background::Cancellation,
) -> Result<LibraryImport, String> {
    let bytes = crate::storage::read(path)?;
    cancel.check()?;
    let text =
        std::str::from_utf8(&bytes).map_err(|e| format!("{}: {e}", tr("File is not UTF-8")))?;
    let mut source = slew_file::parse(text).map_err(|e| e.to_string())?;
    cancel.check()?;
    let absolute = path.canonicalize().map_err(|e| e.to_string())?;
    crate::plugins::absolutize(&mut source.document, &crate::plugins::base(Some(&absolute)));
    if !source.warnings.is_empty() {
        return Err(tf!(
            "Library import cancelled: unsupported content would be omitted.\n\n{}",
            source.warnings.join("\n")
        ));
    }
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    cancel.check()?;
    let imported = destination
        .with_library(&source.document, &name)
        .map_err(|e| tr(&e).to_owned())?;
    // Validate aggregate item/byte budgets and every serializable property before committing.
    cancel.check()?;
    if imported.project.uses_v2_features() {
        // XML cannot represent the destination's library metadata. Allocate any
        // missing persistent identities only on the temporary validation copy.
        crate::storage::Storage::new()
            .encode(slew_file::ProjectFormat::Lrs, &mut imported.project.clone())?;
    } else {
        slew_file::serialize(&imported.project).map_err(|e| e.to_string())?;
    }
    Ok(imported)
}
