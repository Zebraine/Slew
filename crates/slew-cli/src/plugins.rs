//! Project-scoped module resolution and manifest projections for the headless transports.
use crate::{Error, Result, io};
use serde_json::{Map, Value, json};
use slew_core::{
    Project,
    plugin::{PluginSource, api},
};
use slew_file::libraries::{LibrarySearchPaths, WasmSearch};
use slew_plugin::{MAX_MODULE, Plugin, Registry, store::resolve_candidates};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

// Share immutable compilations across sessions, never stores or project paths.
static MODULES: std::sync::LazyLock<slew_plugin::module_cache::ModuleMemoryCache> =
    std::sync::LazyLock::new(Default::default);

pub(crate) fn load(bytes: &[u8], cache: Option<&Path>) -> std::result::Result<Plugin, String> {
    let (plugin, outcome) = MODULES.load_compact_with_cache(bytes, cache)?;
    if let Some(reason) = outcome.warning() {
        eprintln!("Wasmtime cache {}: {reason}", outcome.label());
    }
    Ok(plugin)
}

pub(crate) fn unavailable(message: impl ToString) -> Error {
    Error::new("plugin_unavailable", message)
}
pub(crate) fn no_source() -> Error {
    unavailable("No plugin path is recorded.")
}

#[derive(Clone)]
pub(crate) struct Host {
    pub cache: Option<PathBuf>,
    pub paths: LibrarySearchPaths,
}
impl Default for Host {
    fn default() -> Self {
        Self {
            cache: None,
            paths: LibrarySearchPaths::bundled(),
        }
    }
}

pub(crate) fn resolve_with<'a>(
    source: &PluginSource,
    base: &Path,
    host: &Host,
    components: impl Iterator<Item = &'a api::Component> + Clone,
    mut read: impl FnMut(&Path, &[u8]),
) -> Result<(Plugin, PathBuf)> {
    let mut paths = host.paths.clone();
    paths.project_dir = Some(base.to_owned());
    let hit = resolve_candidates(source, &paths.wasm_candidates(source), components, |path| {
        let bytes = io::read_limited(path, MAX_MODULE).map_err(|e| e.message)?;
        read(path, &bytes);
        load(&bytes, host.cache.as_deref())
    })
    .map_err(unavailable)?;
    Ok((hit.plugin, hit.path))
}

pub(crate) fn tool_info(tool: &api::Tool, interaction: &api::interaction::Interaction) -> Value {
    let [[x0, y0], [x1, y1]] = tool.bounds;
    let mut info = json!({"id":tool.id,"name":tool.name,"ports":tool.ports,"actions":tool.actions,
        "bounds":tool.bounds,"size":[x1-x0,y1-y0]});
    if let Some(binding) = interaction.keyboards.iter().find(|b| b.tool == tool.id) {
        info["keyboard"] = json!({"action":binding.action,"keys":binding.keys});
        if binding.text {
            info["keyboard"]["text"] = true.into();
        }
    }
    info
}

pub(crate) fn wire_schema(tool: &api::Tool) -> Value {
    Value::Object(tool.properties.iter().map(|p| {
        let mut schema = match &p.kind {
            api::PropertyKind::Boolean => json!({"type":"string","enum":["false","true"]}),
            api::PropertyKind::Integer {min,max} => json!({"type":"string","pattern":"^[+-]?[0-9]+$","maxLength":1024,"x-minimum":min,"x-maximum":max}),
            api::PropertyKind::Choice {values} => json!({"type":"string","enum":values}),
        };
        schema["default"] = json!(p.default);
        (p.id.clone(),schema)
    }).collect())
}

fn tool_metadata(
    tool: &api::Tool,
    interaction: &api::interaction::Interaction,
    catalog: Option<&api::catalog_meta::CatalogMeta>,
) -> Value {
    let mut metadata = tool_info(tool, interaction);
    let mut properties = Map::new();
    for p in &tool.properties {
        let mut descriptor = match &p.kind {
            api::PropertyKind::Boolean => json!({"type":"boolean"}),
            api::PropertyKind::Integer { min, max } => {
                json!({"type":"integer","minimum":min,"maximum":max})
            }
            api::PropertyKind::Choice { values } => json!({"type":"choice","values":values}),
        };
        descriptor["label"] = json!(p.label);
        descriptor["default"] = json!(p.default);
        properties.insert(p.id.clone(), descriptor);
    }
    if let Some(notes) = catalog.and_then(|c| c.tool(&tool.id)) {
        metadata["summary"] = json!(notes.summary);
        metadata["reset_behavior"] = json!(notes.reset_behavior);
        metadata["address_unit"] = json!(notes.address_unit);
        metadata["registers"] = json!(notes.registers);
        // Preserve manifest order, labels and argument descriptors, including
        // actions for which the optional catalog supplies no documentation.
        for item in metadata["actions"].as_array_mut().unwrap() {
            if let Some(action) = notes.actions.iter().find(|a| item["id"] == a.action_id) {
                item["action_id"] = json!(action.action_id);
                item["description"] = json!(action.description);
                item["validator"] = json!(action.validator);
                item["example"] = json!(action.example);
            }
        }
    }
    metadata["properties"] = properties.into();
    metadata["property_schema"] = wire_schema(tool);
    metadata
}

