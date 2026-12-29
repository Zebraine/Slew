use super::*;
use crate::libraries::inspect_circuit_library;
use std::fs;

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("slew-bundle-{}", getrandom::u64().unwrap()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn project() -> Project {
    let mut p = Project::default();
    p.main_circuit_mut().circuit.agent_ids.circuit = Some(42);
    p
}

fn source(plugin: &str) -> PluginSource {
    PluginSource {
        plugin: plugin.into(),
        version: "1".into(),
        path: format!("/host/{plugin}.wasm"),
        fallback: "/private/module.wasm".into(),
    }
}

fn export(p: &Project, include_library_sources: bool) -> Result<(Vec<u8>, BundleSummary)> {
    export_bundle(
        p,
        ExportBundleOptions {
            project_name: "Board.lrs".into(),
            include_library_sources,
        },
        &LibrarySearchPaths::default(),
        |s, files, _| {
            assert_eq!(files[0].path, Path::new(&s.path));
            Ok((files[0].path.clone(), s.plugin.as_bytes().to_vec()))
        },
    )
}

fn validate(_: &Project, module: &BundledWasm) -> std::result::Result<(), String> {
    if module.bytes == module.plugin.as_bytes() {
        Ok(())
    } else {
        Err("Invalid module".into())
    }
}

fn sample() -> Bundle {
    let mut p = project();
    p.plugin_sources.push(source("alu"));
    codec::decode(&export(&p, false).unwrap().0).unwrap()
}

fn rejected(mut bundle: Bundle, change: impl FnOnce(&mut Bundle)) {
    change(&mut bundle);
    let bytes = codec::encode(&bundle).unwrap();
    assert!(inspect_bundle(&bytes, |_, _| panic!("must preflight before Wasm")).is_err());
}

#[test]
fn packed_v1_frame_is_deterministic_and_uses_byte_strings() {
    let mut p = project();
    p.plugin_sources = vec![source("zip"), source("alu")];
    let original = p.clone();
    let (bytes, summary) = export(&p, false).unwrap();
    assert_eq!(p, original);
    assert_eq!(
        export(&p, false).unwrap(),
        (bytes.clone(), inspect_bundle(&bytes, validate).unwrap())
    );
    assert!(
        bytes.starts_with(b"LRSB\0\0\x01\xa6\0\x6bslew-bundle\x01\x01\x02\x69Board.lrs\x03\x58")
    );
    assert!(!bytes.windows(5).any(|w| w == b"/host"));
    assert_eq!(summary.project_version, 1);
    assert_eq!(summary.wasm_modules[0].plugin, "alu");
    assert_eq!(summary.circuits.main, "main");
    assert_eq!(summary.circuits.count, 1);
    assert_eq!(summary, inspect_bundle(&bytes, validate).unwrap());
    let bundle = codec::decode(&bytes).unwrap();
    assert_eq!(summary.project_sha256, sha256(&bundle.project_bytes));
    assert_eq!(summary.project_bytes, bundle.project_bytes.len());
    let saved = parse_native(&bundle.project_bytes).unwrap();
    assert!(saved.plugin_sources.iter().all(|s| s.fallback.is_empty()));
    assert_eq!(saved.plugin_sources[0].path, "plugins/zip/zip.wasm");
}

#[test]
fn header_container_and_byte_limits_precede_allocation() {
    let wire = codec::encode(&sample()).unwrap();
    for len in 0..wire.len() {
        assert!(codec::decode(&wire[..len]).is_err());
    }
    for (i, value) in [(0, 0), (6, 2), (7, 0xbf), (8, 7), (8, 1)] {
        let mut bad = wire.clone();
        bad[i] = value;
        assert!(codec::decode(&bad).is_err());
    }
    let mut bad = wire.clone();
    bad.push(0);
    assert!(codec::decode(&bad).is_err());
    let head = b"LRSB\0\0\x01\xa6\x00\x6bslew-bundle\x01\x01\x02\x65a.lrs\x03";
    for tail in [
        &b"\x5b\xff\xff\xff\xff\xff\xff\xff\xff"[..],
        b"\x5a\0\x80\0\x01",
        b"\x40\x04\x98\x21",
        b"\x40\x04\x80\x05\x98\x41",
        b"\x40\x04\x81\xa5\x04\x5a\x01\0\0\x01",
        b"\x40\x04\x80\x05\x81\xa5\x04\x5a\0\x80\0\x01",
    ] {
        let err = codec::decode(&[&head[..], tail].concat()).err().unwrap();
        assert!(err.0.contains("length limit"));
    }
    assert!(codec::decode(&vec![0; MAX_BUNDLE_BYTES + 1]).is_err());
    let mut many = project();
    many.plugin_sources = (0..=MAX_BUNDLED_WASM)
        .map(|n| source(&format!("p{n}")))
        .collect();
    assert!(export(&many, false).is_err());
}

#[test]
fn unsafe_names_hashes_hints_and_unreferenced_members_are_rejected() {
    for name in [
        "../a.wasm",
        "/abs.wasm",
        "sub/a.wasm",
        r"x\a.wasm",
        "a..b.wasm",
        ".a.wasm",
        "bad\0.wasm",
        "a\n.wasm",
        "a:b.wasm",
        "prn.wasm",
        "tool.lrs",
    ] {
        rejected(sample(), |b| b.wasm_modules[0].filename = name.into());
    }
    for name in [
        "CON.lrs",
        "com1.test.lrs",
        "LPT².lrs",
        "con .lrs",
        "../a.lrs",
        "x.wasm",
        ".lrs",
    ] {
        rejected(sample(), |b| b.project_name = name.into());
    }
    assert!(validate::filename(&format!("{}.lrs", "a".repeat(125)), "lrs").is_err());
    for id in ["..", "con", ".a", "com1.something", "a..b", "end."] {
        let dir = validate::plugin_directory(id);
        validate::filename(&format!("{dir}.wasm"), "wasm").unwrap();
    }
    rejected(sample(), |b| b.version += 1);
    rejected(sample(), |b| b.format.clear());
    rejected(sample(), |b| b.project_bytes.clear());
    rejected(sample(), |b| b.wasm_modules[0].bytes.push(0));
    rejected(sample(), |b| b.wasm_modules[0].version.push('2'));
    rejected(sample(), |b| b.wasm_modules.clear());
    rejected(sample(), |b| {
        b.wasm_modules.append(&mut sample().wasm_modules)
    });
    for fallback in [false, true] {
        rejected(sample(), |b| {
            let mut p = parse_native(&b.project_bytes).unwrap();
            let s = &mut p.plugin_sources[0];
            if fallback {
                s.fallback = "/private/path".into();
            } else {
                s.path = r"C:\host\alu.wasm".into();
            }
            b.project_bytes = serialize_native(&p).unwrap();
        });
    }
    let mut b = sample();
    b.wasm_modules[0].bytes.clear();
    b.wasm_modules[0].sha256 = sha256(&[]);
    assert!(
        inspect_bundle(&codec::encode(&b).unwrap(), validate)
            .unwrap_err()
            .0
            .contains("Invalid module")
    );
}

fn with_library(dir: &Temp) -> Project {
    let mut p = project();
    p.plugin_sources.push(source("alu"));
    let path = dir.0.join("Math.lrs");
    fs::write(&path, serialize_native(&project()).unwrap()).unwrap();
    p.circuit_libraries
        .push(inspect_circuit_library(&path).unwrap().source);
    p
}

#[test]
fn optional_sources_require_exact_locks_and_portable_metadata() {
    let dir = Temp::new();
    let p = with_library(&dir);
    let bundle = || codec::decode(&export(&p, true).unwrap().0).unwrap();
    rejected(bundle(), |b| b.circuit_libraries[0].bytes.push(0));
    rejected(bundle(), |b| {
        b.circuit_libraries[0].filename = "../Math.lrs".into()
    });
    rejected(bundle(), |b| b.circuit_libraries[0].id.clear());
    rejected(bundle(), |b| {
        b.circuit_libraries.append(&mut bundle().circuit_libraries)
    });
    rejected(bundle(), |b| {
        let mut p = parse_native(&b.project_bytes).unwrap();
        p.circuit_libraries[0].content_sha256 = sha256(b"other");
        b.project_bytes = serialize_native(&p).unwrap();
    });
    let path = dir.0.join("Math.lrs");
    let mut changed = project();
    changed.plugin_sources.push(source("unsafe"));
    fs::write(&path, serialize_native(&changed).unwrap()).unwrap();
    let mut relocked = p.clone();
    relocked.circuit_libraries[0] = inspect_circuit_library(&path).unwrap().source;
    assert!(export(&relocked, true).is_err());
    for offline in [false, true] {
        if offline {
            fs::remove_file(&path).unwrap();
        }
        assert!(
            export(&p, true)
                .unwrap_err()
                .0
                .contains("include_library_sources = false")
        );
        let (wire, summary) = export(&p, false).unwrap();
        assert!(summary.circuit_libraries.is_empty());
        let saved = parse_native(&codec::decode(&wire).unwrap().project_bytes).unwrap();
        assert!(saved.circuit_libraries[0].fallback.is_empty());
        assert_eq!(saved.circuit_libraries[0].path, "libraries/Math.lrs");
    }
}
