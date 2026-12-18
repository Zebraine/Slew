use super::{Key, Outcome};
use crate::{Plugin, backend};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    hash::{Hash, Hasher},
    io::{self, ErrorKind, Read, Write},
    os::unix::fs::{DirBuilderExt, DirEntryExt, MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
};

// Layout v2 has its own file names and a checksummed type/version tag. Keep the
// compilation fingerprint stable; v1 slot-* files are never opened or replaced.
const SETS: u8 = 16;
const WAYS: u8 = 2;
const HEADER: &[u8] = b"LRSW\x02";
const MAX_RECORD: usize = 16 * 1024 * 1024;
const DOMAIN: &[u8] = b"logisim-rs/wasmtime-cache/v1/36.0.20\0";

fn invalid(reason: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, reason)
}

struct Fingerprint(Sha256);

impl Hasher for Fingerprint {
    fn write(&mut self, data: &[u8]) {
        self.0.update(data);
    }
    fn finish(&self) -> u64 {
        u64::from_be_bytes(self.0.clone().finalize()[..8].try_into().unwrap())
    }
}

fn key(engine: &wasmtime::Engine, source: Key) -> [u8; 32] {
    let mut hash = Fingerprint(Sha256::new_with_prefix(DOMAIN));
    engine.precompile_compatibility_hash().hash(&mut hash);
    hash.write(&source.fuel.to_le_bytes());
    hash.write(&[u8::from(source.compact)]);
    hash.write(&source.digest);
    hash.0.finalize().into()
}

#[cfg(test)]
pub(crate) fn set_for_test(engine: &wasmtime::Engine, wasm: &[u8]) -> u8 {
    key(engine, Key::new(wasm))[0] % SETS
}

fn private_root(path: &Path, uid: u32) -> io::Result<()> {
    if !path.is_absolute()
        || path.parent().is_none()
        || path.components().any(|c| c == Component::ParentDir)
    {
        return Err(invalid(
            "Expected an absolute private cache path without traversal",
        ));
    }
    let system_owner = fs::metadata("/")?.uid();
    let mut part = PathBuf::new();
    for component in path.components() {
        part.push(component);
        let meta = match fs::symlink_metadata(&part) {
            Err(e) if e.kind() == ErrorKind::NotFound => {
                match DirBuilder::new().mode(0o700).create(&part) {
                    Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e),
                    _ => (),
                }
                fs::symlink_metadata(&part)?
            }
            result => result?,
        };
        // The sticky system /tmp can host a private experiment directory even inside
        // a user namespace where the mount owner has an unmapped uid.
        let system_tmp =
            part == Path::new("/tmp") && meta.uid() == system_owner && meta.mode() & 0o1000 != 0;
        let owned = meta.uid() == uid || meta.uid() == 0 || part == Path::new("/");
        if !meta.is_dir()
            || !(system_tmp || owned && meta.mode() & 0o022 == 0)
            || (part == path && (meta.uid() != uid || meta.mode() & 0o777 != 0o700))
        {
            return Err(invalid("Untrusted cache directory or permissions"));
        }
    }
    Ok(())
}

struct Scratch(PathBuf);

impl Scratch {
    // Wasmtime's background cleanup may unlink any unfamiliar file under
    // its cache root. Keep the host's pending rename outside that namespace.
    fn upstream(&self) -> PathBuf {
        self.0.join("wasmtime")
    }

    fn modules(&self) -> PathBuf {
        self.upstream().join("modules")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // Wasmtime's maintenance thread can still be writing stats by absolute path.
        // Detach its namespace before walking the directory for deletion. The worker
        // never recreates missing directories, and this random name is never reused.
        let retired = self.0.with_extension("retired");
        if let Err(e) = fs::rename(&self.0, &retired).and_then(|()| fs::remove_dir_all(&retired)) {
            eprintln!("Could not remove temporary Wasmtime cache: {e}");
        }
    }
}

pub(super) struct Cache {
    scratch: Scratch,
    root: PathBuf,
    key: [u8; 32],
    uid: u32,
    cache: wasmtime::Cache,
    engine: backend::Engine,
    compact: bool,
}

// Pass only a newly created private directory to Wasmtime. Its asynchronous housekeeping
// and unverified on-disk format never have access to the directory of published records.
pub(super) fn prepare(root: &Path, source: Key) -> io::Result<Cache> {
    let uid = fs::metadata("/proc/self")?.uid();
    private_root(root, uid)?;
    let mut random = [0; 16];
    File::open("/dev/urandom")?.read_exact(&mut random)?;
    let stage = root.join(format!(".open-{:032x}", u128::from_be_bytes(random)));
    DirBuilder::new().mode(0o700).create(&stage)?;
    let scratch = Scratch(stage);
    let mut options = wasmtime::CacheConfig::new();
    DirBuilder::new().mode(0o700).create(scratch.upstream())?;
    options.with_directory(scratch.upstream());
    let cache = wasmtime::Cache::new(options)
        .map_err(|_| io::Error::other("Could not initialize private Wasmtime cache"))?;
    let mut config = if source.compact {
        backend::compact_wasmtime_config()
    } else {
        backend::wasmtime_config()
    };
    config.cache(Some(cache.clone()));
    let engine = wasmtime::Engine::new(&config)
        .map_err(|_| io::Error::other("Could not initialize cache-enabled Wasmtime engine"))?;
    let key = key(&engine, source);
    Ok(Cache {
        root: root.to_owned(),
        scratch,
        compact: source.compact,
        key,
        uid,
        cache,
        engine,
    })
}

