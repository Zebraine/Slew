use super::*;
use crate::module_cache::{Outcome, load};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
};

struct Private(PathBuf);
impl Private {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("slew-cache-test-{}-{name}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Private {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn record(root: &Path) -> PathBuf {
    let files: Vec<_> = fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(files.len(), 1);
    files.into_iter().next().unwrap()
}

#[test]
fn compact_disk_records_are_private_and_distinct_from_desktop() {
    use crate::module_cache::ModuleMemoryCache;
    let tmp = Private::new("compact");
    let root = tmp.0.join("cache");
    let bytes = wasm(&Response::Manifest(manifest()), ABI_VERSION, "");
    let compact = || {
        ModuleMemoryCache::default()
            .load_compact_with_cache(&bytes, Some(&root))
            .unwrap()
            .1
    };
    assert_eq!(compact(), Outcome::Miss);
    let entry = record(&root);
    assert_eq!(
        fs::metadata(&entry).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(load(&bytes, &root).unwrap().1, Outcome::Miss);
    assert_eq!(compact(), Outcome::Hit);
    assert_eq!(load(&bytes, &root).unwrap().1, Outcome::Hit);
    fs::write(&entry, b"damaged").unwrap();
    assert!(matches!(compact(), Outcome::Rebuilt(_)));
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(compact(), Outcome::Bypassed(_)));
}

#[test]
fn validated_module_is_reused_and_corruption_is_rebuilt_from_wasm() {
    let tmp = Private::new("restore");
    let root = tmp.0.join("cache");
    let bytes = wasm(&Response::Manifest(manifest()), ABI_VERSION, "");
    assert_eq!(load(&bytes, &root).unwrap().1, Outcome::Miss);
    let (plugin, status) = load(&bytes, &root).unwrap();
    assert_eq!(status, Outcome::Hit);
    assert!(plugin.check_dependency("wrong", "1.0", []).is_err());
    let entry = record(&root);
    let mut data = fs::read(&entry).unwrap();
    let last = data.len() - 1;
    data[last] ^= 1;
    fs::write(&entry, &data).unwrap();
    assert!(matches!(
        load(&bytes, &root).unwrap().1,
        Outcome::Rebuilt(_)
    ));
    fs::write(&entry, b"truncated").unwrap();
    assert!(matches!(
        load(&bytes, &root).unwrap().1,
        Outcome::Rebuilt(_)
    ));
    assert_eq!(load(&bytes, &root).unwrap().1, Outcome::Hit);
    let rejected = wasm(
        &Response::Manifest(Manifest {
            abi: 4,
            ..manifest()
        }),
        ABI_VERSION,
        "",
    );
    let other = tmp.0.join("rejected");
    assert!(load(&rejected, &other).is_err());
    assert_eq!(fs::read_dir(other).unwrap().count(), 0);
}

#[test]
fn untrusted_paths_use_uncached_wasmtime_and_preserve_the_target() {
    let tmp = Private::new("paths");
    let bytes = wasm(&Response::Manifest(manifest()), ABI_VERSION, "");
    let outside = tmp.0.join("other");
    fs::create_dir(&outside).unwrap();
    let link = tmp.0.join("link");
    symlink(&outside, &link).unwrap();
    let root = tmp.0.join("cache");
    for bad in [
        link.join("cache"),
        link,
        tmp.0.join("../bad"),
        PathBuf::from("relative"),
    ] {
        let (_, status) = load(&bytes, &bad).unwrap();
        assert!(matches!(status, Outcome::Bypassed(_)));
    }
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    assert_eq!(load(&bytes, &root).unwrap().1, Outcome::Miss);
    let entry = record(&root);
    let sentinel = outside.join("sentinel");
    fs::write(&sentinel, b"untouched").unwrap();
    fs::remove_file(&entry).unwrap();
    symlink(&sentinel, &entry).unwrap();
    assert!(matches!(
        load(&bytes, &root).unwrap().1,
        Outcome::Bypassed(_)
    ));
    assert_eq!(fs::read(&sentinel).unwrap(), b"untouched");
    assert!(entry.is_symlink());
    for permissions in [0o755, 0o500] {
        fs::set_permissions(&root, fs::Permissions::from_mode(permissions)).unwrap();
        assert!(matches!(
            load(&bytes, &root).unwrap().1,
            Outcome::Bypassed(_)
        ));
    }
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn stale_record_key_misses_and_concurrent_writers_publish_complete_records() {
    use sha2::{Digest, Sha256};
    use std::sync::Barrier;
    let tmp = Private::new("publication");
    let bytes = wasm(&Response::Manifest(manifest()), ABI_VERSION, "");
    let root = tmp.0.join("cache");
    let barrier = Barrier::new(2);
    std::thread::scope(|scope| {
        let open = || {
            barrier.wait();
            let (p, result) = load(&bytes, &root).unwrap();
            assert_eq!(p.manifest(), &manifest());
            assert!(matches!(result, Outcome::Miss | Outcome::Hit));
        };
        let first = scope.spawn(open);
        open();
        first.join().unwrap();
    });
    assert_eq!(load(&bytes, &root).unwrap().1, Outcome::Hit);
    // A correctly checksummed record for another cache key is an ordinary miss.
    let entry = record(&root);
    let mut record = fs::read(&entry).unwrap();
    let (sum, body) = record.split_at_mut(32);
    body[0] ^= 1;
    sum.copy_from_slice(&Sha256::digest(body));
    fs::write(&entry, record).unwrap();
    assert_eq!(load(&bytes, &root).unwrap().1, Outcome::Miss);
    assert_eq!(load(&bytes, &root).unwrap().1, Outcome::Hit);
}

#[test]
fn obsolete_upstream_namespace_rebuilds_once() {
    use sha2::{Digest, Sha256};
    let tmp = Private::new("obsolete");
    let bytes = wasm(&Response::Manifest(manifest()), ABI_VERSION, "");
    assert_eq!(load(&bytes, &tmp.0).unwrap().1, Outcome::Miss);
    let path = record(&tmp.0);
    let mut old = fs::read(&path).unwrap();
    let (sum, body) = old.split_at_mut(32);
    // Keep the valid artifact intact and model an old Wasmtime compiler namespace.
    let start = 32 + b"LRSW\x02".len() + b"wasmtime-".len();
    assert_ne!(body[start], b'z');
    body[start] = b'z';
    sum.copy_from_slice(&Sha256::digest(body));
    fs::write(path, old).unwrap();
    assert!(matches!(
        load(&bytes, &tmp.0).unwrap().1,
        Outcome::Rebuilt(_)
    ));
    assert_eq!(load(&bytes, &tmp.0).unwrap().1, Outcome::Hit);
}

#[test]
fn scratch_cleanup_is_independent_of_background_cache_statistics() {
    let tmp = Private::new("cleanup");
    let bytes = wasm(&Response::Manifest(manifest()), ABI_VERSION, "");
    assert_eq!(load(&bytes, &tmp.0).unwrap().1, Outcome::Miss);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..12 {
                    assert_eq!(load(&bytes, &tmp.0).unwrap().1, Outcome::Hit);
                }
            });
        }
    });
    assert!(record(&tmp.0).is_file());
}

