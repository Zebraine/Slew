//! Bounded host-side library discovery. Opening a document never requires a live circuit source.
mod digest;
mod install;
pub(crate) mod store;
pub use store::{
    BatchWriter, Deletion, ManagedStore, StoreBatch, StoreEntry, StoreError, StorePublication,
    StoreWriter,
};
#[cfg(test)]
mod tests;

use crate::{Error, MAX_BYTES, Result, format::relative, parse_native};
pub use digest::sha256;
pub use install::{
    InstallError, InstalledLibrary, install_library_file, install_wasm_bytes, valid_wasm_filename,
};
pub use slew_core::plugin::api::host::{LibraryFile, LibraryTier, WasmSearch, WasmSource};
use slew_core::{AgentIdKind, CircuitLibrarySource, InterfacePort, Project, plugin::PluginSource};
use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

pub const MAX_LIBRARY_FILES: usize = 256;
const MAX_ENTRIES: usize = 4096;
const MAX_ROOTS: usize = 32;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LibrarySearchPaths {
    pub project_dir: Option<PathBuf>,
    pub user_dir: Option<PathBuf>,
    pub extra_dirs: Vec<PathBuf>,
    pub bundled_dirs: Vec<PathBuf>,
    pub legacy_fallback_dir: Option<PathBuf>,
}

/// The directory that supplied a candidate, independent of the public CLI
/// resolution tier. Discovery alone never grants permission to modify a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Origin {
    Project,
    UserStore,
    ConfiguredDirectory,
    Bundled,
    SavedFallback,
    LegacyFallback,
}

