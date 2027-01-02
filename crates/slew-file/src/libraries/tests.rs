use super::*;
use crate::serialize_native;
use slew_core::{CircuitVisibility, Component, Kind, Point};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("slew-store-{}", getrandom::u64().unwrap()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn library(id: u128) -> Vec<u8> {
    let mut p = Project::default();
    p.main_circuit_mut().circuit.agent_ids.circuit = Some(id);
    let pin = p
        .main_circuit_mut()
        .circuit
        .add_component(Component::new(Kind::Pin, Point::ZERO));
    p.main_circuit_mut()
        .circuit
        .agent_ids
        .items
        .insert(pin, 300);
    let helper = p.add("private".into()).unwrap();
    let d = p.circuit_mut(helper).unwrap();
    d.circuit.agent_ids.circuit = Some(100);
    d.visibility = CircuitVisibility::Private;
    p.plugin_sources.push(PluginSource {
        plugin: "alu".into(),
        version: "1".into(),
        path: "tool.wasm".into(),
        fallback: String::new(),
    });
    serialize_native(&p).unwrap()
}

#[test]
fn library_inspection_requires_a_native_project_path() {
    let tmp = Temp::new();
    let path = tmp.0.join("logic.circ");
    fs::write(&path, library(1)).unwrap();
    assert!(
        inspect_circuit_library(&path)
            .unwrap_err()
            .to_string()
            .contains(".lrs")
    );
}

#[test]
fn circuit_precedence_offline_and_relative_module_base() {
    let tmp = Temp::new();
    let dirs = ["local", "user", "extra", "bundle", "offline"].map(|name| tmp.0.join(name));
    let paths = LibrarySearchPaths {
        project_dir: Some(dirs[0].clone()),
        user_dir: Some(dirs[1].clone()),
        extra_dirs: vec![dirs[2].clone()],
        bundled_dirs: vec![dirs[3].clone()],
        legacy_fallback_dir: None,
    };
    let files = dirs.each_ref().map(|dir| dir.join("Logic Kit.lrs"));
    let mut files = files;
    files[1] = dirs[1].join("logic-kit.lrs");
    for (i, path) in files.iter().enumerate() {
        fs::create_dir(path.parent().unwrap()).unwrap();
        fs::write(path, library(i as u128)).unwrap();
    }
    let lib = inspect_circuit_library(&files[4]).unwrap();
    assert_eq!(lib.source.id, "logic-kit");
    assert_eq!(lib.circuits.len(), 1);
    assert_eq!(lib.circuits[0].ports.len(), 1);
    assert_eq!(lib.circuits[0].agent_id, AgentIdKind::Circuit.encode(4));
    assert_eq!(
        lib.source.content_sha256,
        sha256(&fs::read(&files[4]).unwrap())
    );
    let origins = [
        Origin::Project,
        Origin::UserStore,
        Origin::ConfiguredDirectory,
        Origin::Bundled,
        Origin::SavedFallback,
    ];
    let discoveries = discover_library_files(&paths);
    assert_eq!(discoveries.len(), 4);
    for (i, file) in discoveries.iter().enumerate() {
        assert_eq!(file.path, files[i]);
        assert_eq!(file.authority.origin, origins[i]);
        assert_eq!(file.authority.root, dirs[i]);
    }
    use LibraryTier::*;
    for (i, tier) in [Project, Global, Global, Bundled, Fallback]
        .into_iter()
        .enumerate()
    {
        let resolved = resolve_circuit_library(&lib.source, &paths).unwrap();
        assert_eq!(resolved.tier, tier);
        assert_eq!(resolved.authority.origin, origins[i]);
        assert_eq!(resolved.authority.root, dirs[i]);
        assert_eq!(resolved.path, files[i]);
        assert_eq!(
            resolved.project.main_circuit().circuit.agent_ids.circuit,
            Some(i as u128)
        );
        assert_eq!(
            Path::new(&resolved.project.plugin_sources[0].path),
            dirs[i].join("tool.wasm")
        );
        fs::remove_file(&files[i]).unwrap();
    }
    assert_eq!(
        resolve_circuit_library(&lib.source, &paths).unwrap_err(),
        Offline
    );
}

#[test]
fn discovery_limits_depth_count_and_links() {
    let tmp = Temp::new();
    let root = tmp.0.join("store");
    fs::create_dir_all(root.join("a/b/c")).unwrap();
    for name in ["a/b/yes.WASM", "a/b/c/no.lrs", "yes.lrs", "no.circ"] {
        fs::write(root.join(name), []).unwrap();
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&tmp.0, root.join("escape")).unwrap();
        std::os::unix::fs::symlink(root.join("yes.lrs"), root.join("link.lrs")).unwrap();
    }
    let paths = LibrarySearchPaths {
        user_dir: Some(root.clone()),
        extra_dirs: vec![root.join("absent"), root.join("no.circ")],
        ..Default::default()
    };
    let discovery = discover(&paths);
    assert_eq!(discovery.files.len(), 2);
    assert_eq!(discovery.error.unwrap().0, root.join("no.circ"));
    #[cfg(unix)]
    {
        let link = tmp.0.join("store-link");
        std::os::unix::fs::symlink(&root, &link).unwrap();
        assert!(
            discover_library_files(&LibrarySearchPaths {
                user_dir: Some(link),
                ..Default::default()
            })
            .is_empty()
        );
    }
    let mut roots = vec![PathBuf::new(); MAX_ROOTS];
    roots.push(root.clone());
    assert!(
        discover_library_files(&LibrarySearchPaths {
            extra_dirs: roots,
            ..Default::default()
        })
        .is_empty()
    );
    for i in 0..MAX_LIBRARY_FILES {
        fs::write(root.join(format!("{i}.lrs")), []).unwrap();
    }
    assert_eq!(discover_library_files(&paths).len(), MAX_LIBRARY_FILES);
}

