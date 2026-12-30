//! Filesystem policy for document plugin dependencies; no component-specific knowledge.
use crate::background::Cancellation;
use slew_core::{
    Project,
    plugin::{PluginSource, api},
};
use slew_editor::i18n::{current_language, tr, with_language};
use slew_file::libraries::{
    Authority, LibraryFile, LibrarySearchPaths, LibraryTier, WasmIndex, WasmSearch,
};
use slew_plugin::{Plugin, Registry, store::resolve_candidates};
#[cfg(test)]
mod tests;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// The registry and circuit availability belong to one document dependency
/// set. An embedded helper can be the sole source of a Wasm requirement.
#[derive(Default, PartialEq, Eq)]
pub(crate) struct Dependencies {
    circuits: Vec<slew_core::CircuitLibrarySource>,
    explicit: Vec<PluginSource>,
    inferred: BTreeSet<(String, String)>,
}

impl Dependencies {
    // File commands prepare additions themselves. Ordinary canvas edits
    // can only drop dependencies (notably the last inferred instance).
    pub fn may_have_lost_sources(&self, project: &Project) -> bool {
        !self.inferred.is_empty()
            || self.explicit.len() > project.plugin_sources.len()
            || self.circuits.len() > project.circuit_libraries.len()
    }

    pub fn capture(project: &Project) -> Self {
        let explicit = project
            .plugin_sources
            .iter()
            .map(|s| (&s.plugin, &s.version))
            .collect::<BTreeSet<_>>();
        let mut inferred = BTreeSet::new();
        for component in project
            .circuits
            .iter()
            .flat_map(|d| &d.circuit.components)
            .filter_map(|c| c.plugin.as_ref())
        {
            let identity = (&component.plugin, &component.version);
            if !explicit.contains(&identity) {
                inferred.insert(identity);
            }
        }
        Self {
            circuits: project.circuit_libraries.clone(),
            explicit: project.plugin_sources.clone(),
            inferred: inferred
                .into_iter()
                .map(|(id, version)| (id.clone(), version.clone()))
                .collect(),
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct PluginLoader {
    pub cache_directory: Option<PathBuf>,
}

impl PluginLoader {
    pub fn load(&self, bytes: &[u8]) -> Result<Plugin, String> {
        use slew_plugin::module_cache::ModuleMemoryCache;
        static MODULES: std::sync::LazyLock<ModuleMemoryCache> =
            std::sync::LazyLock::new(ModuleMemoryCache::default);
        let (plugin, outcome) = MODULES.load(bytes, self.cache_directory.as_deref())?;
        if std::env::var_os("SLEW_WASM_CACHE_TRACE").is_some() {
            eprintln!("Wasmtime cache: {}", outcome.label());
        }
        if let Some(reason) = outcome.warning() {
            eprintln!("Wasmtime cache: {reason}. Compiled from source Wasm.");
        }
        Ok(plugin)
    }
}

/// Path actually used to build each active registry entry, independent of
/// persisted hints and of the compiled-module cache.
pub(crate) type Provenance = BTreeMap<(String, String), PathBuf>;

pub(crate) struct Row {
    pub source: PluginSource,
    pub location: String,
    pub error: Option<String>,
    pub mismatch: bool,
    pub loaded: Option<Plugin>,
    pub found: Option<PathBuf>,
    pub from_directory: bool,
    pub authority: Option<Authority>,
    pub digest: Option<String>,
    pub components: Vec<api::Component>,
}
pub(crate) struct Resolution {
    loader: PluginLoader,
    pub rows: Vec<Row>,
    pub base: PathBuf,
    paths: LibrarySearchPaths,
    pub warnings: Vec<String>,
}
pub(crate) fn base(path: Option<&Path>) -> PathBuf {
    path.and_then(Path::parent)
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}
fn absolute(path: &Path, base: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}
pub(crate) fn located(plugin: &str, version: &str, path: &Path, base: &Path) -> PluginSource {
    let full = absolute(path, base);
    PluginSource {
        plugin: plugin.into(),
        version: version.into(),
        path: full.to_string_lossy().into_owned(),
        fallback: full.to_string_lossy().into_owned(),
    }
}
/// Keep in-memory references absolute so Undo and library imports have no hidden base.
pub(crate) fn absolutize(project: &mut Project, base: &Path) {
    for source in &mut project.plugin_sources {
        if Path::new(&source.path).is_absolute()
            && !source.fallback.is_empty()
            && Path::new(&source.fallback).is_relative()
        {
            std::mem::swap(&mut source.path, &mut source.fallback);
        }
        for value in [&mut source.path, &mut source.fallback] {
            if !value.is_empty() {
                let full = absolute(Path::new(value), base);
                *value = full
                    .canonicalize()
                    .unwrap_or(full)
                    .to_string_lossy()
                    .into_owned();
            }
        }
    }
}
pub(crate) use slew_file::rebase_plugin_sources as rebase;
impl Row {
    fn candidates(&self, base: &Path, index: &WasmIndex) -> Vec<LibraryFile> {
        if !self.location.is_empty() {
            return vec![LibraryFile {
                path: absolute(Path::new(&self.location), base),
                tier: LibraryTier::Project,
            }];
        }
        index.wasm_candidates(&self.source)
    }
}

impl Resolution {
    #[cfg(test)]
    pub fn new(
        loader: PluginLoader,
        project: &Project,
        base: PathBuf,
        fallback_directory: Option<&Path>,
        warnings: Vec<String>,
    ) -> Self {
        Self::prepare(
            loader,
            project,
            base,
            LibrarySearchPaths {
                legacy_fallback_dir: fallback_directory.map(Path::to_owned),
                ..Default::default()
            },
            warnings,
            &Default::default(),
        )
    }
    pub fn prepare(
        loader: PluginLoader,
        project: &Project,
        base: PathBuf,
        mut paths: LibrarySearchPaths,
        warnings: Vec<String>,
        cancel: &Cancellation,
    ) -> Self {
        let mut rows = BTreeMap::new();
        for source in &project.plugin_sources {
            rows.insert(
                (source.plugin.clone(), source.version.clone()),
                Row {
                    source: source.clone(),
                    location: String::new(),
                    mismatch: false,
                    error: None,
                    loaded: None,
                    found: None,
                    from_directory: false,
                    authority: None,
                    digest: None,
                    components: vec![],
                },
            );
        }
        for c in project
            .circuits
            .iter()
            .flat_map(|d| &d.circuit.components)
            .filter_map(|c| c.plugin.as_ref())
        {
            rows.entry((c.plugin.clone(), c.version.clone()))
                .or_insert_with(|| Row {
                    source: PluginSource {
                        plugin: c.plugin.clone(),
                        version: c.version.clone(),
                        path: String::new(),
                        fallback: String::new(),
                    },
                    location: String::new(),
                    mismatch: false,
                    error: None,
                    loaded: None,
                    found: None,
                    from_directory: false,
                    authority: None,
                    digest: None,
                    components: vec![],
                })
                .components
                .push(c.clone());
        }
        paths.project_dir = Some(base.clone());
        let mut result = Self {
            loader,
            rows: rows.into_values().collect(),
            base,
            paths,
            warnings,
        };
        result.recheck(None, cancel);
        result
    }
    pub fn missing(&self) -> bool {
        self.rows.iter().any(|r| r.loaded.is_none())
    }
    #[cfg(test)]
    pub fn check(&mut self, index: usize) {
        self.recheck(Some(index), &Cancellation::default());
    }

    pub fn recheck(&mut self, index: Option<usize>, cancel: &Cancellation) {
        let rows = match index {
            Some(i) => &mut self.rows[i..=i],
            None => &mut self.rows[..],
        };
        resolve_rows(rows, &self.base, &self.paths, cancel, |path| {
            let bytes = crate::storage::read_file(path, tr("Choose a regular .wasm file."))?;
            cancel.check()?;
            let plugin = self.loader.load(&bytes).map_err(|e| tr(&e).to_owned())?;
            Ok((plugin, slew_file::libraries::sha256(&bytes)))
        });
    }
    pub fn provenance(&self) -> Provenance {
        self.rows
            .iter()
            .filter_map(|row| {
                let path = row.found.clone()?;
                Some((
                    (row.source.plugin.clone(), row.source.version.clone()),
                    path,
                ))
            })
            .collect()
    }
    pub fn registry(&self) -> Registry {
        let mut registry = Registry::default();
        for row in &self.rows {
            if let Some(plugin) = &row.loaded {
                registry
                    .insert(plugin.clone())
                    .expect("unique dependency identities");
            } else {
                registry.unavailable(
                    row.source.plugin.clone(),
                    row.source.version.clone(),
                    row.error.clone().unwrap_or_default(),
                );
            }
        }
        registry
    }
    pub fn sources(&self, old: &[PluginSource]) -> Vec<PluginSource> {
        let mut sources = old.to_vec();
        for row in &self.rows {
            if (row.from_directory || !row.location.is_empty()) && row.loaded.is_some() {
                let updated = located(
                    &row.source.plugin,
                    &row.source.version,
                    row.found.as_ref().unwrap(),
                    &self.base,
                );
                if let Some(source) = sources
                    .iter_mut()
                    .find(|s| s.plugin == updated.plugin && s.version == updated.version)
                {
                    *source = updated;
                } else {
                    sources.push(updated);
                }
            }
        }
        sources
    }
}
impl Row {
    fn resolve(
        &mut self,
        candidates: &[LibraryFile],
        index: &WasmIndex,
        cancel: &Cancellation,
        probe: impl Fn(&Path) -> Result<(Plugin, String), String>,
    ) {
        self.loaded = None;
        self.mismatch = false;
        self.found = None;
        self.authority = None;
        self.digest = None;
        let mut digest = None;
        self.from_directory = false;
        match resolve_candidates(&self.source, candidates, self.components.iter(), |path| {
            cancel.check()?;
            let (plugin, sha) = probe(path)?;
            digest = Some(sha);
            Ok(plugin)
        }) {
            Ok(hit) => {
                self.authority = index.authority(&hit.path, hit.tier);
                self.digest = digest;
                self.from_directory = hit.tier == LibraryTier::LegacyDirectory;
                self.found = Some(hit.path.canonicalize().unwrap_or(hit.path));
                self.loaded = Some(hit.plugin);
                self.error = None;
            }
            Err(error) => {
                self.mismatch = matches!(error, slew_plugin::store::ResolutionError::Mismatch(_));
                self.error = Some(error.message(|e| tr(e).to_owned()));
            }
        }
    }
}

fn resolve_rows(
    rows: &mut [Row],
    base: &Path,
    search: &LibrarySearchPaths,
    cancel: &Cancellation,
    probe: impl Fn(&Path) -> Result<(Plugin, String), String> + Sync,
) {
    if rows.is_empty() {
        return;
    }
    // Only repeated candidates need to retain their probe. This table is
    // private to one pass, so a repair always rereads the selected files.
    let index = search.wasm_index();
    let mut paths = BTreeMap::new();
    let mut work: Vec<_> = rows
        .iter_mut()
        .map(|row| {
            let candidates = row.candidates(base, &index);
            for LibraryFile { path, .. } in &candidates {
                paths
                    .entry(path.clone())
                    .and_modify(|cell| *cell = Some(OnceLock::new()))
                    .or_insert(None);
            }
            (row, candidates)
        })
        .collect();
    let language = current_language();
    let resolve = |chunk: &mut [(&mut Row, Vec<LibraryFile>)]| {
        with_language(language, || {
            for (row, candidates) in chunk {
                if cancel.is_cancelled() {
                    break;
                }
                row.resolve(candidates, &index, cancel, |path| {
                    let probe = || probe(path);
                    match &paths[path] {
                        Some(cell) => cell.get_or_init(probe).clone(),
                        None => probe(),
                    }
                });
            }
        })
    };
    // Mutate disjoint slices of the sorted rows, never merge in completion
    // order. The calling thread participates and single rows spawn nothing.
    std::thread::scope(|scope| {
        let chunk_size = work.len().div_ceil(4);
        let mut chunks = work.chunks_mut(chunk_size);
        let first = chunks.next().unwrap();
        for chunk in chunks {
            scope.spawn(move || resolve(chunk));
        }
        resolve(first);
    });
}
