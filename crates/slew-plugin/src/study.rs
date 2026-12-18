//! Isolated benchmark controls. Each open still constructs fresh stores and validates metadata.
use super::*;
use backend::Engine;
mod disk;

// Buffer allocation and dispatch share one refill. Sample before propagating a dispatch trap.
pub(super) fn record_remaining(store: &Store) -> Result<()> {
    let left = store.get_fuel().map_err(error)?;
    metrics::on_call(|calls| calls.remaining_fuel.push(left));
    Ok(())
}

#[derive(PartialEq, Eq)]
pub enum Reuse {
    None,
    Engine,
    Module,
    Disk(std::path::PathBuf),
    PrivateModules(std::path::PathBuf),
}

pub struct Loader {
    reuse: Reuse,
    engine: Option<Engine>,
    // One bounded entry. Exact source bytes avoid hash collisions. The engine, build and
    // target are fixed for the lifetime of the entry. No native bytes cross a trust boundary.
    entry: Option<(Vec<u8>, Module)>,
    disk: Option<wasmtime::Cache>,
    disk_error: Option<String>,
    pub hits: usize,
    pub misses: usize,
}
impl Loader {
    pub fn new(reuse: Reuse) -> Self {
        Self {
            reuse,
            engine: None,
            entry: None,
            disk: None,
            disk_error: None,
            hits: 0,
            misses: 0,
        }
    }

    pub fn cache_error(&self) -> Option<&str> {
        self.disk_error.as_deref()
    }

    pub fn load(&mut self, bytes: &[u8]) -> Result<Plugin> {
        if let Reuse::PrivateModules(path) = &self.reuse {
            let (plugin, outcome) = crate::module_cache::load(bytes, path)?;
            self.disk_error = outcome.warning().map(str::to_owned);
            if outcome == crate::module_cache::Outcome::Hit {
                self.hits += 1;
            } else {
                self.misses += 1;
            }
            return Ok(plugin);
        }
        if let Some((key, module)) = &self.entry
            && key == bytes
        {
            self.hits += 1;
            return Plugin::from_module(module.clone());
        }
        if let Reuse::Disk(path) = &self.reuse {
            if self.disk.is_none() && self.disk_error.is_none() {
                match disk::open(path) {
                    Ok(cache) => self.disk = Some(cache),
                    Err(e) => self.disk_error = Some(e),
                }
            }
            let mut settings = backend::wasmtime_config();
            settings.cache(self.disk.clone());
            let engine = wasmtime::Engine::new(&settings).map_err(error)?;
            let hits = self.disk.as_ref().map_or(0, |c| c.cache_hits());
            let module = backend::compile(&engine, admission::validate(bytes)?)?;
            if self.disk.as_ref().is_some_and(|c| c.cache_hits() > hits) {
                self.hits += 1;
            } else {
                self.misses += 1;
            }
            return Plugin::from_module(module);
        }
        self.misses += 1;
        if self.reuse == Reuse::None {
            return Plugin::load(bytes);
        }
        if self.engine.is_none() {
            self.engine = Some(backend::engine()?);
        }
        let module = backend::compile(
            self.engine.as_ref().expect("initialized engine"),
            admission::validate(bytes)?,
        )?;
        let plugin = Plugin::from_module(module.clone())?;
        if self.reuse == Reuse::Module {
            self.entry = Some((bytes.to_vec(), module));
        }
        Ok(plugin)
    }
}