#[test]
fn module_publication_cleans_staging_and_refuses_late_conflicts() {
    let tmp = Temp::new();
    let root = &tmp.0;
    let path = root.join("test.wasm");
    let staged = || {
        fs::read_dir(root)
            .unwrap()
            .any(|f| extension(&f.unwrap().path(), "tmp"))
    };
    let install = |cancel: &dyn Fn() -> bool| {
        install_wasm_bytes(root, "test.wasm", b"verified", |_| false, cancel)
    };
    assert!(matches!(
        install(&staged),
        Err(InstallError::Store(StoreError::Cancelled))
    ));
    assert!(!path.exists() && !staged());
    let result = install(&|| {
        if staged() {
            fs::write(&path, b"competitor").unwrap();
        }
        false
    });
    assert!(matches!(result, Err(InstallError::Conflict(_))));
    assert_eq!(fs::read(&path).unwrap(), b"competitor");
    assert!(!staged());
}

#[test]
fn install_validates_before_publish_and_rebase_preserves_original() {
    let tmp = Temp::new();
    let path = tmp.0.join("logic.lrs");
    let user = tmp.0.join("global");
    let install = |force| install_library_file(&path, &user, force, |_| unreachable!());
    fs::write(&path, library(1)).unwrap();
    let first = install(false).unwrap();
    assert!(first.changed && !install(false).unwrap().changed);
    let mut project = Project::default();
    project
        .circuit_libraries
        .push(inspect_circuit_library(&path).unwrap().source);
    rebase_circuit_libraries(&mut project, &tmp.0, &user);
    let source = &project.circuit_libraries[0];
    assert_eq!(
        user.join(&source.path).canonicalize().unwrap(),
        path.canonicalize().unwrap()
    );
    assert_eq!(Path::new(&source.fallback), path);
    source.validate().unwrap();
    fs::write(&path, library(2)).unwrap();
    assert!(matches!(install(false), Err(InstallError::Conflict(_))));
    assert_eq!(fs::read(&first.path).unwrap(), library(1));
    assert!(install(true).unwrap().changed);
    fs::write(&path, b"invalid").unwrap();
    assert!(matches!(install(true), Err(InstallError::Invalid(_))));
    assert_eq!(fs::read(&first.path).unwrap(), library(2));
    assert!(user.join(".slew-store.lock").is_file());
    assert_eq!(fs::read_dir(user).unwrap().count(), 2);
}