impl Origin {
    fn tier(self) -> LibraryTier {
        match self {
            Self::Project => LibraryTier::Project,
            Self::UserStore | Self::ConfiguredDirectory => LibraryTier::Global,
            Self::Bundled => LibraryTier::Bundled,
            Self::SavedFallback => LibraryTier::Fallback,
            Self::LegacyFallback => LibraryTier::LegacyDirectory,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Authority {
    pub origin: Origin,
    pub root: PathBuf,
}

#[derive(Clone, Debug)]
pub struct DiscoveredLibrary {
    pub authority: Authority,
    pub path: PathBuf,
    pub tier: LibraryTier,
}

impl LibrarySearchPaths {
    /// Only package neighbours qualify. Never walk up into a source checkout.
    pub fn bundled() -> Self {
        let mut paths = Self::default();
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            paths.bundled_dirs = vec![dir.join("plugins"), dir.join("libraries")];
        }
        paths
    }

    fn stores(&self) -> impl Iterator<Item = (&PathBuf, Origin)> {
        self.user_dir
            .iter()
            .map(|dir| (dir, Origin::UserStore))
            .chain(
                self.extra_dirs
                    .iter()
                    .map(|dir| (dir, Origin::ConfiguredDirectory)),
            )
            .chain(self.bundled_dirs.iter().map(|dir| (dir, Origin::Bundled)))
    }

    /// Reuse one bounded directory walk for all dependencies of a document.
    pub fn wasm_index(&self) -> WasmIndex {
        WasmIndex {
            base: self.project_dir.clone(),
            fallback: self.legacy_fallback_dir.clone(),
            files: scan(self.stores(), |path| extension(path, "wasm")).files,
        }
    }
}

fn extension(path: &Path, ext: &str) -> bool {
    path.extension()
        .is_some_and(|x| x.eq_ignore_ascii_case(ext))
}

/// Keep usable results when one root is unreadable. Missing optional stores
/// (including a not-yet-created user store) are an ordinary empty result.
#[derive(Default)]
pub struct Discovery {
    pub files: Vec<DiscoveredLibrary>,
    pub error: Option<(PathBuf, std::io::Error)>,
}

fn scan<'a>(
    roots: impl Iterator<Item = (&'a PathBuf, Origin)>,
    accept: impl Fn(&Path) -> bool,
) -> Discovery {
    let mut result = Discovery::default();
    let files = &mut result.files;
    let mut seen = BTreeSet::new();
    let mut remaining = MAX_ENTRIES;
    for (root, origin) in roots.take(MAX_ROOTS) {
        if root.as_os_str().is_empty()
            || !seen.insert(root)
            || root.symlink_metadata().is_ok_and(|m| store::link(&m))
        {
            continue;
        }
        let mut dirs = vec![(root.clone(), 0)];
        while let Some((dir, depth)) = dirs.pop() {
            if remaining == 0 || files.len() == MAX_LIBRARY_FILES {
                return result;
            }
            let entries = match fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(error) => {
                    if error.kind() != std::io::ErrorKind::NotFound {
                        result.error.get_or_insert((dir, error));
                    }
                    continue;
                }
            };
            let mut entries: Vec<_> = entries
                .take(remaining)
                .inspect(|_| remaining -= 1)
                .flatten()
                .collect();
            entries.sort_by_key(|e| e.file_name());
            let mut children = vec![];
            for entry in entries {
                // DirEntry::file_type never follows a link, including a directory link.
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                #[cfg(windows)]
                if !entry.metadata().is_ok_and(|m| !store::link(&m)) {
                    continue;
                }
                if kind.is_dir() && depth < 2 {
                    children.push((entry.path(), depth + 1));
                } else if kind.is_file() && accept(&entry.path()) {
                    files.push(DiscoveredLibrary {
                        path: entry.path(),
                        authority: Authority {
                            origin,
                            root: root.clone(),
                        },
                        tier: origin.tier(),
                    });
                    if files.len() == MAX_LIBRARY_FILES {
                        return result;
                    }
                }
            }
            dirs.extend(children.into_iter().rev());
        }
    }
    result
}

pub fn discover_library_files(paths: &LibrarySearchPaths) -> Vec<DiscoveredLibrary> {
    discover(paths).files
}

pub fn discover(paths: &LibrarySearchPaths) -> Discovery {
    let roots = paths
        .project_dir
        .iter()
        .map(|dir| (dir, Origin::Project))
        .chain(paths.stores())
        .chain(
            paths
                .legacy_fallback_dir
                .iter()
                .map(|dir| (dir, Origin::LegacyFallback)),
        );
    scan(roots, |p| extension(p, "lrs") || extension(p, "wasm"))
}

pub struct WasmIndex {
    base: Option<PathBuf>,
    fallback: Option<PathBuf>,
    files: Vec<DiscoveredLibrary>,
}

impl WasmIndex {
    /// Look up the original candidate before canonicalizing the winning path.
    pub fn authority(&self, path: &Path, tier: LibraryTier) -> Option<Authority> {
        let (origin, root) = match tier {
            LibraryTier::Global | LibraryTier::Bundled => {
                return self
                    .files
                    .iter()
                    .find(|f| f.tier == tier && f.path == path)
                    .map(|f| f.authority.clone());
            }
            LibraryTier::Project => (
                Origin::Project,
                self.base.as_deref().or_else(|| path.parent())?,
            ),
            LibraryTier::Fallback => (Origin::SavedFallback, path.parent()?),
            LibraryTier::LegacyDirectory => (Origin::LegacyFallback, self.fallback.as_deref()?),
        };
        Some(Authority {
            origin,
            root: root.to_owned(),
        })
    }
}

impl WasmSearch for LibrarySearchPaths {
    fn wasm_candidates(&self, source: &impl WasmSource) -> Vec<LibraryFile> {
        self.wasm_index().wasm_candidates(source)
    }
}

impl WasmSearch for WasmIndex {
    fn wasm_candidates(&self, source: &impl WasmSource) -> Vec<LibraryFile> {
        let mut result = vec![];
        let mut seen = BTreeSet::new();
        let mut push = |path: PathBuf, tier| {
            if seen.insert(path.clone()) {
                result.push(LibraryFile { path, tier });
            }
        };
        let (primary, fallback) = source.hints();
        let mut hints = [Path::new(primary), Path::new(fallback)];
        // Desktop documents store the project hint as an absolute path in
        // memory. An empty fallback must never demote that hint below a store.
        if hints[0].is_absolute() && !fallback.is_empty() && hints[1].is_relative() {
            hints.swap(0, 1);
        }
        let [first, second] = hints;
        let locate = |p: &Path| {
            if p.as_os_str().is_empty() {
                None
            } else if p.is_absolute() {
                Some(p.to_owned())
            } else {
                self.base.as_ref().map(|base| base.join(p))
            }
        };
        if let Some(path) = locate(first) {
            push(path, LibraryTier::Project);
        }
        for file in &self.files {
            push(file.path.clone(), file.tier);
        }
        if let Some(path) = locate(second) {
            push(path, LibraryTier::Fallback);
        }
        // Legacy host policy tries a single basename last, never the whole directory.
        if let Some(dir) = &self.fallback
            && let Some(name) = hints
                .iter()
                .find(|hint| extension(hint, "wasm"))
                .and_then(|p| p.file_name())
        {
            push(dir.join(name), LibraryTier::LegacyDirectory);
        }
        result
    }
}

pub(crate) fn read(path: &Path, limit: usize) -> std::io::Result<Vec<u8>> {
    use std::io::{Error as IoError, ErrorKind};
    if !path.metadata()?.is_file() {
        return Err(IoError::new(
            ErrorKind::InvalidInput,
            "Expected a regular library file.",
        ));
    }
    let mut bytes = vec![];
    fs::File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(IoError::new(
            ErrorKind::InvalidData,
            "Library size limit exceeded.",
        ));
    }
    Ok(bytes)
}

