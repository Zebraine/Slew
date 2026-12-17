use super::*;
use crate::module_cache::{ModuleMemoryCache, Outcome};

fn sample(index: usize) -> Vec<u8> {
    let mut m = execution_manifest(AllowedEngines::Both);
    m.name = format!("Example {index}");
    wasm(&Response::Manifest(m), 4, "")
}

#[test]
fn hit_revalidates_saved_contract_and_creates_isolated_instances() {
    let cache = ModuleMemoryCache::default();
    let bytes = sample(0);
    let (a, miss) = cache.load(&bytes, None).unwrap();
    let (b, hit) = cache.load(&bytes, None).unwrap();
    assert_eq!((miss, hit), (Outcome::Miss, Outcome::RamHit));
    let m = a.manifest();
    let components = m.components();
    b.check_dependency(&m.id, &m.version, &components).unwrap();
    assert!(b.check_dependency("wrong", &m.version, []).is_err());
    assert!(b.check_dependency(&m.id, "2", []).is_err());
    let mut changed = components[0].clone();
    changed.tool.bounds[1][0] += 10;
    assert!(b.check_dependency(&m.id, &m.version, [&changed]).is_err());

    let mut first = a.instantiate(&components[0]).unwrap();
    first.memory.write(&mut first.store, 256, &[42]).unwrap();
    first.store.set_fuel(0).unwrap();
    let mut second = b.instantiate(&components[0]).unwrap();
    let mut byte = [0];
    second.memory.read(&second.store, 256, &mut byte).unwrap();
    assert_eq!(byte, [0]);
    assert!(matches!(
        second.call(&Request::Describe),
        Ok(Response::Manifest(_))
    ));
    let mut left = Registry::default();
    let mut right = Registry::default();
    left.insert(a).unwrap();
    right.insert(b).unwrap();
    assert!(!left.same_plugin(&right, &components[0]));
}

#[test]
fn concurrent_loads_share_only_one_successful_compilation() {
    let cache = ModuleMemoryCache::default();
    let bytes = sample(1);
    let start = std::sync::Barrier::new(8);
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    start.wait();
                    let (plugin, outcome) = cache.load(&bytes, None).unwrap();
                    assert_eq!(plugin.manifest().name, "Example 1");
                    outcome
                })
            })
            .collect();
        let outcomes: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
        assert_eq!(outcomes.iter().filter(|o| **o == Outcome::Miss).count(), 1);
        assert_eq!(
            outcomes.iter().filter(|o| **o == Outcome::RamHit).count(),
            7
        );
    });
}

#[test]
fn ram_cache_evicts_in_fifo_order_and_does_not_cache_legacy_or_failed_loads() {
    let cache = ModuleMemoryCache::default();
    let load = |bytes: &[u8]| cache.load(bytes, None).map(|(_, outcome)| outcome);
    for i in 0..16 {
        assert_eq!(load(&sample(i)), Ok(Outcome::Miss));
    }
    let legacy = wasm(&Response::Manifest(manifest()), 1, "");
    let forbidden = wasm(
        &Response::Manifest(execution_manifest(AllowedEngines::Wasmi)),
        4,
        "",
    );
    let mismatch = wasm(&Response::Manifest(manifest()), 4, "");
    let trap = wasm(
        &Response::Manifest(execution_manifest(AllowedEngines::Both)),
        4,
        "unreachable",
    );
    for _ in 0..2 {
        assert_eq!(load(&legacy), Ok(Outcome::LegacyWasmi));
        assert!(load(&forbidden).unwrap_err().contains("does not permit"));
        assert!(load(&mismatch).is_err());
        assert!(load(&trap).is_err());
    }
    assert_eq!(load(&sample(0)), Ok(Outcome::RamHit));
    assert_eq!(load(&sample(16)), Ok(Outcome::Miss));
    assert_eq!(load(&sample(1)), Ok(Outcome::RamHit));
    assert_eq!(load(&sample(0)), Ok(Outcome::Miss));
}

#[test]
fn image_and_source_costs_evict_before_the_entry_limit() {
    // At 16 × 4 MiB the source allowance alone fills the byte budget.
    // The compilation images must therefore evict the oldest entry.
    let cache = ModuleMemoryCache::default();
    let large = |index| {
        let mut bytes = sample(index);
        // Pad with an inert custom section: id, four-byte LEB size, empty name.
        let size = MAX_MODULE - bytes.len() - 5;
        bytes.extend([
            0,
            (size as u8) | 0x80,
            (size >> 7) as u8 | 0x80,
            (size >> 14) as u8 | 0x80,
            (size >> 21) as u8,
            0,
        ]);
        bytes.resize(MAX_MODULE, 0);
        bytes
    };
    for index in 0..16 {
        assert_eq!(cache.load(&large(index), None).unwrap().1, Outcome::Miss);
    }
    assert_eq!(cache.load(&large(15), None).unwrap().1, Outcome::RamHit);
    assert_eq!(cache.load(&large(0), None).unwrap().1, Outcome::Miss);
}