#[cfg(unix)]
mod managed {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn setup() -> (Temp, LibrarySearchPaths, PathBuf) {
        let temp = Temp::new();
        let root = temp.0.canonicalize().unwrap().join("libraries");
        fs::create_dir(&root).unwrap();
        let paths = LibrarySearchPaths {
            user_dir: Some(root.clone()),
            ..Default::default()
        };
        (temp, paths, root)
    }

    #[test]
    fn store_batch_rechecks_authority_and_rolls_back_a_dropped_or_interrupted_publication() {
        let (_temp, paths, root) = setup();
        let store = paths.managed_store([]).unwrap();
        let a = root.join("a.lrs");
        let b = root.join("b.lrs");
        let c = root.join("c.lrs");
        fs::write(&a, library(1)).unwrap();
        fs::write(&b, library(2)).unwrap();
        let mut batch = StoreBatch::default();
        batch.writes.insert(a.clone(), library(3).into());
        batch.writes.insert(c.clone(), library(4).into());
        assert!(matches!(
            store.check_batch(&batch, |_| None),
            Err(InstallError::Conflict(_))
        ));
        for name in ["a.lrs", "b.lrs"] {
            batch
                .deletions
                .push(store.inspect(Path::new(name), |_| false).unwrap());
        }
        store.check_batch(&batch, |_| None).unwrap();
        assert!(!root.join(".slew-store.lock").exists());
        let publication = store
            .prepare_batch(&batch, |_| None)
            .unwrap()
            .publish(|| false)
            .unwrap();
        assert!(matches!(StoreWriter::acquire(&root), Err(StoreError::Busy)));
        assert_eq!(fs::read(&a).unwrap(), library(3));
        assert!(!b.exists() && c.exists());
        drop(publication);
        let interrupted = store
            .prepare_batch(&batch, |_| None)
            .unwrap()
            .publish(|| a.exists() && !b.exists());
        assert!(interrupted.is_err());
        assert_eq!(fs::read(&a).unwrap(), library(1));
        assert_eq!(fs::read(&b).unwrap(), library(2));
        assert!(!c.exists());
        store
            .prepare_batch(&batch, |_| None)
            .unwrap()
            .publish(|| false)
            .unwrap()
            .commit();
        assert_eq!(fs::read(&a).unwrap(), library(3));
        assert!(!b.exists());
        assert_eq!(fs::read(&c).unwrap(), library(4));
        assert_eq!(fs::read_dir(&root).unwrap().count(), 3);
    }

    #[test]
    fn only_validated_direct_children_can_be_removed() {
        let (_temp, paths, root) = setup();
        let store = paths.managed_store([]).unwrap();
        let wasm = b"\0asm\x01\0\0\0";
        for (name, bytes) in [("logic.lrs", library(11)), ("tool.WASM", wasm.to_vec())] {
            let path = root.join(name);
            fs::write(&path, &bytes).unwrap();
            let entry = store.inspect(Path::new(name), |b| b == wasm).unwrap();
            assert_eq!(entry.digest(), sha256(&bytes));
            assert_eq!(entry.path(), path);
            assert!(matches!(
                store.prepare(&entry).unwrap().commit(|| false),
                Err(StoreError::Cancelled)
            ));
            assert_eq!(fs::read(&path).unwrap(), bytes);
            store.prepare(&entry).unwrap().commit(|| true).unwrap();
            assert!(!path.exists());
        }
        assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    }

