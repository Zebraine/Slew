//! Plugin edits bind to the module named by this project and only change document data.
use super::{
    edit, patch,
    properties::DIRECTION,
    schema::{self, Rule},
};
use crate::{Error, Result, paths::Root, plugins};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use slew_core::plugin::api::presentation::Library;
use slew_core::{
    Component, Point, Project,
    plugin::{PluginSource, api},
};
use std::{collections::BTreeMap, path::Path};

fn recorded<'a>(project: &'a Project, plugin: &str, version: &str) -> Option<&'a PluginSource> {
    project
        .plugin_sources
        .iter()
        .find(|s| s.plugin == plugin && s.version == version)
}

pub(super) type InputReads = Option<Vec<(std::path::PathBuf, String)>>;

fn read_library(
    project: &Project,
    source: &PluginSource,
    base: &Path,
    cache: &plugins::Host,
    reads: &mut InputReads,
) -> Result<Library> {
    let instances = project
        .circuits
        .iter()
        .flat_map(|d| &d.circuit.components)
        .filter_map(|c| c.plugin.as_ref())
        .filter(|c| c.plugin == source.plugin && c.version == source.version);
    plugins::resolve_with(source, base, cache, instances, |path, bytes| {
        if let Some(reads) = reads {
            reads.push((path.to_owned(), crate::digest::sha256(bytes)));
        }
    })
    .map(|(p, _)| p.library())
}
fn tool<'a>(library: &'a Library, id: &str) -> Result<&'a api::Tool> {
    let manifest = &library.manifest;
    manifest.tools.iter().find(|t| t.id == id).ok_or_else(|| {
        plugins::unavailable(format!("Unknown tool '{id}' in plugin '{}'.", manifest.id))
    })
}

/// One projection or patch transaction. Snapshots cache missing modules as well as successes.
pub(super) struct Manifests<'a> {
    base: &'a Path,
    cache: &'a plugins::Host,
    pub(super) reads: InputReads,
    entries: BTreeMap<(String, String), std::result::Result<Library, String>>,
}
impl<'a> Manifests<'a> {
    pub(super) fn new(project_path: &'a Path, cache: &'a plugins::Host) -> Self {
        Self {
            cache,
            base: project_path.parent().expect("absolute project file"),
            entries: BTreeMap::new(),
            reads: None,
        }
    }

    fn library(&mut self, project: &Project, source: &PluginSource) -> Result<&Library> {
        let entry = self
            .entries
            .entry((source.plugin.clone(), source.version.clone()))
            .or_insert_with(|| {
                read_library(project, source, self.base, self.cache, &mut self.reads)
                    .map_err(|e| e.message)
            });
        entry.as_ref().map_err(plugins::unavailable)
    }

    pub(super) fn describe(
        &mut self,
        project: &Project,
        component: &api::Component,
        data: &mut Value,
    ) {
        let source = recorded(project, &component.plugin, &component.version);
        data["source"] = json!(source);
        let resolved = source
            .ok_or_else(plugins::no_source)
            .and_then(|s| self.library(project, s))
            .and_then(|library| Ok((tool(library, &component.tool.id)?, &library.interaction)));
        match resolved {
            Ok((tool, interaction)) => {
                data["property_schema"] = plugins::wire_schema(tool);
                data["patchable_properties"] =
                    tool.properties.iter().map(|p| json!(p.id)).collect();
                data["property_types"] = Value::Object(
                    tool.properties
                        .iter()
                        .map(|p| (p.id.clone(), json!("string")))
                        .collect(),
                );
                data["tool"] = plugins::tool_info(tool, interaction);
            }
            Err(e) => data["plugin_error"] = json!(e),
        }
    }
}

const DOCUMENT_FIELDS: [(&str, Rule); 4] = [
    ("label", Rule::Label),
    ("facing", DIRECTION),
    ("font", Rule::Font),
    ("color", Rule::Rgba { opaque: true }),
];

#[derive(Debug, Deserialize, Serialize)]
pub struct NewPlugin {
    #[serde(flatten)]
    pub(super) scope: super::reference::Scope,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) alias: Option<String>,
    pub(super) position: Value,
    tool: String,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    plugin: Option<String>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    version: Option<String>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    source: Option<PluginSource>,
    #[serde(flatten)]
    fields: InstanceFields,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct PluginUpdate {
    #[serde(flatten)]
    pub(super) scope: super::reference::Scope,
    #[serde(flatten)]
    pub(super) target: super::reference::Reference,
    #[serde(flatten)]
    fields: InstanceFields,
}

#[derive(Debug, Deserialize, Serialize)]
struct InstanceFields {
    #[serde(default)]
    properties: Map<String, Value>,
    // The shared document schema limits this map to the four named fields.
    #[serde(flatten)]
    document: Map<String, Value>,
}