#[test]
fn legacy_and_disallowed_modules_never_open_the_native_cache() {
    let tmp = Private::new("selection");
    let root = tmp.0.join("cache");
    for entry in ["slew_abi", "slew_abi4_wasmtime", "slew_abi4_other"] {
        let bytes = wasm_entry(&Response::Manifest(manifest()), 4, entry, "");
        assert!(load(&bytes, &root).is_err());
        assert!(!root.exists());
    }
}

#[test]
fn distinct_modules_stay_warm_in_both_orders_across_fresh_engines() {
    let mut screen = slew_plugin_fixtures::Fixture::new(manifest());
    screen.image = Some(slew_plugin_api::raster::Image {
        revision: 1,
        width: 1,
        height: 1,
        bounds: [[-10, -10], [10, 10]],
        pixels: vec![80, 140, 200, 255],
    });
    let display = screen.wasm();
    let display = display.as_slice();
    let input = slew_plugin_fixtures::keyboard();
    let tmp = Private::new("game");
    for (i, [a, b]) in [[display, input], [input, display]].into_iter().enumerate() {
        let root = tmp.0.join(i.to_string());
        let (first, miss_a) = load(a, &root).unwrap();
        let (second, miss_b) = load(b, &root).unwrap();
        assert_eq!((miss_a, miss_b), (Outcome::Miss, Outcome::Miss));
        assert_ne!(first.manifest().id, second.manifest().id);
        for (bytes, expected) in [(a, &first), (b, &second), (b, &second), (a, &first)] {
            let (plugin, outcome) = load(bytes, &root).unwrap();
            assert_eq!(outcome, Outcome::Hit);
            assert_eq!(plugin.manifest(), expected.manifest());
            if bytes == display {
                let mut instance = plugin
                    .instantiate_stable(&screen.manifest.components()[0])
                    .unwrap();
                let state = instance.reset(&[]).unwrap().state;
                assert_eq!(
                    instance.raster(&state, None).unwrap().as_deref(),
                    screen.image.as_ref()
                );
            }
        }
        assert_eq!(fs::read_dir(root).unwrap().count(), 2);
    }
}