    #[test]
    fn reject_invalid_unreadable_nonregular_and_unbounded_entries() {
        let (_temp, paths, root) = setup();
        let store = paths.managed_store([]).unwrap();
        for name in ["logic.lrs", "other.xml", "sub/logic.lrs"] {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, library(20)).unwrap();
        }
        fs::create_dir(root.join("folder.lrs")).unwrap();
        let _socket = std::os::unix::net::UnixListener::bind(root.join("socket.lrs")).unwrap();
        fs::write(root.join("invalid.lrs"), b"bad").unwrap();
        fs::write(root.join("invalid.wasm"), b"\0asm\x01\0\0\0").unwrap();
        fs::File::create(root.join("huge.lrs"))
            .unwrap()
            .set_len(MAX_BYTES as u64 + 1)
            .unwrap();
        let unreadable = root.join("denied.lrs");
        fs::write(&unreadable, library(21)).unwrap();
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::File::open(&unreadable).is_err() {
            assert!(store.inspect(Path::new("denied.lrs"), |_| true).is_err());
        }
        for name in [
            "../libraries/logic.lrs",
            "./logic.lrs",
            "logic.lrs/",
            "sub/logic.lrs",
            "other.xml",
            "folder.lrs",
            "socket.lrs",
            "invalid.lrs",
            "invalid.wasm",
            "huge.lrs",
            "gone.lrs",
        ] {
            assert!(store.inspect(Path::new(name), |_| false).is_err(), "{name}");
        }
        assert!(store.inspect(&root.join("logic.lrs"), |_| true).is_err());
        assert!(!root.join(".slew-store.lock").exists());
    }

    #[test]
    fn reject_protected_roots_document_aliases_symlinks_and_hard_links() {
        let (temp, paths, root) = setup();
        let name = Path::new("logic.lrs");
        let path = root.join(name);
        fs::write(&path, library(19)).unwrap();
        let alias = temp.0.join("alias");
        symlink(&root, &alias).unwrap();
        for i in 0..4 {
            let mut p = paths.clone();
            match i {
                0 => p.extra_dirs.push(alias.clone()),
                1 => p.bundled_dirs.push(root.clone()),
                2 => p.project_dir = Some(root.clone()),
                _ => p.legacy_fallback_dir = Some(alias.clone()),
            }
            assert!(matches!(
                p.managed_store([]).unwrap().inspect(name, |_| true),
                Err(StoreError::Protected)
            ));
        }
        let link = root.join("link.lrs");
        symlink(&path, &link).unwrap();
        for protected in [path.clone(), link, alias.clone()] {
            assert!(matches!(
                paths
                    .managed_store([protected])
                    .unwrap()
                    .inspect(name, |_| true),
                Err(StoreError::Protected)
            ));
        }
        let mut swapped = paths.clone();
        let parent = temp.0.join("config");
        symlink(temp.0.canonicalize().unwrap(), &parent).unwrap();
        swapped.user_dir = Some(parent.join("libraries"));
        assert!(
            swapped
                .managed_store([])
                .unwrap()
                .inspect(name, |_| true)
                .is_err()
        );
        let store = paths.managed_store([]).unwrap();
        assert!(store.inspect(Path::new("link.lrs"), |_| true).is_err());
        let entry = store.inspect(name, |_| true).unwrap();
        fs::hard_link(&path, temp.0.join("outside.lrs")).unwrap();
        assert!(matches!(store.prepare(&entry), Err(StoreError::HardLinks)));
        assert!(matches!(
            store.inspect(name, |_| true),
            Err(StoreError::HardLinks)
        ));
        assert_eq!(fs::read(path).unwrap(), library(19));
    }

    #[test]
    fn swapped_root_after_lease_cannot_create_staging_outside_store() {
        let (temp, paths, root) = setup();
        let name = Path::new("logic.lrs");
        fs::write(root.join(name), library(1)).unwrap();
        let store = paths.managed_store([]).unwrap();
        let entry = store.inspect(name, |_| true).unwrap();
        let deletion = store.prepare(&entry).unwrap();
        let outside = temp.0.join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join(name), library(2)).unwrap();
        fs::rename(&root, temp.0.join("previous")).unwrap();
        symlink(&outside, &root).unwrap();
        assert!(matches!(
            deletion.commit(|| true),
            Err(StoreError::Protected)
        ));
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
        assert_eq!(fs::read(outside.join(name)).unwrap(), library(2));
        assert_eq!(
            fs::read(temp.0.join("previous").join(name)).unwrap(),
            library(1)
        );
    }

    #[test]
    fn detect_identical_replacement_hash_change_and_staging_collision() {
        let (_temp, paths, root) = setup();
        let store = paths.managed_store([]).unwrap();
        let name = Path::new("logic.lrs");
        let path = root.join(name);
        fs::write(&path, library(1)).unwrap();
        let inspect = || store.inspect(name, |_| true).unwrap();
        let entry = inspect();
        fs::rename(&path, root.join("previous")).unwrap();
        fs::write(&path, library(1)).unwrap();
        assert!(matches!(store.prepare(&entry), Err(StoreError::Changed)));
        let entry = inspect();
        let mtime = path.metadata().unwrap().modified().unwrap();
        let transaction = store.prepare(&entry).unwrap();
        fs::write(&path, library(2)).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(mtime)
            .unwrap();
        assert!(matches!(
            transaction.commit(|| true),
            Err(StoreError::Changed)
        ));
        for collide in [false, true] {
            let entry = inspect();
            let result = store.prepare(&entry).unwrap().with_staging_hook(|stage| {
                fs::write(stage, library(3)).unwrap();
                if collide {
                    fs::write(&path, library(4)).unwrap();
                }
            });
            if collide {
                let Err(StoreError::Retained(stage)) = result else {
                    panic!()
                };
                assert_eq!(fs::read(stage).unwrap(), library(3));
                assert_eq!(fs::read(&path).unwrap(), library(4));
            } else {
                assert!(matches!(result, Err(StoreError::Changed)));
                assert_eq!(fs::read(&path).unwrap(), library(3));
                fs::write(&path, library(2)).unwrap();
            }
        }
    }

    #[test]
    fn deletion_excludes_install_global_publish_and_another_delete_until_release() {
        use crate::bundle::*;
        let (temp, paths, root) = setup();
        let path = root.join("kit.lrs");
        fs::write(&path, library(1)).unwrap();
        let store = paths.managed_store([]).unwrap();
        let entry = store.inspect(Path::new("kit.lrs"), |_| true).unwrap();
        let lease = store.prepare(&entry).unwrap();
        let dest = temp.0.join("project");
        let mut project = parse_native(&library(2)).unwrap();
        project.plugin_sources.clear();
        let (wire, _) = export_bundle(
            &project,
            ExportBundleOptions {
                project_name: "test.lrs".into(),
                include_library_sources: false,
            },
            &paths,
            |_, _, _| unreachable!(),
        )
        .unwrap();
        let publish = || {
            import_bundle(
                &wire,
                ImportBundleOptions {
                    destination_dir: dest.clone(),
                    mode: BundleDependencyMode::Global {
                        user_library_dir: root.clone(),
                    },
                    ..Default::default()
                },
                |_, _| unreachable!(),
            )
        };
        std::thread::scope(|scope| {
            scope.spawn(|| {
                assert!(matches!(
                    install_library_file(&path, &root, false, |_| unreachable!()),
                    Err(InstallError::Store(StoreError::Busy))
                ))
            });
            scope.spawn(|| {
                assert!(matches!(
                    publish(),
                    Err(ImportError::Store(StoreError::Busy))
                ))
            });
            scope.spawn(|| assert!(matches!(store.prepare(&entry), Err(StoreError::Busy))));
        });
        assert!(!dest.exists());
        drop(lease);
        publish().unwrap();
        store.prepare(&entry).unwrap().commit(|| true).unwrap();
        assert!(dest.join("test.lrs").exists());
    }
}