#[derive(Debug)]
pub struct CircuitExport {
    pub agent_id: String,
    pub name: String,
    pub interface_fingerprint: String,
    pub ports: Vec<InterfacePort>,
    pub custom_appearance: bool,
}

#[derive(Debug)]
pub struct CircuitLibrary {
    pub source: CircuitLibrarySource,
    pub circuits: Vec<CircuitExport>,
    pub plugin_sources: Vec<PluginSource>,
    /// Original on-disk hints, before resolving desktop paths against the library.
    pub recorded_plugin_sources: Vec<PluginSource>,
    pub project: Project,
}

fn slug(name: &str) -> String {
    name.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .to_lowercase()
}

fn stem(path: &Path) -> Option<&str> {
    path.file_stem()?.to_str()
}

fn load(path: &Path) -> Result<(Project, Vec<u8>, Vec<PluginSource>)> {
    if !crate::is_project_path(path) {
        return Err(Error("Choose a .lrs project file.".into()));
    }
    let bytes = read(path, MAX_BYTES).map_err(|e| Error(e.to_string()))?;
    let mut project = parse_native(&bytes)?;
    let recorded = project.plugin_sources.clone();
    // External modules are relative to this library, not the consuming document.
    if let Ok(full) = std::path::absolute(path)
        && let Some(dir) = full.parent()
    {
        for source in &mut project.plugin_sources {
            if Path::new(&source.path).is_absolute()
                && !source.fallback.is_empty()
                && Path::new(&source.fallback).is_relative()
            {
                std::mem::swap(&mut source.path, &mut source.fallback);
            }
            for hint in [&mut source.path, &mut source.fallback] {
                if !hint.is_empty() {
                    *hint = dir.join(&*hint).to_string_lossy().into_owned();
                }
            }
        }
    }
    Ok((project, bytes, recorded))
}