impl InstanceFields {
    fn apply(&self, component: &mut Component) -> Result<()> {
        let instance = component
            .plugin
            .as_mut()
            .expect("constructed plugin instance");
        let tool = &instance.tool;
        for (key, value) in &self.properties {
            let describe = |mut error: Error| {
                let schema = plugins::wire_schema(tool);
                let expected = schema.get(key).cloned().unwrap_or_else(|| {
                    let names: Vec<_> = tool.properties.iter().map(|p| &p.id).collect();
                    json!({"properties": names})
                });
                error.details = json!({"tool":tool.id,"property":key,"received":value,
                    "expected":expected,"field_path":format!("properties.{key}")});
                error
            };
            let text = value
                .as_str()
                .ok_or_else(|| describe(Error::invalid("Plugin values must be strings.")))?;
            if !tool
                .properties
                .iter()
                .any(|p| p.id == *key && p.accepts(text))
            {
                return Err(describe(Error::new(
                    "invalid_property",
                    "Plugin property does not match the tool schema.",
                )));
            }
            instance.properties.insert(key.clone(), text.to_owned());
        }
        tool.validate_properties(&instance.properties)
            .map_err(|e| Error::new("invalid_property", e))?;
        for (key, value) in &self.document {
            let (_, rule) = DOCUMENT_FIELDS
                .iter()
                .find(|(k, _)| k == key)
                .ok_or_else(|| Error::invalid(format!("Unknown plugin edit field: {key}")))?;
            rule.validate(key, value).map_err(|mut error| {
                error.details = json!({"tool":component.plugin.as_ref().unwrap().tool.id, "property":key,
                    "expected":patch::ProjectOp::plugin_document_schema()[key], "received":value, "field_path":key});
                error
            })?;
            edit::apply_document_field(component, key, value)?;
        }
        Ok(())
    }
}

impl NewPlugin {
    pub(super) fn build(
        &self,
        project: &mut Project,
        manifests: &mut Manifests,
        root: Option<&Root>,
    ) -> Result<Component> {
        let at = Point::ZERO;
        let source = if let Some(input) = &self.source {
            input.validate().map_err(Error::invalid)?;
            if self.plugin.is_some() || self.version.is_some() {
                return Err(Error::invalid("Supply source or plugin and version."));
            }
            if let Some(root) = root {
                for name in [&input.path, &input.fallback]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                {
                    root.check_candidate(&manifests.base.join(name))?;
                }
            }
            if let Some(existing) = recorded(project, &input.plugin, &input.version) {
                if existing != input {
                    // Check both module definitions before choosing a portable spelling.
                    let explicit = read_library(
                        project,
                        input,
                        manifests.base,
                        manifests.cache,
                        &mut manifests.reads,
                    )?;
                    if tool(&explicit, &self.tool)?
                        != tool(manifests.library(project, existing)?, &self.tool)?
                    {
                        return Err(plugins::unavailable(
                            "The supplied and recorded tool definitions differ.",
                        ));
                    }
                }
                if super::libraries::prefer_hint(manifests.base, existing, input) {
                    let old = project
                        .plugin_sources
                        .iter_mut()
                        .find(|s| s.plugin == input.plugin && s.version == input.version)
                        .unwrap();
                    *old = input.clone();
                    input
                } else {
                    existing
                }
            } else {
                project.plugin_sources.push(input.clone());
                input
            }
        } else {
            let (Some(id), Some(version)) = (&self.plugin, &self.version) else {
                return Err(Error::invalid("Provide source or both plugin and version."));
            };
            recorded(project, id, version).ok_or_else(plugins::no_source)?
        };
        let library = manifests.library(project, source)?;
        self.fields.instantiate(library, &self.tool, at)
    }
}

pub(super) fn measure_tool(
    library: &Library,
    id: &str,
    properties: Map<String, Value>,
) -> Result<Component> {
    InstanceFields {
        properties,
        document: Map::new(),
    }
    .instantiate(library, id, Point::ZERO)
}

impl InstanceFields {
    fn instantiate(&self, library: &Library, id: &str, at: Point) -> Result<Component> {
        let tool = tool(library, id)?;
        let definition = api::Component {
            plugin: library.manifest.id.clone(),
            version: library.manifest.version.clone(),
            properties: tool
                .properties
                .iter()
                .map(|p| (p.id.clone(), p.default.clone()))
                .collect(),
            tool: tool.clone(),
        };
        let mut c = Component::from_plugin(definition, at);
        self.apply(&mut c)?;
        Ok(c)
    }
}

impl PluginUpdate {
    pub(super) fn build(
        &self,
        old: &Component,
        project: &Project,
        manifests: &mut Manifests,
    ) -> Result<Component> {
        let definition = old
            .plugin
            .as_ref()
            .ok_or_else(|| Error::invalid("update_plugin requires a plugin component."))?;
        let source = recorded(project, &definition.plugin, &definition.version)
            .ok_or_else(plugins::no_source)?;
        // Resolution validates saved tool definitions and properties against this module.
        manifests.library(project, source)?;
        let mut c = Component::from_plugin(definition.clone(), old.position);
        c.id = old.id;
        c.font.clone_from(&old.font);
        c.label.clone_from(&old.label);
        c.color = old.color;
        c.facing = old.facing;
        self.fields.apply(&mut c)?;
        Ok(c)
    }
}

impl patch::ProjectOp {
    pub fn plugin_document_schema() -> Value {
        schema::object(DOCUMENT_FIELDS)
    }
}
