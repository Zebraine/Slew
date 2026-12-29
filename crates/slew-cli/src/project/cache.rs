//! Bounded per-service reuse shared by session workers. Project and Wasm files
//! are still read from the selected paths before consulting these entries.
use super::*;
use crate::memory::{Category, MemoryGovernor, MemoryLease};
use slew_plugin::Registry;
use slew_sim::CompiledTemplate;
use std::{
    collections::VecDeque,
    sync::{Mutex, OnceLock},
};

const CAPACITY: usize = 16;

#[derive(Clone)]
struct Source {
    lease: Arc<MemoryLease>,
    project: Arc<Project>,
    issued: ids::Issued,
    warnings: Vec<String>,
    partial: bool,
}

pub(crate) struct Compilation {
    pub template: std::result::Result<CompiledTemplate, String>,
    _source: Arc<MemoryLease>,
    _lease: MemoryLease,
}

pub(super) fn source_lease(
    memory: &Arc<MemoryGovernor>,
    project: &Project,
    encoded: usize,
) -> Result<Arc<MemoryLease>> {
    // Serialized bytes approximate variable-size attributes and strings.
    // Account separately for the decoded arrays, sparse images and item IDs.
    let bytes = size_of::<Project>()
        + encoded
        + project
            .circuits
            .iter()
            .map(|d| {
                let c = &d.circuit;
                size_of_val(d)
                    + size_of_val(c.components.as_slice())
                    + size_of_val(c.wires.as_slice())
                    + (c.components.len() + c.wires.len()) * 2 * size_of::<(slew_core::Id, u128)>()
                    + c.components
                        .iter()
                        .map(|c| c.memory.contents.estimated_bytes() + c.label.capacity())
                        .sum::<usize>()
            })
            .sum::<usize>();
    memory.try_reserve(bytes, Category::Cache).map(Arc::new)
}

struct Entry {
    project: Arc<Project>,
    root: slew_core::Id,
    registry: Registry,
    template: Arc<OnceLock<Result<Arc<Compilation>>>>,
}

pub(crate) struct Cache {
    pub fonts: Arc<OnceLock<slew_render::text::Fonts>>,
    pub memory: Arc<MemoryGovernor>,
    sources: Mutex<VecDeque<(PathBuf, String, Source)>>,
    entries: Mutex<VecDeque<Entry>>,
}

impl Cache {
    pub fn new(limit: usize) -> Arc<Self> {
        Arc::new_cyclic(|weak| Self {
            fonts: Arc::default(),
            memory: MemoryGovernor::new(limit, weak.clone()),
            sources: Default::default(),
            entries: Default::default(),
        })
    }

    // Never reserve with a queue locked. Drop idle plans first to unpin sources.
    pub(crate) fn evict_unused(&self) {
        self.entries.lock().unwrap().retain(|entry| {
            Arc::strong_count(&entry.template) > 1
                || entry
                    .template
                    .get()
                    .is_some_and(|v| v.as_ref().is_ok_and(|t| Arc::strong_count(t) > 1))
        });
        self.sources
            .lock()
            .unwrap()
            .retain(|(_, _, s)| Arc::strong_count(&s.lease) > 1);
    }

    fn source(&self, path: &Path, bytes: &[u8], sha: &str) -> Result<Source> {
        let format = slew_file::ProjectFormat::binding(path);
        let lookup = |sources: &VecDeque<(PathBuf, String, Source)>| {
            sources
                .iter()
                .find(|(p, hash, _)| p == path && hash == sha)
                .map(|(_, _, doc)| doc.clone())
        };
        if let Some(source) = lookup(&self.sources.lock().unwrap()) {
            return Ok(source);
        }
        let mut imported = format
            .parse(bytes)
            .map_err(|e| Error::new("invalid_project", format!("{}: {e}", path.display())))?;
        let source = Source {
            lease: source_lease(&self.memory, &imported.document, bytes.len())?,
            issued: ids::Issued::open(&mut imported.document)?,
            project: Arc::new(imported.document),
            warnings: imported.warnings,
            partial: imported.partial,
        };
        if format == slew_file::ProjectFormat::Lrs {
            let mut sources = self.sources.lock().unwrap();
            if let Some(existing) = lookup(&sources) {
                return Ok(existing);
            }
            if sources.len() == CAPACITY {
                sources.pop_front();
            }
            sources.push_back((path.to_owned(), sha.to_owned(), source.clone()));
        }
        Ok(source)
    }