pub fn inspect_circuit_library(path: &Path) -> Result<CircuitLibrary> {
    let (project, bytes, recorded_plugin_sources) = load(path)?;
    let name = stem(path).ok_or_else(|| Error("Invalid library filename.".into()))?;
    let source = CircuitLibrarySource {
        id: slug(name),
        name: name.into(),
        path: path.file_name().unwrap().to_string_lossy().into_owned(),
        fallback: std::path::absolute(path)
            .map_err(|e| Error(e.to_string()))?
            .to_string_lossy()
            .into_owned(),
        content_sha256: sha256(&bytes),
    };
    source.validate().map_err(Error)?;
    let circuits = project
        .circuits
        .iter()
        .filter(|d| d.is_exported())
        .map(|d| CircuitExport {
            agent_id: AgentIdKind::Circuit.encode(
                d.circuit
                    .agent_ids
                    .circuit
                    .expect("validated native identity"),
            ),
            name: d.name.clone(),
            interface_fingerprint: d.interface_fingerprint(),
            ports: d.interface().ports,
            custom_appearance: d.circuit.appearance.is_some(),
        })
        .collect();
    Ok(CircuitLibrary {
        source,
        circuits,
        plugin_sources: project.plugin_sources.clone(),
        recorded_plugin_sources,
        project,
    })
}

#[derive(Debug)]
pub struct ResolvedCircuitLibrary {
    pub authority: Authority,
    pub path: PathBuf,
    pub tier: LibraryTier,
    pub sha256: String,
    /// Original on-disk hints, before resolving desktop paths against the library.
    pub recorded_plugin_sources: Vec<PluginSource>,
    pub project: Project,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Offline;

pub fn resolve_circuit_library(
    source: &CircuitLibrarySource,
    paths: &LibrarySearchPaths,
) -> std::result::Result<ResolvedCircuitLibrary, Offline> {
    resolve_circuit_file(source, paths).map(|(hit, _)| hit)
}

/// Retain the exact bytes used for resolution when exporting a locked source.
pub(crate) fn resolve_circuit_file(
    source: &CircuitLibrarySource,
    paths: &LibrarySearchPaths,
) -> std::result::Result<(ResolvedCircuitLibrary, Vec<u8>), Offline> {
    source.validate().map_err(|_| Offline)?;
    let probe = |path: PathBuf, authority: Authority| {
        let (project, bytes, recorded_plugin_sources) = load(&path).ok()?;
        Some((
            ResolvedCircuitLibrary {
                path,
                tier: authority.origin.tier(),
                authority,
                sha256: sha256(&bytes),
                recorded_plugin_sources,
                project,
            },
            bytes,
        ))
    };
    if let Some(base) = &paths.project_dir
        && !source.path.is_empty()
        && let Some(found) = probe(
            base.join(&source.path),
            Authority {
                origin: Origin::Project,
                root: base.clone(),
            },
        )
    {
        return Ok(found);
    }
    let filename = Path::new(&source.path)
        .file_name()
        .or_else(|| Path::new(&source.fallback).file_name());
    for file in scan(paths.stores(), |p| extension(p, "lrs")).files {
        if (file.path.file_name() == filename
            || stem(&file.path).is_some_and(|s| slug(s) == source.id))
            && let Some(found) = probe(file.path, file.authority)
        {
            return Ok(found);
        }
    }
    if Path::new(&source.fallback).is_absolute()
        && let Some(found) = probe(
            PathBuf::from(&source.fallback),
            Authority {
                origin: Origin::SavedFallback,
                root: Path::new(&source.fallback)
                    .parent()
                    .ok_or(Offline)?
                    .to_owned(),
            },
        )
    {
        return Ok(found);
    }
    Err(Offline)
}

/// Keep relative hints valid across Save As, including paths through symlinks.
pub fn rebase_circuit_libraries(project: &mut Project, from: &Path, to: &Path) {
    if from == to {
        return;
    }
    for source in &mut project.circuit_libraries {
        if source.path.is_empty() {
            continue;
        }
        let full = from.join(&source.path);
        if let Some(hint) =
            relative(&full, to).or_else(|| relative(from, to).map(|base| base.join(&source.path)))
        {
            source.path = hint.to_string_lossy().into_owned();
            if source.fallback.is_empty() && full.is_absolute() {
                source.fallback = full.to_string_lossy().into_owned();
            }
        } else {
            // Different Windows volumes cannot have a relative path between them.
            source.path.clear();
            source.fallback = full.to_string_lossy().into_owned();
        }
    }
}
