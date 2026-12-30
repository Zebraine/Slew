use super::{MAX_BYTES, Path, PathBuf, extension, fs, parse_native, read, sha256};
use std::io::{self, ErrorKind, Write};

#[derive(Debug)]
pub enum InstallError {
    Invalid(String),
    Store(super::StoreError),
    Conflict(PathBuf),
    Io(io::Error),
}

impl From<io::Error> for InstallError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(reason) => f.write_str(reason),
            Self::Conflict(path) => write!(f, "A different library exists at {}.", path.display()),
            Self::Io(error) => error.fmt(f),
            Self::Store(error) => error.fmt(f),
        }
    }
}
impl std::error::Error for InstallError {}

#[derive(Debug)]
pub struct InstalledLibrary {
    pub path: PathBuf,
    pub sha256: String,
    pub changed: bool,
}

/// The host supplies `slew_plugin::store::validate_wasm` so the codec stays
/// independent of Wasmtime. Validate the exact bytes staged for publication.
pub fn install_library_file(
    source_path: &Path,
    user_dir: &Path,
    force: bool,
    validate_wasm: impl FnOnce(&[u8]) -> Result<(), String>,
) -> Result<InstalledLibrary, InstallError> {
    let bytes = read(source_path, MAX_BYTES)?;
    if extension(source_path, "lrs") {
        parse_native(&bytes).map_err(|e| InstallError::Invalid(e.0))?;
    } else if extension(source_path, "wasm") {
        validate_wasm(&bytes).map_err(InstallError::Invalid)?;
    } else {
        return Err(InstallError::Invalid(
            "Expected a .lrs or .wasm library.".into(),
        ));
    }
    let path = user_dir.join(
        source_path
            .file_name()
            .ok_or_else(|| InstallError::Invalid("Missing library filename.".into()))?,
    );
    fs::create_dir_all(user_dir)?;
    let _writer = super::StoreWriter::acquire(user_dir).map_err(InstallError::Store)?;
    publish(user_dir, path, &bytes, force, || false)
}

/// ADR 0025 portable basename. The store never derives a path from an asset URL.
pub fn valid_wasm_filename(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    name.len() <= 128
        && name.ends_with(".wasm")
        && name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !matches!(
            stem.as_bytes(),
            [b'C', b'O', b'M', b'1'..=b'9'] | [b'L', b'P', b'T', b'1'..=b'9']
        )
}

/// Publish a previously verified module. The host recognizes matching Describe
/// identities in existing modules, keeping the codec independent of Wasmtime.
pub fn install_wasm_bytes(
    user_dir: &Path,
    filename: &str,
    bytes: &[u8],
    mut same_identity: impl FnMut(&[u8]) -> bool,
    cancelled: impl Fn() -> bool,
) -> Result<InstalledLibrary, InstallError> {
    const MAX_WASM: usize = 4 * 1024 * 1024;
    if !valid_wasm_filename(filename) || !(1..=MAX_WASM).contains(&bytes.len()) {
        return Err(InstallError::Invalid(
            "Invalid module filename or size.".into(),
        ));
    }
    check_cancelled(&cancelled)?;
    fs::create_dir_all(user_dir)?;
    let _writer = super::StoreWriter::acquire(user_dir).map_err(InstallError::Store)?;
    let path = user_dir.join(filename);
    check_conflicts(user_dir, &[filename], &[], &mut same_identity, &cancelled)?;
    publish(user_dir, path, bytes, false, cancelled)
}

fn check_cancelled(cancelled: impl Fn() -> bool) -> Result<(), InstallError> {
    if cancelled() {
        return Err(InstallError::Store(super::StoreError::Cancelled));
    }
    Ok(())
}

pub(super) fn publish(
    user_dir: &Path,
    path: PathBuf,
    bytes: &[u8],
    force: bool,
    cancelled: impl Fn() -> bool,
) -> Result<InstalledLibrary, InstallError> {
    check_cancelled(&cancelled)?;
    let digest = sha256(bytes);
    let result = |changed| InstalledLibrary {
        path: path.clone(),
        sha256: digest.clone(),
        changed,
    };
    let existing = || -> Result<Option<InstalledLibrary>, InstallError> {
        match fs::symlink_metadata(&path) {
            Ok(meta) if !meta.is_file() || super::store::link(&meta) => {
                Err(InstallError::Conflict(path.clone()))
            }
            Ok(meta) => {
                if meta.len() == bytes.len() as u64 && read(&path, MAX_BYTES)? == bytes {
                    Ok(Some(result(false)))
                } else if !force {
                    Err(InstallError::Conflict(path.clone()))
                } else {
                    Ok(None)
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    };
    if let Some(installed) = existing()? {
        return Ok(installed);
    }
    let nonce = getrandom::u64().map_err(|e| io::Error::other(e.to_string()))?;
    let temp = user_dir.join(format!(".slew-{nonce:016x}.tmp"));
    let mut file = fs::File::create_new(&temp)?;
    let published = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        check_cancelled(&cancelled)?;
        if force {
            fs::rename(&temp, &path)?;
        } else {
            // A competing publisher must never be clobbered between check and commit.
            match fs::hard_link(&temp, &path) {
                Ok(()) => (),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                    return existing()?.ok_or_else(|| InstallError::Conflict(path.clone()));
                }
                Err(e) => return Err(e.into()),
            }
        }
        Ok(result(true))
    })();
    let _ = fs::remove_file(temp);
    published
}

pub(super) fn check_conflicts(
    user_dir: &Path,
    filenames: &[&str],
    deleted: &[super::StoreEntry],
    mut same_identity: impl FnMut(&[u8]) -> bool,
    cancelled: impl Fn() -> bool,
) -> Result<(), InstallError> {
    const MAX_WASM: usize = 4 * 1024 * 1024;
    // Cover the same two subdirectory levels as discovery. A writer must
    // refuse an incomplete scan rather than silently missing an identity.
    let mut dirs = vec![(user_dir.to_owned(), 0)];
    let mut entries = 0;
    let mut modules = filenames.len();
    if modules > super::MAX_LIBRARY_FILES {
        return Err(InstallError::Invalid("Too many installed modules.".into()));
    }
    while let Some((dir, depth)) = dirs.pop() {
        for item in fs::read_dir(dir)? {
            check_cancelled(&cancelled)?;
            entries += 1;
            if entries > super::MAX_ENTRIES {
                return Err(InstallError::Invalid(
                    "Library store scan limit exceeded.".into(),
                ));
            }
            let other = item?.path();
            if deleted.iter().any(|e| e.path() == other) {
                continue;
            }
            if depth == 0
                && let Some(name) = other.file_name()
            {
                if filenames.iter().any(|&filename| name == filename) {
                    continue;
                }
                if filenames
                    .iter()
                    .any(|&filename| name.eq_ignore_ascii_case(filename))
                {
                    return Err(InstallError::Conflict(other));
                }
            }
            let meta = other.symlink_metadata()?;
            if super::store::link(&meta) {
                continue;
            }
            if meta.is_dir() && depth < 2 {
                dirs.push((other, depth + 1));
            } else if meta.is_file() && extension(&other, "wasm") {
                modules += 1;
                if modules > super::MAX_LIBRARY_FILES {
                    return Err(InstallError::Invalid("Too many installed modules.".into()));
                }
                if meta.len() <= MAX_WASM as u64 && same_identity(&read(&other, MAX_WASM)?) {
                    return Err(InstallError::Conflict(other));
                }
            }
        }
    }
    Ok(())
}