    pub(crate) fn compile(
        &self,
        project: &Arc<Project>,
        root: slew_core::Id,
        registry: &Registry,
        source: &Arc<MemoryLease>,
    ) -> Result<Arc<Compilation>> {
        // A committed edit gets a distinct Arc. Test-only seed overrides may
        // create equivalent copies. Never conflate them with the unseeded input.
        let slot = {
            let mut entries = self.entries.lock().unwrap();
            if let Some(entry) = entries.iter().find(|e| {
                e.root == root
                    && e.registry.same_modules(registry)
                    && (Arc::ptr_eq(&e.project, project) || &e.project == project)
            }) {
                entry.template.clone()
            } else {
                let template = Arc::new(OnceLock::new());
                if entries.len() == CAPACITY {
                    entries.pop_front();
                }
                entries.push_back(Entry {
                    project: project.clone(),
                    root,
                    registry: registry.clone(),
                    template: template.clone(),
                });
                template
            }
        };
        // Only callers for this exact compilation wait for one another.
        let result = slot
            .get_or_init(|| {
                let template = CompiledTemplate::new(project.clone(), root, registry);
                let bytes = template
                    .as_ref()
                    .map_or_else(String::len, CompiledTemplate::estimated_bytes);
                Ok(Arc::new(Compilation {
                    template,
                    _source: source.clone(),
                    _lease: self.memory.try_reserve(bytes, Category::Cache)?,
                }))
            })
            .clone();
        if result.is_err() {
            // A transient admission error must not poison future opens.
            self.entries
                .lock()
                .unwrap()
                .retain(|e| !Arc::ptr_eq(&e.template, &slot));
        }
        result
    }
}

impl Session {
    pub fn create(
        path: &Path,
        main: Option<String>,
        id_seed: Option<String>,
        seed_direction_case: crate::SeedDirectionCase,
        wasm_cache: Option<PathBuf>,
        cache: &Cache,
    ) -> Result<Self> {
        let path = super::save::destination(path)?;
        if slew_file::ProjectFormat::from_extension(&path) != Some(slew_file::ProjectFormat::Lrs) {
            return Err(Error::invalid("Choose a .lrs project path."));
        }
        if id_seed.is_none() && seed_direction_case != crate::SeedDirectionCase::Lowercase {
            return Err(Error::invalid("seed_direction_case requires id_seed."));
        }
        if id_seed
            .as_ref()
            .is_some_and(|s| !(1..=128).contains(&s.chars().count()))
        {
            return Err(Error::invalid("id_seed requires 1 to 128 characters."));
        }
        let mut project = Project::default();
        if let Some(name) = main {
            project.rename(project.main, name).map_err(Error::invalid)?;
        }
        if let Some(seed) = &id_seed {
            let main = project.main_circuit_mut();
            main.circuit.agent_ids.circuit = Some(ids::initial(seed, &main.name));
        }
        let issued = ids::Issued::open(&mut project)?;
        let encoded = super::saveable(&project, &path)?.len();
        Ok(Self {
            path,
            revision: 0,
            dirty: true,
            sha256: None,
            id_seed,
            seed_direction_case,
            wasm_cache,
            issued,
            partial: false,
            source: source_lease(&cache.memory, &project, encoded)?,
            project: Arc::new(project),
            warnings: vec![],
            simulation: None,
            checkpoints: Default::default(),
            document_checkpoints: Default::default(),
        })
    }

    pub fn open(path: &Path, wasm_cache: Option<PathBuf>, cache: &Cache) -> Result<Self> {
        let path = path.canonicalize().map_err(io::file_error)?;
        let bytes = io::read(&path)?;
        let sha256 = digest::sha256(&bytes);
        let source = cache.source(&path, &bytes, &sha256)?;
        Ok(Self {
            path,
            revision: 0,
            dirty: false,
            sha256: Some(sha256),
            id_seed: None,
            seed_direction_case: Default::default(),
            wasm_cache,
            issued: source.issued,
            partial: source.partial,
            project: source.project,
            source: source.lease,
            warnings: source.warnings,
            simulation: None,
            checkpoints: Default::default(),
            document_checkpoints: Default::default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::{Request, Service};
    use serde_json::json;
    use std::{path::Path, sync::Arc};

    #[test]
    fn opens_and_isolated_tests_share_the_same_compilation() {
        let mut service = Service::default();
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/cli/counter.lrs");
        let mut sessions = vec![];
        for _ in 0..2 {
            let opened = service
                .call(Request::ProjectOpen { path: path.clone() })
                .unwrap();
            let id = opened["session_id"].as_str().unwrap().to_owned();
            for tool in ["simulation_test", "simulation_open", "simulation_test"] {
                let mut arguments = json!({"session":id});
                if tool == "simulation_test" {
                    arguments["steps"] = json!([{"tick":{}}]);
                }
                service
                    .call(Request::from_arguments(tool, arguments).unwrap())
                    .unwrap();
                let entries = service.cache.entries.lock().unwrap();
                assert_eq!(entries.len(), 1);
                assert!(entries[0].template.get().unwrap().is_ok());
            }
            sessions.push(id);
        }
        assert!(Arc::ptr_eq(
            &service.sessions[&sessions[0]].project,
            &service.sessions[&sessions[1]].project
        ));
    }
}