// Only two upstream cache path components enter a record; neither can name another path.
fn artifact_names(bytes: &[u8]) -> io::Result<(&str, &str)> {
    let names = std::str::from_utf8(bytes)
        .ok()
        .and_then(|s| s.split_once('/'));
    let Some((dir, file)) = names else {
        return Err(invalid("Invalid cache artifact path"));
    };
    let valid = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_');
    if !dir.starts_with("wasmtime-")
        || dir.len() > 100
        || !dir.bytes().all(|c| valid(c) || c == b'.')
        || file.len() != 43
        || !file.bytes().all(valid)
    {
        return Err(invalid("Invalid Wasmtime cache artifact name"));
    }
    Ok((dir, file))
}

fn listed<T>(entry: io::Result<T>) -> io::Result<Option<T>> {
    match entry {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        result => result.map(Some),
    }
}

fn limited(file: File) -> io::Result<Vec<u8>> {
    if file.metadata()?.len() > MAX_RECORD as u64 {
        return Err(invalid("Oversized cache record"));
    }
    let mut bytes = Vec::new();
    file.take(MAX_RECORD as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_RECORD {
        return Err(invalid("Oversized cache record"));
    }
    Ok(bytes)
}

enum Slot {
    Occupied,
    Empty,
    Damaged(io::Error),
    Match(Vec<u8>),
}

impl Cache {
    fn read_slot(&self, path: &Path) -> io::Result<Slot> {
        let record = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
        {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Slot::Empty),
            result => result?,
        };
        let meta = record.metadata()?;
        if !meta.is_file()
            || meta.uid() != self.uid
            || meta.nlink() != 1
            || meta.mode() & 0o777 != 0o600
        {
            return Err(io::Error::new(
                ErrorKind::PermissionDenied,
                "Untrusted cache entry",
            ));
        }
        let bytes = limited(record)?;
        let Some((digest, body)) = bytes.split_at_checked(32) else {
            return Err(invalid("Truncated cache record"));
        };
        if Sha256::digest(body)[..] != *digest {
            return Err(invalid("Cache record checksum mismatch"));
        }
        let Some((key, rest)) = body.split_at_checked(32) else {
            return Err(invalid("Truncated cache key"));
        };
        if !rest.starts_with(HEADER) {
            return Err(invalid("Invalid cache record type or version"));
        }
        if key != self.key {
            return Ok(Slot::Occupied);
        }
        Ok(Slot::Match(bytes))
    }

    // Prefer an exact match, then a damaged or empty record. When both ways
    // contain other keys, a second fingerprint byte breaks the tie deterministically.
    fn lookup(&self) -> io::Result<(PathBuf, Slot)> {
        let set = self.key[0] % SETS;
        let mut candidate = None;
        for way in 0..WAYS {
            let path = self.root.join(format!("v2-{set:02x}-{way}"));
            let slot = match self.read_slot(&path) {
                Err(e) if e.kind() == ErrorKind::InvalidData => Slot::Damaged(e),
                result => result?,
            };
            match (&slot, &candidate) {
                (Slot::Match(_), _) => return Ok((path, slot)),
                (_, None) | (Slot::Damaged(_), _) | (Slot::Empty, Some((_, Slot::Occupied))) => (),
                (Slot::Occupied, Some((_, Slot::Occupied))) if way == self.key[1] % WAYS => (),
                _ => continue,
            }
            candidate = Some((path, slot));
        }
        Ok(candidate.expect("non-empty set"))
    }

    // Linux flock on the private directory coordinates separate processes
    // without creating a lock file. Never hold it across compilation or guest work.
    fn directory(&self) -> io::Result<File> {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
            .open(&self.root)
    }

    fn restore(&self) -> io::Result<Option<File>> {
        let bytes = {
            let directory = self.directory()?;
            directory.lock_shared()?;
            match self.lookup()?.1 {
                Slot::Match(bytes) => bytes,
                Slot::Damaged(error) => return Err(error),
                Slot::Empty | Slot::Occupied => return Ok(None),
            }
        };
        let artifact = &bytes[64 + HEADER.len()..];
        let split = artifact
            .iter()
            .take(150)
            .position(|&b| b == b'\n')
            .ok_or_else(|| invalid("Invalid cache record header"))?;
        let (dir, file) = artifact_names(&artifact[..split])?;
        let dir = self.scratch.modules().join(dir);
        fs::create_dir_all(&dir)?;
        let mut restored = File::create_new(dir.join(file))?;
        restored.write_all(&artifact[split + 1..])?;
        Ok(Some(restored))
    }

    fn publish(&self, restored: Option<&File>) -> io::Result<()> {
        if self.cache.cache_misses() == 0 {
            return Err(invalid("Wasmtime could not persist the compiled artifact"));
        }
        // The upstream cache may select a new compiler directory (e.g. a debug rebuild).
        // Only publish its fresh atomic replacement, never the input that just missed.
        let previous_inode = restored.map(File::metadata).transpose()?.map(|m| m.ino());
        let modules = self.scratch.modules();
        for directory in fs::read_dir(modules)? {
            let directory = directory?;
            // The background cache worker can retire temporary stats entries
            // during iteration. Filter names before metadata and tolerate only
            // vanished entries inside this private scratch tree.
            if !directory
                .file_name()
                .as_encoded_bytes()
                .starts_with(b"wasmtime-")
                || !listed(directory.file_type())?.is_some_and(|ty| ty.is_dir())
            {
                continue;
            }
            let Some(files) = listed(fs::read_dir(directory.path()))? else {
                continue;
            };
            for file in files {
                let file = file?;
                let names = format!(
                    "{}/{}",
                    directory.file_name().to_string_lossy(),
                    file.file_name().to_string_lossy()
                );
                if Some(file.ino()) == previous_inode
                    || artifact_names(names.as_bytes()).is_err()
                    || !listed(file.file_type())?.is_some_and(|ty| ty.is_file())
                {
                    continue;
                }
                let Some(artifact) = listed(File::open(file.path()))? else {
                    continue;
                };
                let payload = limited(artifact)?;
                if payload.len() + 65 + HEADER.len() + names.len() > MAX_RECORD {
                    return Err(invalid("Compiled artifact exceeds slot budget"));
                }
                let mut digest = Sha256::new();
                digest.update(self.key);
                digest.update(HEADER);
                digest.update(names.as_bytes());
                digest.update(b"\n");
                digest.update(&payload);
                let tmp = self.scratch.0.join("publish");
                let mut f = OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .mode(0o600)
                    .open(&tmp)?;
                f.write_all(&digest.finalize())?;
                f.write_all(&self.key)?;
                f.write_all(HEADER)?;
                writeln!(f, "{names}")?;
                f.write_all(&payload)?;
                // Recheck the set after compilation: a concurrent writer may
                // have filled the previously free way, even with this same key.
                let directory = self.directory()?;
                directory.lock()?;
                let (entry, _) = self.lookup()?;
                return fs::rename(tmp, entry);
            }
        }
        Err(invalid("Wasmtime did not produce a cacheable artifact"))
    }

    pub(super) fn load(
        self,
        wasm: crate::admission::Validated<'_>,
    ) -> crate::Result<(Plugin, Outcome)> {
        let restored = self.restore();
        // On an I/O/permission error abandon the scratch tree, including any partial copy.
        if let Err(e) = &restored
            && e.kind() != ErrorKind::InvalidData
        {
            return Ok((
                super::compile_uncached(wasm, self.compact)?,
                Outcome::Bypassed(e.to_string()),
            ));
        }
        let plugin = Plugin::from_module(backend::compile(&self.engine, wasm)?)?;
        let status = if self.cache.cache_hits() == 1 {
            Outcome::Hit
        } else if let Err(e) = self.publish(restored.as_ref().ok().and_then(Option::as_ref)) {
            Outcome::Bypassed(e.to_string())
        } else {
            match restored {
                Err(e) => Outcome::Rebuilt(e.to_string()),
                Ok(Some(_)) => Outcome::Rebuilt("Wasmtime rejected the stored artifact".into()),
                Ok(None) => Outcome::Miss,
            }
        };
        Ok((plugin, status))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn key_changes_with_source_fuel_and_compiler_options() {
        let mut config = backend::wasmtime_config();
        let initial = wasmtime::Engine::new(&config).unwrap();
        let source = Key::new(b"module one");
        let id = key(&initial, source);
        assert_ne!(
            id,
            key(
                &initial,
                Key {
                    compact: true,
                    ..source
                }
            )
        );
        assert_ne!(id, key(&initial, Key::new(b"module two")));
        assert_ne!(
            id,
            key(
                &initial,
                Key {
                    fuel: source.fuel + 1,
                    ..source
                }
            )
        );
        assert_eq!(id, key(&wasmtime::Engine::new(&config).unwrap(), source));
        config.consume_fuel(false);
        assert_ne!(id, key(&wasmtime::Engine::new(&config).unwrap(), source));
        config
            .consume_fuel(true)
            .cranelift_opt_level(wasmtime::OptLevel::None);
        assert_ne!(id, key(&wasmtime::Engine::new(&config).unwrap(), source));
    }
}
