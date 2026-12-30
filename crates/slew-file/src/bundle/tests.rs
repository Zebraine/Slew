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

#[test]
fn dependencies_are_preflighted_and_reused_or_overwritten_in_both_modes() {
    use ImportStatus::*;
    let dir = Temp::new();
    let (wire, summary) = export(&with_library(&dir), true).unwrap();
    assert_eq!(summary, inspect_bundle(&wire, validate).unwrap());
    for global in [false, true] {
        let base = dir.0.join(if global { "global" } else { "local" });
        let (mode, wasm, library) = if global {
            let store = dir.0.join("store");
            (
                BundleDependencyMode::Global {
                    user_library_dir: store.clone(),
                },
                store.join("alu.wasm"),
                store.join("Math.lrs"),
            )
        } else {
            (
                BundleDependencyMode::Local,
                base.join("plugins/alu/alu.wasm"),
                base.join("libraries/Math.lrs"),
            )
        };
        let mut options = ImportBundleOptions {
            destination_dir: base.clone(),
            mode,
            ..Default::default()
        };
        fs::create_dir_all(library.parent().unwrap()).unwrap();
        fs::write(&library, b"other").unwrap();
        let err = import_bundle(&wire, options.clone(), validate).unwrap_err();
        assert!(err.to_string().contains("SHA-256 conflict"));
        assert_eq!(fs::read(&library).unwrap(), b"other");
        assert!(!wasm.exists() && !base.join("Board.lrs").exists());
        assert!(!base.join("plugins").exists());
        if global {
            assert!(!base.exists());
        }
        fs::remove_file(&library).unwrap();
        let first = import_bundle(&wire, options.clone(), validate).unwrap();
        assert_eq!(first.wasm_modules[0].status, Written);
        assert_eq!(first.wasm_modules[0].path, wasm);
        assert_eq!(first.circuit_libraries[0].status, Written);
        assert_eq!(first.circuit_libraries[0].path, library);
        let disk = fs::read(&first.project_path).unwrap();
        assert_eq!(first.project_sha256, sha256(&disk));
        assert_eq!(first.project_sha256 == summary.project_sha256, !global);
        let p = parse_native(&disk).unwrap();
        assert!(p.plugin_sources[0].fallback.is_empty());
        assert!(p.circuit_libraries[0].fallback.is_empty());
        assert!(
            import_bundle(&wire, options.clone(), validate)
                .unwrap_err()
                .to_string()
                .contains("already exists")
        );
        options.project_name_override = Some("Copy.lrs".into());
        let second = import_bundle(&wire, options.clone(), validate).unwrap();
        assert_eq!(second.project_path, base.join("Copy.lrs"));
        assert_eq!(second.wasm_modules[0].status, Reused);
        assert_eq!(second.circuit_libraries[0].status, Reused);
        fs::write(&wasm, b"bad").unwrap();
        fs::write(&second.project_path, b"old").unwrap();
        assert!(
            import_bundle(&wire, options.clone(), validate)
                .unwrap_err()
                .to_string()
                .contains("SHA-256 conflict")
        );
        assert_eq!(fs::read(&wasm).unwrap(), b"bad");
        options.force = true;
        let third = import_bundle(&wire, options, validate).unwrap();
        assert_eq!(third.wasm_modules[0].status, Overwritten);
        assert_eq!(third.circuit_libraries[0].status, Reused);
        assert_eq!(fs::read(&wasm).unwrap(), b"alu");
        assert_eq!(fs::read(&third.project_path).unwrap(), disk);
    }
}

