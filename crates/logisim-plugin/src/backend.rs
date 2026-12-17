//! Wasmtime compilation and per-instance resource limits.
use super::{FUEL, Result, admission, error};
pub(super) use wasmtime::{Engine, Instance};
pub(super) type Store = wasmtime::Store<wasmtime::StoreLimits>;
pub(super) const MEMORY_BYTES: usize = 16 * 1024 * 1024;
pub(super) const TABLE_ELEMENTS: usize = 10_000;

pub(super) fn engine() -> Result<Engine> {
    Engine::new(&wasmtime_config()).map_err(error)
}

pub(super) fn compile(
    engine: &Engine,
    module: admission::Validated<'_>,
) -> Result<wasmtime::Module> {
    timed!("module_compile", compile_native(engine, module.bytes())).map_err(error)
}

// Wasmtime runs its parallel iterators in the calling Rayon pool. Share a bounded
// pool across all engines, without changing the host's global Rayon configuration.
fn compiler_pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: std::sync::LazyLock<Option<rayon::ThreadPool>> = std::sync::LazyLock::new(|| {
        let threads = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(6);
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|i| format!("wasm-compiler-{i}"))
            .build()
            .ok()
    });
    POOL.as_ref()
}

fn compile_native(engine: &wasmtime::Engine, bytes: &[u8]) -> wasmtime::Result<wasmtime::Module> {
    let compile = || wasmtime::Module::new(engine, bytes);
    match compiler_pool() {
        Some(pool) => pool.install(compile),
        None => compile(),
    }
}

pub(super) fn wasmtime_config() -> wasmtime::Config {
    let mut config = wasmtime::Config::new();
    config
        .consume_fuel(true)
        .cranelift_opt_level(wasmtime::OptLevel::Speed)
        .parallel_compilation(compiler_pool().is_some());
    config
}

// A service holding many live projects trades explicit bounds checks for a
// smaller address-space footprint. Keep Wasmtime's guards and the same limiter.
// Interactive simulations retain Wasmtime's default guard-based fast path.
pub(super) fn compact_engine() -> Result<Engine> {
    let mut config = wasmtime_config();
    config
        .memory_reservation(MEMORY_BYTES as u64)
        .memory_reservation_for_growth(0)
        .memory_may_move(false);
    Engine::new(&config).map_err(error)
}

pub(super) fn instantiate(module: &wasmtime::Module) -> Result<(Instance, Store)> {
    let limits = wasmtime::StoreLimitsBuilder::new()
        .memory_size(MEMORY_BYTES)
        .memories(1)
        .tables(1)
        .table_elements(TABLE_ELEMENTS)
        .instances(1)
        .trap_on_grow_failure(true)
        .build();
    let mut store = Store::new(module.engine(), limits);
    store.limiter(|s| s);
    store.set_fuel(FUEL).map_err(error)?;
    let instance = Instance::new(&mut store, module, &[]).map_err(error)?;
    Ok((instance, store))
}
