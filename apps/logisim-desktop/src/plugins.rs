//! Filesystem policy for document plugin dependencies; no component-specific knowledge.
use crate::background::Cancellation;
use logisim_core::{
    Project,
    plugin::{PluginSource, api},
};
use logisim_editor::i18n::{current_language, tr, with_language};
use logisim_plugin::{Plugin, Registry, WasmEngine};
#[cfg(test)]
mod tests;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::OnceLock,
};

pub(crate) fn desktop_engine(preference: logisim_editor::WasmEnginePreference) -> WasmEngine {
    if preference == logisim_editor::WasmEnginePreference::Wasmtime
        && WasmEngine::Wasmtime.available()
    {
        WasmEngine::Wasmtime
    } else {
        WasmEngine::Wasmi
    }
}

#[derive(Clone)]
pub(crate) enum PluginLoader {
    Direct(WasmEngine),
    #[cfg(feature = "wasmtime-cache")]
    Cached(PathBuf),
}

impl From<WasmEngine> for PluginLoader {
    fn from(engine: WasmEngine) -> Self {
        Self::Direct(engine)
    }
}

impl PluginLoader {
    pub fn load(&self, bytes: &[u8]) -> Result<Plugin, String> {
        match self {
            #[cfg(feature = "wasmtime-abi4")]
            Self::Direct(WasmEngine::Wasmtime) => Self::load_native(bytes, None),
            Self::Direct(engine) => Plugin::load_with_engine(bytes, *engine),
            #[cfg(feature = "wasmtime-cache")]
            Self::Cached(directory) => Self::load_native(bytes, Some(directory)),
        }
    }

    #[cfg(feature = "wasmtime-abi4")]
    fn load_native(bytes: &[u8], directory: Option<&Path>) -> Result<Plugin, String> {
        use logisim_plugin::module_cache::ModuleMemoryCache;
        static MODULES: std::sync::LazyLock<ModuleMemoryCache> =
            std::sync::LazyLock::new(ModuleMemoryCache::default);
        let (plugin, outcome) = MODULES.load(bytes, directory)?;
        if std::env::var_os("LOGISIM_WASM_CACHE_TRACE").is_some() {
            eprintln!("Wasmtime cache: {}", outcome.label());
        }
        if let Some(reason) = outcome.warning() {
            eprintln!("Wasmtime cache: {reason}. Compiled from source Wasm.");
        }
        Ok(plugin)
    }
}

pub(crate) struct Row {
    pub source: PluginSource,
    pub location: String,
    pub error: Option<String>,
    pub loaded: Option<Plugin>,
    pub found: Option<PathBuf>,
    pub from_directory: bool,
    components: Vec<api::Component>,
}
pub(crate) struct Resolution {
    loader: PluginLoader,
    pub rows: Vec<Row>,
    pub base: PathBuf,
    fallback_directory: Option<PathBuf>,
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
pub(crate) use logisim_file::rebase_plugin_sources as rebase;
impl Row {
    fn candidates(&self, base: &Path, directory: Option<&Path>) -> Vec<(PathBuf, bool)> {
        // Never mask a bad location explicitly entered in the repair dialog.
        if !self.location.is_empty() {
            return vec![(absolute(Path::new(&self.location), base), false)];
        }
        let mut recorded = [
            Path::new(&self.source.path),
            Path::new(&self.source.fallback),
        ];
        recorded.sort_by_key(|p| p.is_absolute());
        let mut paths: Vec<_> = recorded
            .into_iter()
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| (absolute(p, base), false))
            .collect();
        paths.dedup();
        if let Some(dir) = directory {
            let name = [&self.source.path, &self.source.fallback]
                .into_iter()
                .filter_map(|p| Path::new(p).file_name())
                .find(|name| {
                    Path::new(name)
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("wasm"))
                });
            if let Some(name) = name {
                let path = dir.join(name);
                if !paths.iter().any(|(recorded, _)| *recorded == path) {
                    paths.push((path, true));
                }
            }
        }
        paths
    }
}

impl Resolution {
    #[cfg(test)]
    pub fn new(
        loader: impl Into<PluginLoader>,
        project: &Project,
        base: PathBuf,
        fallback_directory: Option<&Path>,
        warnings: Vec<String>,
    ) -> Self {
        Self::prepare(
            loader.into(),
            project,
            base,
            fallback_directory,
            warnings,
            &Default::default(),
        )
    }
    pub fn prepare(
        loader: PluginLoader,
        project: &Project,
        base: PathBuf,
        fallback_directory: Option<&Path>,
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
                    error: None,
                    loaded: None,
                    found: None,
                    from_directory: false,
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
                    error: None,
                    loaded: None,
                    found: None,
                    from_directory: false,
                    components: vec![],
                })
                .components
                .push(c.clone());
        }
        let mut result = Self {
            loader,
            rows: rows.into_values().collect(),
            base,
            fallback_directory: fallback_directory.map(Path::to_owned),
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
        resolve_rows(
            rows,
            &self.base,
            self.fallback_directory.as_deref(),
            cancel,
            |path| {
                let bytes = crate::storage::read_file(path, tr("Choose a regular .wasm file."))?;
                cancel.check()?;
                self.loader.load(&bytes).map_err(|e| tr(&e).to_owned())
            },
        );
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
        candidates: &[(PathBuf, bool)],
        cancel: &Cancellation,
        probe: impl Fn(&Path) -> Result<Plugin, String>,
    ) {
        self.loaded = None;
        self.found = None;
        self.from_directory = false;
        let mut errors = Vec::new();
        for (path, from_directory) in candidates {
            if cancel.is_cancelled() {
                return;
            }
            match probe(path).and_then(|plugin| {
                plugin
                    .check_dependency(&self.source.plugin, &self.source.version, &self.components)
                    .map_err(|e| tr(&e).to_owned())?;
                Ok(plugin)
            }) {
                Ok(plugin) => {
                    self.from_directory = *from_directory;
                    self.loaded = Some(plugin);
                    self.found = Some(path.canonicalize().unwrap_or_else(|_| path.clone()));
                    self.error = None;
                    return;
                }
                Err(e) => errors.push(format!("{}: {e}", path.display())),
            }
        }
        self.error = Some(if errors.is_empty() {
            tr("No plugin path is recorded.").into()
        } else {
            errors.join("\n")
        });
    }
}

fn resolve_rows(
    rows: &mut [Row],
    base: &Path,
    fallback_directory: Option<&Path>,
    cancel: &Cancellation,
    probe: impl Fn(&Path) -> Result<Plugin, String> + Sync,
) {
    if rows.is_empty() {
        return;
    }
    // Only repeated candidates need to retain their probe. This table is
    // private to one pass, so a repair always rereads the selected files.
    let mut paths = BTreeMap::new();
    let mut work: Vec<_> = rows
        .iter_mut()
        .map(|row| {
            let candidates = row.candidates(base, fallback_directory);
            for (path, _) in &candidates {
                paths
                    .entry(path.clone())
                    .and_modify(|cell| *cell = Some(OnceLock::new()))
                    .or_insert(None);
            }
            (row, candidates)
        })
        .collect();
    let language = current_language();
    let resolve = |chunk: &mut [(&mut Row, Vec<(PathBuf, bool)>)]| {
        with_language(language, || {
            for (row, candidates) in chunk {
                if cancel.is_cancelled() {
                    break;
                }
                row.resolve(candidates, cancel, |path| {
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
