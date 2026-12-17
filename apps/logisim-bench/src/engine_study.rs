//! Each cache observation reopens the actual project, then checks its entire four-state trace.
use super::*;
use logisim_plugin::study::{Loader, Reuse};
use std::path::Path;

pub fn run(mut args: impl Iterator<Item = String>) -> Result<Value> {
    let action = args.next().ok_or("Expected trace, cached-trace or opens")?;
    let name = args.next().ok_or("Expected plugin or single-cycle")?;
    if !matches!(name.as_str(), "plugin" | "single-cycle") {
        return Err("Expected plugin or single-cycle".into());
    }
    if action == "trace" {
        let (_, runs) = options(std::iter::once(name.clone()).chain(args))?;
        let mut report = benchmark(&name, runs)?;
        report["fuel_per_request"] = json!(10_000_000);
        return Ok(report);
    }
    let mode = args.next().ok_or("Expected a reuse policy")?;
    let (_, runs) = options(std::iter::once(name.clone()).chain(args))?;
    match action.as_str() {
        "cached-trace" if mode == "module-cache" => {
            let mut loader = Loader::new(Reuse::PrivateModules(private_cache()?));
            let mut report = benchmark_with(&name, runs, |wasm| loader.load(wasm))?;
            report["cache_hits"] = json!(loader.hits);
            report["cache_misses"] = json!(loader.misses);
            report["cache_warning"] = json!(loader.cache_error());
            Ok(report)
        }
        "opens" => {
            let reuse = match mode.as_str() {
                "none" => Reuse::None,
                "engine" => Reuse::Engine,
                "module" => Reuse::Module,
                "private-disk" => {
                    // Only the comparison runner provisions this disposable, trusted directory.
                    let path = std::env::var_os("LOGISIM_BENCH_PRIVATE_CACHE").ok_or(
                        "Set LOGISIM_BENCH_PRIVATE_CACHE to a fresh private benchmark directory",
                    )?;
                    Reuse::Disk(path.into())
                }
                "module-cache" => Reuse::PrivateModules(private_cache()?),
                _ => return Err("Unknown module reuse policy".into()),
            };
            let mut loader = Loader::new(reuse);
            let mut rows = Vec::new();
            for _ in 0..=runs {
                let mut recording = logisim_plugin::metrics::Recording::default();
                let start = Instant::now();
                let mut opened = phases::capture(&mut recording, || {
                    open(Fixture::load_with(&name, Path::new("."), |bytes| {
                        loader.load(bytes)
                    }))
                })?;
                let elapsed = ms(start.elapsed());
                let trace = trial(&opened.fixture, &mut opened.sim)?.trace;
                if trace.digest != opened.fixture.stimulus.expected_digest() {
                    return Err(format!("Trace mismatch reopening {name}").into());
                }
                rows.push(
                    json!({"open_ms":elapsed,"first_settle_ms":opened.first_settle_ms,
                    "hits_so_far":loader.hits,"misses_so_far":loader.misses,
                    "spans":recording.spans,"digest":format!("{:016x}",trace.digest),
                    "ticks":trace.ticks,"steps":trace.steps,"diagnostics":0,"cache_warning":loader.cache_error(),
                    "module_load_ms":opened.fixture.module_load_ms,
                    "plugin_abi":opened.fixture.plugin_abi,
                    "wasm_engine":opened.fixture.plugin_abi.map(|_| "wasmtime")}),
                );
            }
            // Read after the timed trials. Linux wait4 can also include the launcher’s
            // high-water mark before exec, which overstates a cache hit's memory cost.
            let peak_rss_kib = std::fs::read_to_string("/proc/self/status")
                .ok()
                .and_then(|text| {
                    let line = text.lines().find_map(|line| line.strip_prefix("VmHWM:"))?;
                    line.split_whitespace().next()?.parse::<u64>().ok()
                });
            Ok(json!({"schema":1,"workload":name,"reuse":mode,"opens":rows,
                "cache_error":loader.cache_error(),"peak_rss_kib":peak_rss_kib}))
        }
        _ => Err("Expected trace, cached-trace or opens".into()),
    }
}

fn private_cache() -> Result<std::path::PathBuf> {
    Ok(std::env::var_os("LOGISIM_BENCH_PRIVATE_CACHE")
        .ok_or("Set LOGISIM_BENCH_PRIVATE_CACHE to a private benchmark directory")?
        .into())
}