#[cfg(unix)]
#[test]
fn portable_rebase_resolves_leading_parents_but_preserves_internal_symlinks() {
    let dir = Temp::new();
    let base = dir.0.join("project");
    let from = dir.0.join("lib");
    std::fs::create_dir_all(base.join("real/child")).unwrap();
    std::fs::create_dir(&from).unwrap();
    std::os::unix::fs::symlink(base.join("real/child"), from.join("link")).unwrap();
    let path = base.join("real/device.wasm");
    std::fs::write(&path, []).unwrap();
    let mut doc = Project::default();
    doc.plugin_sources.push(slew_core::plugin::PluginSource {
        plugin: "test.device".into(),
        version: "1".into(),
        path: "link/../device.wasm".into(),
        fallback: String::new(),
    });
    crate::rebase_portable_plugin_sources(&mut doc, &from, &base);
    assert_eq!(
        base.join(&doc.plugin_sources[0].path)
            .canonicalize()
            .unwrap(),
        path.canonicalize().unwrap()
    );
    assert!(doc.plugin_sources[0].fallback.is_empty());
    doc.plugin_sources[0].path = path.to_string_lossy().into_owned();
    crate::rebase_portable_plugin_sources(&mut doc, &from, &base);
    assert_eq!(doc.plugin_sources[0].fallback, path.to_string_lossy());
}