#[test]
fn invalid_content_override_and_colliding_roots_leave_no_files() {
    let dir = Temp::new();
    let (wire, _) = export(&with_library(&dir), true).unwrap();
    let root = dir.0.join("empty");
    let mut options = ImportBundleOptions {
        destination_dir: root.clone(),
        force: true,
        ..Default::default()
    };
    assert!(import_bundle(&wire, options.clone(), |_, _| Err("Bad ABI".into())).is_err());
    assert!(import_bundle(&wire[..wire.len() - 1], options.clone(), validate).is_err());
    options.project_name_override = Some("../escape.lrs".into());
    assert!(import_bundle(&wire, options.clone(), validate).is_err());
    options.project_name_override = Some("mAtH.lrs".into());
    options.mode = BundleDependencyMode::Global {
        user_library_dir: root.clone(),
    };
    assert!(import_bundle(&wire, options.clone(), validate).is_err());
    options.mode = BundleDependencyMode::Global {
        user_library_dir: root.join("mAtH.lrs"),
    };
    assert!(import_bundle(&wire, options, validate).is_err());
    assert!(!root.exists());
}

#[cfg(unix)]
#[test]
fn symlink_ancestors_directories_and_members_are_never_followed_even_with_force() {
    use std::os::unix::fs::symlink;
    let dir = Temp::new();
    let (wire, _) = export(&with_library(&dir), true).unwrap();
    let outside = dir.0.join("outside");
    fs::create_dir(&outside).unwrap();
    let dest = dir.0.join("dest");
    let options = ImportBundleOptions {
        destination_dir: dest.clone(),
        force: true,
        ..Default::default()
    };
    let link = dir.0.join("link");
    symlink(&outside, &link).unwrap();
    for test in [
        ImportBundleOptions {
            destination_dir: link.join("sub"),
            ..options.clone()
        },
        ImportBundleOptions {
            mode: BundleDependencyMode::Global {
                user_library_dir: link,
            },
            ..options.clone()
        },
    ] {
        assert!(
            import_bundle(&wire, test, validate)
                .unwrap_err()
                .to_string()
                .contains("symbolic link")
        );
    }
    assert!(!dest.exists());
    for path in [
        "plugins",
        "libraries",
        "Board.lrs",
        "plugins/alu/alu.wasm",
        "libraries/Math.lrs",
    ] {
        let target = dest.join(path);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        symlink(&outside, &target).unwrap();
        assert!(
            import_bundle(&wire, options.clone(), validate)
                .unwrap_err()
                .to_string()
                .contains("symbolic link")
        );
        assert!(target.is_symlink());
        fs::remove_file(target).unwrap();
    }
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
}

#[test]
fn late_publish_and_stage_failures_restore_old_files_and_remove_created_directories() {
    for stage_failure in [false, true] {
        let dir = Temp::new();
        let original = dir.0.join("original");
        fs::write(&original, b"original").unwrap();
        let nested = dir.0.join("new/dir/dep");
        let last = dir.0.join("project");
        let mut plan = publish::Plan::default();
        plan.add(original.clone(), b"replacement", true, true)
            .unwrap();
        plan.add(nested, b"new", true, false).unwrap();
        plan.add(last.clone(), b"project", false, false).unwrap();
        // A competitor arrives after preflight. In the second case the last
        // no-clobber publish fails after both dependencies were published.
        if stage_failure {
            fs::write(dir.0.join("new"), b"competitor").unwrap();
        } else {
            fs::write(&last, b"competitor").unwrap();
        }
        assert!(plan.publish().is_err());
        assert_eq!(fs::read(&original).unwrap(), b"original");
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
        if !stage_failure {
            assert_eq!(fs::read(&last).unwrap(), b"competitor");
            assert!(!dir.0.join("new").exists());
        }
    }
}

#[test]
fn bundle_writer_requires_explicit_replacement_and_removes_siblings() {
    let dir = Temp::new();
    let path = dir.0.join("example.lrsb");
    let bytes = codec::encode(&sample()).unwrap();
    write_bundle_file(&path, &bytes, false).unwrap();
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert!(write_bundle_file(&path, &bytes, false).is_err());
    fs::write(&path, b"old").unwrap();
    write_bundle_file(&path, &bytes, true).unwrap();
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
}