pub(crate) fn library(path: &Path, cache: Option<&Path>) -> Result<api::presentation::Library> {
    let bytes = io::read_limited(path, MAX_MODULE)?;
    Ok(load(&bytes, cache).map_err(unavailable)?.library())
}

pub(crate) fn catalog(path: &Path, cache: Option<&Path>) -> Result<Value> {
    let bytes = io::read_limited(path, MAX_MODULE)?;
    let plugin = load(&bytes, cache).map_err(unavailable)?;
    let library = plugin.library();
    let manifest = &library.manifest;
    Ok(
        json!({"id":manifest.id,"version":manifest.version,"name":manifest.name,"abi":manifest.abi,
        "tools":manifest.tools.iter().map(|tool| tool_metadata(tool, &library.interaction,plugin.catalog_meta())).collect::<Vec<_>>()}),
    )
}

#[derive(Default)]
struct Dependency<'a> {
    source: Option<&'a PluginSource>,
    components: Vec<&'a api::Component>,
}

impl Dependency<'_> {
    fn load(&self, base: &Path, cache: &Host) -> Result<(Plugin, PathBuf)> {
        let identity;
        let source = if let Some(source) = self.source {
            source
        } else {
            let component = self.components.first().ok_or_else(no_source)?;
            identity = PluginSource {
                plugin: component.plugin.clone(),
                version: component.version.clone(),
                path: String::new(),
                fallback: String::new(),
            };
            &identity
        };
        resolve_with(
            source,
            base,
            cache,
            self.components.iter().copied(),
            |_, _| {},
        )
    }
}

fn dependencies(project: &Project) -> BTreeMap<(&str, &str), Dependency<'_>> {
    let mut dependencies = BTreeMap::new();
    for source in &project.plugin_sources {
        dependencies.insert(
            (source.plugin.as_str(), source.version.as_str()),
            Dependency {
                source: Some(source),
                components: Vec::new(),
            },
        );
    }
    for component in project
        .circuits
        .iter()
        .flat_map(|d| &d.circuit.components)
        .filter_map(|c| c.plugin.as_ref())
    {
        dependencies
            .entry((&component.plugin, &component.version))
            .or_default()
            .components
            .push(component);
    }
    dependencies
}

/// Include recorded sources even after the last instance has been removed.
pub(crate) fn inventory(project: &Project, base: &Path, cache: &Host) -> Vec<Value> {
    dependencies(project)
        .into_iter()
        .map(|((id, version), dep)| {
            let tools: BTreeSet<_> = dep.components.iter().map(|c| &c.tool.id).collect();
            let mut entry = json!({"id":id, "version":version, "tools":tools});
            match dep.load(base, cache) {
                Ok((_, path)) => {
                    entry["status"] = json!("loaded");
                    entry["path"] = json!(path);
                }
                Err(error) => {
                    entry["status"] = json!("missing");
                    entry["path"] = json!(dep.source.map(|s| &s.path));
                    entry["error"] = json!(error.message);
                }
            }
            entry
        })
        .collect()
}

pub(crate) fn load_dependencies(
    project: &Project,
    base: &Path,
    cache: &Host,
) -> (Registry, Vec<Value>) {
    let mut registry = Registry::default();
    let mut reports = Vec::new();
    for ((id, version), dep) in dependencies(project) {
        match dep.load(base, cache) {
            Ok((plugin, path)) => {
                registry
                    .insert(plugin)
                    .expect("one entry per plugin identity");
                reports.push(json!({"id":id,"version":version,"status":"loaded","path":path}));
            }
            Err(error) => {
                let error = error.message;
                registry.unavailable(id.into(), version.into(), error.clone());
                reports.push(json!({"id":id,"version":version,"status":"missing","error":error}));
            }
        }
    }
    (registry, reports)
}
