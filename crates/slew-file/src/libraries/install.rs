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
    let digest = sha256(&bytes);
    let result = |changed| InstalledLibrary {
        path: path.clone(),
        sha256: digest.clone(),
        changed,
    };
    fs::create_dir_all(user_dir)?;
    let _writer = super::StoreWriter::acquire(user_dir).map_err(InstallError::Store)?;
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
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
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
