//! Sandboxed module loading. Only the explicit host store performs discovery.
#[cfg(feature = "plugin-metrics")]
pub mod metrics;
// With metrics disabled the expansion contains only the original expression.
macro_rules! timed {
    ($name:literal, $value:expr) => {{
        #[cfg(feature = "plugin-metrics")]
        let _span = crate::metrics::timer($name);
        $value
    }};
}
mod admission;
mod audio;
mod backend;
mod frame;
mod interaction;
mod metadata;
pub mod module_cache;
mod presentation;
mod raster;
mod reconfiguration;
mod stable;
mod state_output;
pub mod store;
use state_output::StateOutput;
#[cfg(feature = "engine-study")]
pub mod study;
#[cfg(test)]
mod tests;
use backend::Store;
use slew_plugin_api::{
    ABI_ENTRY, ABI_VERSION, Component, Evaluation, MAX_MESSAGE, Manifest, Request, Response, Update,
};
pub use stable::{StableBinding, StableInstance};
use std::{collections::BTreeMap, sync::Arc};
use wasmtime::{Memory, Module, TypedFunc};
pub const MAX_MODULE: usize = 4 * 1024 * 1024;
const FUEL: u64 = 10_000_000;
type Result<T> = std::result::Result<T, String>;
fn error(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}
fn check_binary(bytes: &[u8]) -> Result<()> {
    if bytes.len() > MAX_MODULE || !bytes.starts_with(b"\0asm") {
        return Err("Choose a WebAssembly binary within the 4 MiB limit.".into());
    }
    Ok(())
}

#[derive(Clone)]
pub struct Plugin {
    module: Module,
    manifest: Manifest,
    catalog_meta: Option<slew_plugin_api::catalog_meta::CatalogMeta>,
    presentation: slew_plugin_api::presentation::Presentation,
    reconfiguration: slew_plugin_api::reconfiguration::Policy,
    interaction: slew_plugin_api::interaction::Interaction,
    wall_clock: slew_plugin_api::wall_clock::WallClock,
}
impl Plugin {
    pub fn load(bytes: &[u8]) -> Result<Self> {
        Self::compile(admission::validate(bytes)?)
    }

    fn compile(module: admission::Validated<'_>) -> Result<Self> {
        Self::from_module(backend::compile(&backend::engine()?, module)?)
    }