// Real fingerprints depend on the target and CPU. Generate distinct, valid
// binaries for every set without assuming any particular host's key prefixes.
fn colliding_modules() -> [Vec<Vec<u8>>; 16] {
    let engine = wasmtime::Engine::new(&backend::wasmtime_config()).unwrap();
    let mut sets: [Vec<Vec<u8>>; 16] = Default::default();
    for index in 0..1024 {
        let mut m = manifest();
        m.name = format!("Test {index:04}");
        let bytes = wasm(&Response::Manifest(m), ABI_VERSION, "");
        let set = crate::module_cache::set_for_test(&engine, &bytes) as usize;
        if sets[set].len() < 3 {
            sets[set].push(bytes);
        }
        if sets.iter().all(|s| s.len() == 3) {
            return sets;
        }
    }
    panic!("failed to find three keys per set");
}

#[test]
fn two_ways_survive_racing_publication_and_evict_only_within_the_full_set() {
    let tmp = Private::new("two-ways");
    let sets = colliding_modules();
    // Two processes may both initially observe two empty ways.
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        for bytes in &sets[0][..2] {
            scope.spawn(|| {
                barrier.wait();
                assert_eq!(load(bytes, &tmp.0).unwrap().1, Outcome::Miss);
            });
        }
    });
    for set in &sets[1..] {
        for bytes in &set[..2] {
            assert_eq!(load(bytes, &tmp.0).unwrap().1, Outcome::Miss);
        }
    }
    assert_eq!(fs::read_dir(&tmp.0).unwrap().count(), 32);
    for set in &sets {
        for index in [0, 1, 0] {
            assert_eq!(load(&set[index], &tmp.0).unwrap().1, Outcome::Hit);
        }
    }
    let before: BTreeMap<_, _> = fs::read_dir(&tmp.0)
        .unwrap()
        .map(|f| {
            let path = f.unwrap().path();
            (path.clone(), fs::read(path).unwrap())
        })
        .collect();
    assert_eq!(load(&sets[0][2], &tmp.0).unwrap().1, Outcome::Miss);
    assert_eq!(load(&sets[0][2], &tmp.0).unwrap().1, Outcome::Hit);
    assert_eq!(fs::read_dir(&tmp.0).unwrap().count(), 32);
    let changed: Vec<_> = before
        .iter()
        .filter(|(p, b)| fs::read(p).unwrap() != **b)
        .collect();
    assert_eq!(changed.len(), 1);
    assert!(
        changed[0]
            .0
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("v2-00-")
    );
}

