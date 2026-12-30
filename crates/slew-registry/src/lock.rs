//! Official release staging. A reviewed lock is the only source of URLs and
//! identities. No repository discovery, project resolution or preference reads.
use crate::{
    Error, MAX_MANIFEST, Result, Transport, TransportPolicy, check_cancelled,
    install::verify_module,
    manifest::{Object, decode, validate_module},
    parse_reference,
    transport::bounded_read,
};
use serde::Deserialize;
use slew_plugin_api::ABI_VERSION;
use slew_preferences::{repository::segment, storage::atomic_replace};
use std::{
    collections::HashSet,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
use url::Url;

pub const OFFICIAL_REPOSITORY: &str = "Zebraine/slew-plugins";
pub const OFFICIAL_MODULES: [&str; 7] = [
    "course",
    "display",
    "input",
    "lumen-io",
    "ttl",
    "ttl-combinational",
    "ttl-sequential",
];

#[derive(Debug)]
pub struct Lockfile {
    tag: String,
    entries: Vec<LockedModule>,
}

impl Lockfile {
    pub fn tag(&self) -> &str {
        &self.tag
    }

    pub fn entries(&self) -> &[LockedModule] {
        &self.entries
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockedModule {
    pub name: String,
    pub id: String,
    pub version: String,
    pub abi: u32,
    pub target_path: String,
    pub url: String,
    pub sha256: String,
    pub size: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    schema: u32,
    repository: String,
    tag: String,
    entries: Vec<Object<LockedModule>>,
}

pub fn read_lockfile(path: &Path, policy: TransportPolicy) -> Result<Lockfile> {
    if !path.metadata()?.is_file() {
        return Err(Error::Invalid("Expected a regular release lockfile"));
    }
    let bytes = bounded_read(
        fs::File::open(path)?,
        MAX_MANIFEST,
        &AtomicBool::new(false),
        &mut |_| {},
    )?;
    parse_lockfile(&bytes, policy)
}

pub fn parse_lockfile(bytes: &[u8], policy: TransportPolicy) -> Result<Lockfile> {
    let doc: Document = decode(bytes)?;
    if doc.schema != 1
        || doc.repository != OFFICIAL_REPOSITORY
        || !segment(&doc.tag, 128)
        || doc.tag.eq_ignore_ascii_case("latest")
        || doc.entries.len() != OFFICIAL_MODULES.len()
    {
        return Err(Error::Invalid(
            "Expected the seven official modules at a concrete release tag",
        ));
    }
    let prefix = format!(
        "https://github.com/{OFFICIAL_REPOSITORY}/releases/download/{}/",
        doc.tag
    );
    let mut identities = HashSet::new();
    let mut entries = Vec::new();
    for (name, Object(module)) in OFFICIAL_MODULES.into_iter().zip(doc.entries) {
        validate_module(&module.id, &module.version, &module.sha256, module.size)?;
        if module.abi != ABI_VERSION {
            return Err(Error::RequiresAbi(module.abi));
        }
        if module.name != name
            || module.target_path != format!("plugins/{name}/{name}.wasm")
            || !identities.insert((module.id.clone(), module.version.clone()))
        {
            return Err(Error::Invalid(
                "Invalid official module name, order, identity or path",
            ));
        }
        let url = parse_reference(&module.url, policy)?;
        if url.path().contains("/releases/latest/")
            || (url.scheme() == "https"
                && !module
                    .url
                    .strip_prefix(&prefix)
                    .is_some_and(slew_file::libraries::valid_wasm_filename))
        {
            return Err(Error::Invalid(
                "Expected an asset pinned to the official release",
            ));
        }
        entries.push(module);
    }
    Ok(Lockfile {
        tag: doc.tag,
        entries,
    })
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub reused: usize,
    pub downloaded: usize,
}

pub fn verify_lockfile_offline(root: &Path, lock: &Lockfile) -> Result<()> {
    let cancel = AtomicBool::new(false);
    for entry in &lock.entries {
        entry
            .verify_local(root, &cancel)
            .map_err(|e| entry.context(e))?;
    }
    Ok(())
}

/// Repair each missing or changed target independently, preserving the old
/// file on any verification or staging failure. File fixtures stay under root.
pub fn sync_lockfile(
    root: &Path,
    lock: &Lockfile,
    transport: &Transport,
    cancel: &AtomicBool,
) -> Result<SyncReport> {
    let mut report = SyncReport::default();
    for entry in &lock.entries {
        check_cancelled(cancel)?;
        match entry.verify_local(root, cancel) {
            Ok(()) => {
                report.reused += 1;
                continue;
            }
            Err(Error::Io(e)) if e.kind() == ErrorKind::NotFound => (),
            Err(Error::Size { .. } | Error::TooLarge(_) | Error::Digest) => (),
            Err(error) => return Err(entry.context(error)),
        }
        entry
            .download(root, transport, cancel)
            .map_err(|e| entry.context(e))?;
        report.downloaded += 1;
    }
    Ok(report)
}

impl LockedModule {
    fn context(&self, error: Error) -> Error {
        match error {
            Error::Cancelled => error,
            _ => Error::LockedModule {
                name: self.name.clone(),
                source: Box::new(error),
            },
        }
    }

    fn verify(&self, bytes: &[u8]) -> Result<()> {
        verify_module(bytes, self.size, &self.sha256, &self.id, &self.version)
    }

    fn verify_local(&self, root: &Path, cancel: &AtomicBool) -> Result<()> {
        let path = self.target(root)?;
        let bytes = bounded_read(
            fs::File::open(path)?,
            slew_plugin::MAX_MODULE,
            cancel,
            &mut |_| {},
        )?;
        self.verify(&bytes)
    }

    fn download(&self, root: &Path, transport: &Transport, cancel: &AtomicBool) -> Result<()> {
        let url = Url::parse(&self.url).map_err(|_| Error::InvalidUrl)?;
        let directory = if url.scheme() == "file" {
            Some(root.canonicalize()?)
        } else {
            None
        };
        let (_, bytes) = transport.download(
            url,
            directory.as_deref(),
            Some(self.size),
            cancel,
            &mut |_| {},
        )?;
        self.verify(&bytes)?;
        check_cancelled(cancel)?;
        let path = self.target(root)?;
        fs::create_dir_all(path.parent().expect("validated plugin path"))?;
        atomic_replace(&path, &bytes, None, || {
            check_cancelled(cancel)
                .and_then(|_| self.target(root))
                .map(drop)
                .map_err(|e| e.to_string())
        })
        .map_err(|reason| {
            check_cancelled(cancel)
                .err()
                .unwrap_or(Error::Publication(reason))
        })
    }

    // Fixed relative paths alone do not rule out a pre-existing directory
    // symlink that redirects an atomic rename outside the checkout.
    fn target(&self, root: &Path) -> Result<PathBuf> {
        let mut path = root.to_owned();
        for part in self.target_path.split('/') {
            path.push(part);
            match path.symlink_metadata() {
                Ok(meta) => {
                    #[cfg(windows)]
                    {
                        use std::os::windows::fs::MetadataExt;
                        if meta.file_attributes() & 0x400 != 0 {
                            return Err(Error::Invalid("Unsafe plugin staging path"));
                        }
                    }
                    if (part.ends_with(".wasm") && !meta.is_file())
                        || (!part.ends_with(".wasm") && !meta.is_dir())
                    {
                        return Err(Error::Invalid("Unsafe plugin staging path"));
                    }
                }
                Err(e) if e.kind() == ErrorKind::NotFound => (),
                Err(e) => return Err(e.into()),
            }
        }
        Ok(path)
    }
}