    fn from_module(module: Module) -> Result<Self> {
        let mut instance = Instance::new(&module)?;
        let Response::Manifest(manifest) = instance.call(&Request::Describe)? else {
            return Err("Plugin did not return a manifest.".into());
        };
        manifest.validate()?;
        let presentation = instance.presentation()?;
        presentation.validate(&manifest)?;
        let reconfiguration: slew_plugin_api::reconfiguration::Policy = metadata::read(
            &mut instance.store,
            &instance.memory,
            FUEL,
            instance.reconfiguration.as_ref(),
        )?;
        reconfiguration.validate(&manifest)?;
        let interaction: slew_plugin_api::interaction::Interaction = metadata::read(
            &mut instance.store,
            &instance.memory,
            FUEL,
            instance.interaction.as_ref(),
        )?;
        interaction.validate(&manifest)?;
        let wall_clock: slew_plugin_api::wall_clock::WallClock = metadata::read(
            &mut instance.store,
            &instance.memory,
            FUEL,
            instance.wall_clock.as_ref(),
        )?;
        wall_clock.validate(&manifest)?;
        let catalog_meta = if let Some(export) = &instance.catalog_meta {
            let meta: slew_plugin_api::catalog_meta::CatalogMeta =
                metadata::read(&mut instance.store, &instance.memory, FUEL, Some(export))
                    .map_err(|e| format!("Invalid catalog metadata: {e}"))?;
            meta.validate(&manifest)?;
            Some(meta)
        } else {
            None
        };
        Ok(Self {
            module,
            manifest,
            catalog_meta,
            presentation,
            reconfiguration,
            interaction,
            wall_clock,
        })
    }
    /// Load only the module with the identity and tool definitions saved in this project.
    pub fn load_dependency<'a>(
        bytes: &[u8],
        id: &str,
        version: &str,
        components: impl IntoIterator<Item = &'a Component>,
    ) -> Result<Self> {
        #[cfg(feature = "plugin-metrics")]
        let _span = metrics::timer("load_dependency");
        let plugin = Self::load(bytes)?;
        plugin.check_dependency(id, version, components)?;
        Ok(plugin)
    }

    /// Validate the saved identity and each saved tool, including on a module-cache hit.
    pub fn check_dependency<'a>(
        &self,
        id: &str,
        version: &str,
        components: impl IntoIterator<Item = &'a Component>,
    ) -> Result<()> {
        if self.manifest.id != id || self.manifest.version != version {
            return Err("Plugin identity or version does not match the circuit.".into());
        }
        for component in components {
            self.check_component(component)?;
        }
        Ok(())
    }
    pub fn library(&self) -> slew_plugin_api::presentation::Library {
        slew_plugin_api::presentation::Library {
            manifest: self.manifest.clone(),
            presentation: self.presentation.clone(),
            interaction: self.interaction.clone(),
        }
    }
    pub fn catalog_meta(&self) -> Option<&slew_plugin_api::catalog_meta::CatalogMeta> {
        self.catalog_meta.as_ref()
    }
    pub fn wall_clock(&self) -> &slew_plugin_api::wall_clock::WallClock {
        &self.wall_clock
    }
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }
    pub fn instantiate(&self, component: &Component) -> Result<Instance> {
        #[cfg(feature = "plugin-metrics")]
        let _span = metrics::timer("instantiate");
        self.check_component(component)?;
        let mut instance = Instance::new(&self.module)?;
        instance.bind_outputs(component)?;
        Ok(instance)
    }
    pub fn check_component(&self, component: &Component) -> Result<()> {
        component.validate()?;
        if component.plugin != self.manifest.id
            || component.version != self.manifest.version
            || !self.manifest.tools.contains(&component.tool)
        {
            return Err("Plugin version or definition differs from the saved component.".into());
        }
        Ok(())
    }
}
pub struct Instance {
    catalog_meta: Option<TypedFunc<(), u64>>,
    ui: Option<TypedFunc<(), u64>>,
    interaction: Option<TypedFunc<(), u64>>,
    reconfiguration: Option<TypedFunc<(), u64>>,
    frame: Option<frame::FrameApi>,
    wall_clock: Option<TypedFunc<(), u64>>,
    raster: Option<StateOutput>,
    audio: Option<StateOutput>,
    store: Store,
    memory: Memory,
    buffer: TypedFunc<u32, u32>,
    call: TypedFunc<u32, u64>,
}
impl Instance {
    fn new(module: &Module) -> Result<Self> {
        #[cfg(feature = "plugin-metrics")]
        let _span = metrics::timer("vm_new");
        let (instance, mut store) = backend::instantiate(module)?;
        let abi = instance
            .get_typed_func::<(), u32>(&mut store, ABI_ENTRY)
            .map_err(error)?;
        let abi = abi.call(&mut store, ()).map_err(error)?;
        if abi != ABI_VERSION {
            return Err("Unsupported plugin ABI version.".into());
        }
        let frame = frame::FrameApi::load(&instance, &mut store)?;
        Ok(Self {
            ui: presentation::load(&instance, &mut store)?,
            catalog_meta: metadata::load(
                &instance,
                &mut store,
                slew_plugin_api::catalog_meta::VERSION_EXPORT,
                slew_plugin_api::catalog_meta::DATA_EXPORT,
                slew_plugin_api::catalog_meta::VERSION,
            )?,
            interaction: metadata::load(
                &instance,
                &mut store,
                "slew_interaction_version",
                "slew_interaction",
                slew_plugin_api::interaction::VERSION,
            )?,
            reconfiguration: metadata::load(
                &instance,
                &mut store,
                "slew_reconfiguration_version",
                "slew_reconfiguration",
                slew_plugin_api::reconfiguration::VERSION,
            )?,
            wall_clock: metadata::load(
                &instance,
                &mut store,
                "slew_wall_clock_version",
                "slew_wall_clock",
                slew_plugin_api::wall_clock::VERSION,
            )?,
            raster: StateOutput::load(
                &instance,
                &mut store,
                "raster",
                slew_plugin_api::raster::VERSION,
            )?,
            audio: StateOutput::load(
                &instance,
                &mut store,
                "audio",
                slew_plugin_api::audio::VERSION,
            )?,
            frame,
            memory: instance
                .get_memory(&mut store, "memory")
                .ok_or("Plugin has no exported memory.")?,
            buffer: instance
                .get_typed_func(&mut store, "slew_buffer")
                .map_err(error)?,
            call: instance
                .get_typed_func(&mut store, "slew_call")
                .map_err(error)?,
            store,
        })
    }
    fn call(&mut self, request: &Request) -> Result<Response> {
        let bytes = timed!("encode", serde_json::to_vec(request)).map_err(error)?;
        if bytes.len() > MAX_MESSAGE {
            return Err("Plugin request exceeds message limit.".into());
        }
        self.store.set_fuel(FUEL).map_err(error)?;
        let offset = timed!(
            "guest_buffer",
            self.buffer.call(&mut self.store, bytes.len() as u32)
        )
        .map_err(error)?;
        timed!(
            "encode",
            self.memory.write(&mut self.store, offset as usize, &bytes)
        )
        .map_err(error)?;
        let packed = timed!(
            "guest_dispatch",
            self.call.call(&mut self.store, bytes.len() as u32)
        );
        #[cfg(feature = "engine-study")]
        study::record_remaining(&self.store)?;
        let packed = packed.map_err(error)?;
        let length = (packed >> 32) as usize;
        if length > MAX_MESSAGE {
            return Err("Plugin response exceeds message limit.".into());
        }
        #[cfg(feature = "plugin-metrics")]
        metrics::on_call(|c| {
            c.json_calls += 1;
            c.request_bytes += bytes.len();
            c.response_bytes += length;
        });
        #[cfg(feature = "plugin-metrics")]
        let _decode = metrics::timer("decode");
        let mut output = vec![0; length];
        self.memory
            .read(&self.store, packed as u32 as usize, &mut output)
            .map_err(error)?;
        match serde_json::from_slice(&output).map_err(error)? {
            Response::Error(e) => Err(e.chars().take(2048).collect()),
            other => Ok(other),
        }
    }
    pub fn evaluate(&mut self, component: &Component, request: Evaluation) -> Result<Update> {
        component.tool.validate_evaluation(&request)?;
        let Response::Update(update) = self.call(&Request::Evaluate(request))? else {
            return Err("Plugin did not return an evaluation result.".into());
        };
        component.tool.validate_update(&update)?;
        Ok(update)
    }
}
#[derive(Clone, Default)]
pub struct Registry {
    entries: Arc<BTreeMap<(String, String), Arc<Plugin>>>,
    failures: Arc<BTreeMap<(String, String), String>>,
}
impl Registry {
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.entries, &other.entries) && Arc::ptr_eq(&self.failures, &other.failures)
    }
    /// Preserve a running VM only when its exact loaded module is still registered.
    pub fn same_plugin(&self, other: &Self, component: &Component) -> bool {
        let key = (component.plugin.clone(), component.version.clone());
        match (self.entries.get(&key), other.entries.get(&key)) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
    pub fn load(&mut self, bytes: &[u8]) -> Result<()> {
        let plugin = Plugin::load(bytes)?;
        self.insert(plugin)
    }
    pub fn insert(&mut self, plugin: Plugin) -> Result<()> {
        let key = (plugin.manifest.id.clone(), plugin.manifest.version.clone());
        if self.entries.contains_key(&key) {
            return Err("This plugin version is already loaded.".into());
        }
        Arc::make_mut(&mut self.failures).remove(&key);
        Arc::make_mut(&mut self.entries).insert(key, Arc::new(plugin));
        Ok(())
    }
    pub fn unavailable(&mut self, plugin: String, version: String, message: String) {
        let key = (plugin, version);
        Arc::make_mut(&mut self.entries).remove(&key);
        Arc::make_mut(&mut self.failures).insert(key, message);
    }
    pub fn libraries(&self) -> impl Iterator<Item = slew_plugin_api::presentation::Library> + '_ {
        self.entries.values().map(|p| p.library())
    }
    pub fn manifests(&self) -> impl Iterator<Item = &Manifest> {
        self.entries.values().map(|p| p.manifest())
    }
    pub fn catalog_meta(
        &self,
        component: &Component,
    ) -> Option<&slew_plugin_api::catalog_meta::ToolMeta> {
        let plugin = self.plugin(component).ok()?;
        plugin.check_component(component).ok()?;
        plugin.catalog_meta()?.tool(&component.tool.id)
    }
    pub fn has_component(&self, component: &Component) -> bool {
        self.plugin(component)
            .is_ok_and(|plugin| plugin.check_component(component).is_ok())
    }
    pub fn instantiate(&self, component: &Component) -> Result<Instance> {
        self.plugin(component)?.instantiate(component)
    }
    pub fn instantiate_stable(&self, component: &Component) -> Result<StableInstance> {
        self.plugin(component)?.instantiate_stable(component)
    }
    /// Validate Stable declarations once. The returned binding owns no guest state.
    pub fn stable_binding(&self, component: &Component) -> Result<Arc<StableBinding>> {
        self.plugin(component)?.stable_binding(component)
    }
    /// Identical admitted modules or matching missing-dependency diagnostics.
    pub fn same_modules(&self, other: &Self) -> bool {
        self.same(other)
            || (self.failures == other.failures
                && self.entries.len() == other.entries.len()
                && self.entries.iter().all(|(key, plugin)| {
                    other
                        .entries
                        .get(key)
                        .is_some_and(|p| p.module.image_range() == plugin.module.image_range())
                }))
    }
    fn plugin(&self, component: &Component) -> Result<&Plugin> {
        self.entries
            .get(&(component.plugin.clone(), component.version.clone()))
            .ok_or_else(|| {
                if let Some(message) = self
                    .failures
                    .get(&(component.plugin.clone(), component.version.clone()))
                {
                    return message.clone();
                }
                format!(
                    "Plugin not loaded: {} {}",
                    component.plugin, component.version
                )
            })
            .map(Arc::as_ref)
    }
}