#[test]
fn v1_records_are_ignored_and_untrusted_v2_entries_are_never_replaced() {
    use sha2::{Digest, Sha256};
    let tmp = Private::new("layout");
    let root = tmp.0.join("cache");
    let bytes = wasm(&Response::Manifest(manifest()), ABI_VERSION, "");
    assert_eq!(load(&bytes, &root).unwrap().1, Outcome::Miss);
    let path = record(&root);
    let old = root.join("slot-04");
    fs::rename(&path, &old).unwrap();
    let original = fs::read(&old).unwrap();
    assert_eq!(load(&bytes, &root).unwrap().1, Outcome::Miss);
    assert_eq!(fs::read(&old).unwrap(), original);
    // Even a checksummed record of an unknown layout must be rebuilt.
    let mut unknown = fs::read(&path).unwrap();
    let (sum, body) = unknown.split_at_mut(32);
    body[32 + b"LRSW".len()] ^= 1;
    sum.copy_from_slice(&Sha256::digest(body));
    fs::write(&path, unknown).unwrap();
    assert!(matches!(
        load(&bytes, &root).unwrap().1,
        Outcome::Rebuilt(_)
    ));
    let link = tmp.0.join("alias");
    fs::hard_link(&path, &link).unwrap();
    assert!(matches!(
        load(&bytes, &root).unwrap().1,
        Outcome::Bypassed(_)
    ));
    fs::remove_file(link).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(matches!(
        load(&bytes, &root).unwrap().1,
        Outcome::Bypassed(_)
    ));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(16 * 1024 * 1024 + 1)
        .unwrap();
    assert!(matches!(
        load(&bytes, &root).unwrap().1,
        Outcome::Rebuilt(_)
    ));
    assert_eq!(load(&bytes, &root).unwrap().1, Outcome::Hit);
}

#[test]
fn changed_source_at_same_path_cannot_hit_old_ram_or_disk_entries() {
    use crate::module_cache::ModuleMemoryCache;
    let tmp = Private::new("source");
    let root = tmp.0.join("cache");
    let source = tmp.0.join("plugin.wasm");
    let cache = ModuleMemoryCache::default();
    let open = || -> Result<(Plugin, Outcome)> {
        let bytes = fs::read(&source).map_err(error)?;
        cache.load(&bytes, Some(&root))
    };
    let mut manifest = manifest();
    let original = wasm(&Response::Manifest(manifest.clone()), ABI_VERSION, "");
    fs::write(&source, &original).unwrap();
    assert_eq!(open().unwrap().1, Outcome::Miss);
    assert_eq!(open().unwrap().1, Outcome::RamHit);
    fs::remove_file(&source).unwrap();
    assert!(open().is_err());
    fs::write(&source, b"broken").unwrap();
    assert!(open().is_err());
    let saved = manifest.clone();
    manifest.id = "test.another".into();
    let replacement = wasm(&Response::Manifest(manifest.clone()), ABI_VERSION, "");
    assert_eq!(original.len(), replacement.len());
    fs::write(&source, &replacement).unwrap();
    let (plugin, outcome) = open().unwrap();
    assert_eq!(outcome, Outcome::Miss);
    assert_eq!(plugin.manifest(), &manifest);
    assert!(
        plugin
            .check_dependency(&saved.id, &saved.version, [])
            .is_err()
    );
    assert_eq!(load(&replacement, &root).unwrap().1, Outcome::Hit);
    fs::write(&source, &original).unwrap();
    let (plugin, outcome) = open().unwrap();
    assert_eq!(outcome, Outcome::RamHit);
    assert_eq!(plugin.manifest(), &saved);
    assert_eq!(load(&original, &root).unwrap().1, Outcome::Hit);
}
