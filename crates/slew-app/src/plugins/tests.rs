use super::*;
use crate::{
    storage::{SaveMode, Storage},
    tests::support::Temp,
};
use std::fs;

use crate::tests::support::plugins::fixture;

fn output(resolution: &Resolution, p: &Project) -> u32 {
    let mut sim = slew_sim::Simulator::default();
    sim.set_plugins(resolution.registry());
    sim.synchronize(&p.main_circuit().circuit);
    sim.settle().unwrap();
    sim.port_value(p.main_circuit().circuit.components[0].id, 0)
        .unwrap()
        .number()
        .unwrap()
}
#[test]
fn relative_path_wins_after_bundle_moves_and_absolute_fallback_works() {
    let temp = Temp::new();
    let (mut p, one) = fixture("test.paths", 1);
    let (_, zero) = fixture("test.paths", 0);
    fs::create_dir(temp.path("moved")).unwrap();
    fs::write(temp.path("moved/local.wasm"), one).unwrap();
    fs::write(temp.path("absolute.wasm"), zero).unwrap();
    p.plugin_sources[0].path = "local.wasm".into();
    p.plugin_sources[0].fallback = temp.path("absolute.wasm").to_string_lossy().into_owned();
    let resolved = Resolution::new(
        PluginLoader::default(),
        &p,
        temp.path("moved"),
        None,
        vec![],
    );
    assert!(!resolved.missing());
    assert_eq!(output(&resolved, &p), 1);
    let mut normalized = p.clone();
    absolutize(&mut normalized, &temp.path("moved"));
    assert_eq!(
        output(
            &Resolution::new(
                PluginLoader::default(),
                &normalized,
                temp.path("moved"),
                None,
                vec![]
            ),
            &p
        ),
        1
    );
    fs::remove_file(temp.path("moved/local.wasm")).unwrap();
    let resolved = Resolution::new(
        PluginLoader::default(),
        &p,
        temp.path("moved"),
        None,
        vec![],
    );
    assert!(!resolved.missing());
    assert_eq!(output(&resolved, &p), 0);
}
#[test]
fn explicit_invalid_location_does_not_reuse_old_module_or_fallback() {
    let temp = Temp::new();
    let (mut p, good) = fixture("test.paths", 1);
    let (_, wrong) = fixture("test.wrong", 1);
    fs::write(temp.path("valid.wasm"), good).unwrap();
    fs::write(temp.path("wrong.wasm"), wrong).unwrap();
    fs::write(temp.path("broken.wasm"), b"not wasm").unwrap();
    p.plugin_sources[0].fallback = temp.path("valid.wasm").to_string_lossy().into_owned();
    let mut resolution = Resolution::new(PluginLoader::default(), &p, temp.0.clone(), None, vec![]);
    assert!(!resolution.missing());
    for path in ["wrong.wasm", "broken.wasm", "absent.wasm"] {
        resolution.rows[0].location = path.into();
        resolution.check(0);
        assert!(resolution.missing());
        assert!(
            resolution
                .registry()
                .instantiate(
                    p.main_circuit().circuit.components[0]
                        .plugin
                        .as_ref()
                        .unwrap()
                )
                .is_err()
        );
        assert_eq!(resolution.sources(&p.plugin_sources), p.plugin_sources);
    }
    resolution.rows[0].location = "valid.wasm".into();
    resolution.check(0);
    assert!(!resolution.missing());
    assert_eq!(output(&resolution, &p), 1);
    assert_eq!(
        resolution.sources(&p.plugin_sources)[0].path,
        temp.path("valid.wasm").to_string_lossy()
    );
    for mismatch in ["version", "definition"] {
        let mut changed = p.clone();
        if mismatch == "version" {
            changed.plugin_sources[0].version = "2.0".into();
            changed.main_circuit_mut().circuit.components[0]
                .plugin
                .as_mut()
                .unwrap()
                .version = "2.0".into();
        } else {
            changed.main_circuit_mut().circuit.components[0]
                .plugin
                .as_mut()
                .unwrap()
                .tool
                .bounds[1][0] = 30;
        }
        assert!(
            Resolution::new(
                PluginLoader::default(),
                &changed,
                temp.0.clone(),
                None,
                vec![]
            )
            .missing()
        );
    }
}
#[test]
fn save_as_and_library_import_preserve_dependency_bases_without_dirtying_open() {
    let temp = Temp::new();
    let (mut p, bytes) = fixture("test.paths", 1);
    fs::create_dir(temp.path("library")).unwrap();
    fs::create_dir(temp.path("saved")).unwrap();
    fs::write(temp.path("library/lib.wasm"), bytes).unwrap();
    p.plugin_sources[0].path = "lib.wasm".into();
    let original = temp.path("library/source.circ");
    fs::write(&original, slew_file::serialize(&p).unwrap()).unwrap();
    let mut storage = Storage::new();
    let (loaded, warnings) = storage.load(&original).unwrap();
    assert!(warnings.is_empty());
    assert!(!storage.dirty(&loaded));
    assert!(Path::new(&loaded.plugin_sources[0].path).is_absolute());
    let destination = temp.path("saved/new.circ");
    storage
        .save(
            &loaded,
            &destination,
            SaveMode::Selected(slew_file::ProjectFormat::Circ, None),
            false,
        )
        .unwrap();
    let disk = slew_file::parse(&fs::read_to_string(&destination).unwrap())
        .unwrap()
        .document;
    assert_eq!(disk.plugin_sources[0].path, "../library/lib.wasm");
    assert!(!storage.dirty(&loaded));
    assert_eq!(
        output(
            &Resolution::new(
                PluginLoader::default(),
                &disk,
                temp.path("saved"),
                None,
                vec![]
            ),
            &disk
        ),
        1
    );
    let import = crate::library_import::load(&original, &Project::default()).unwrap();
    assert!(Path::new(&import.project.plugin_sources[0].path).is_absolute());
    assert!(
        !Resolution::new(
            PluginLoader::default(),
            &import.project,
            temp.path("saved"),
            None,
            vec![]
        )
        .missing()
    );
}

#[test]
fn host_directory_is_last_single_basename_and_checks_the_module() {
    let temp = Temp::new();
    let (mut project, good) = fixture("test.paths", 1);
    let (_, wrong) = fixture("test.wrong", 1);
    let (_, zero) = fixture("test.paths", 0);
    let dir = temp.path("plugins");
    fs::create_dir_all(dir.join("nested")).unwrap();
    fs::write(dir.join("nested/mod.wasm"), &good).unwrap();
    let path = temp.path("mod.wasm");
    let fallback = temp.path("other.wasm");
    project.plugin_sources[0].path = "mod.wasm".into();
    project.plugin_sources[0].fallback = fallback.to_str().unwrap().into();
    let resolve = |p: &Project| {
        Resolution::new(
            PluginLoader::default(),
            p,
            temp.0.clone(),
            Some(&dir),
            vec![],
        )
    };
    assert!(resolve(&project).missing());
    let candidate = dir.join("mod.wasm");
    fs::write(&candidate, wrong).unwrap();
    let bad = resolve(&project);
    let error = bad.rows[0].error.as_ref().unwrap();
    assert!(error.contains(candidate.to_str().unwrap()) && error.contains("identity"));
    assert_eq!(bad.sources(&project.plugin_sources), project.plugin_sources);

    fs::write(&candidate, &good).unwrap();
    let mut resolved = resolve(&project);
    assert!(resolved.rows[0].from_directory);
    assert_eq!(output(&resolved, &project), 1);
    resolved.rows[0].location = "bad.wasm".into();
    resolved.check(0);
    assert!(resolved.missing() && !resolved.rows[0].from_directory);
    fs::write(&fallback, &zero).unwrap();
    let resolved = resolve(&project);
    assert!(!resolved.rows[0].from_directory);
    assert_eq!(
        resolved.rows[0].found,
        Some(fallback.canonicalize().unwrap())
    );
    fs::write(&path, &good).unwrap();
    assert_eq!(
        resolve(&project).rows[0].found,
        Some(path.canonicalize().unwrap())
    );
    fs::remove_file(fallback).unwrap();
    project.plugin_sources[0].path.clear();
    project.plugin_sources[0].fallback = "absent/mod.wasm".into();
    assert!(resolve(&project).rows[0].from_directory);
    project.plugin_sources[0].path = "unusable-name".into();
    assert!(resolve(&project).rows[0].from_directory);
    project.plugin_sources[0].path.clear();
    project.plugin_sources[0].fallback.clear();
    assert!(resolve(&project).missing());
    project.plugin_sources[0].fallback = "missing/not-a-module.txt".into();
    fs::write(dir.join("not-a-module.txt"), good).unwrap();
    assert!(resolve(&project).missing());
}

#[test]
fn inaccessible_directory_candidate_does_not_block_other_sources() {
    let temp = Temp::new();
    let (mut project, wasm) = fixture("test.a", 1);
    let (other, _) = fixture("test.b", 0);
    project.plugin_sources[0].path = "working.wasm".into();
    project.plugin_sources.extend(other.plugin_sources);
    fs::write(temp.path("working.wasm"), wasm).unwrap();
    let regular_file = temp.path("not-a-directory");
    fs::write(&regular_file, []).unwrap();
    for dir in [temp.path("missing-directory"), regular_file] {
        let resolution = Resolution::new(
            PluginLoader::default(),
            &project,
            temp.0.clone(),
            Some(&dir),
            vec![],
        );
        assert!(resolution.rows[0].loaded.is_some());
        assert!(resolution.rows[1].loaded.is_none());
        assert!(
            resolution.rows[1]
                .error
                .as_ref()
                .unwrap()
                .contains(dir.to_str().unwrap())
        );
    }
}

#[cfg(unix)]
#[test]
fn unreadable_same_name_module_reports_its_path() {
    use std::os::unix::fs::PermissionsExt;
    let temp = Temp::new();
    let (project, wasm) = fixture("test.permissions", 1);
    let dir = temp.path("modules");
    fs::create_dir(&dir).unwrap();
    let candidate = dir.join("missing.wasm");
    fs::write(&candidate, wasm).unwrap();
    fs::set_permissions(&candidate, fs::Permissions::from_mode(0o000)).unwrap();
    // Privileged test runners can still read files with mode 000.
    if fs::File::open(&candidate).is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied) {
        let result = Resolution::new(
            PluginLoader::default(),
            &project,
            temp.0.clone(),
            Some(&dir),
            vec![],
        );
        assert!(result.missing());
        assert!(
            result.rows[0]
                .error
                .as_ref()
                .unwrap()
                .contains(candidate.to_str().unwrap())
        );
        assert_eq!(
            result.sources(&project.plugin_sources),
            project.plugin_sources
        );
    }
}

#[test]
fn parallel_rows_preserve_order_priority_locale_and_per_identity_checks() {
    use slew_editor::Language;
    let dir = Temp::new();
    let (mut project, one) = fixture("test.z", 1);
    let (_, zero) = fixture("test.z", 0);
    fs::write(dir.path("local.wasm"), one).unwrap();
    fs::write(dir.path("wrong.wasm"), zero).unwrap();
    let local = dir.path("local.wasm");
    let wrong = dir.path("wrong.wasm");
    project.plugin_sources[0].path = wrong.display().to_string();
    project.plugin_sources[0].fallback = "local.wasm".into();
    for id in ["test.c", "test.b", "test.a"] {
        let mut source = project.plugin_sources[0].clone();
        source.plugin = id.into();
        if id == "test.b" {
            source.path.clear();
            source.fallback.clear();
        }
        project.plugin_sources.push(source);
    }
    for language in Language::ALL {
        let resolved = with_language(language, || {
            Resolution::new(
                PluginLoader::default(),
                &project,
                dir.0.clone(),
                None,
                vec![],
            )
        });
        assert_eq!(
            resolved
                .rows
                .iter()
                .map(|r| r.source.plugin.as_str())
                .collect::<Vec<_>>(),
            ["test.a", "test.b", "test.c", "test.z"]
        );
        let identity = language.translate("Plugin identity or version does not match the circuit.");
        let message = format!(
            "{}: {identity}\n{}: {identity}",
            local.display(),
            wrong.display()
        );
        for i in [0, 2] {
            assert_eq!(resolved.rows[i].error.as_deref(), Some(message.as_str()));
            assert!(resolved.rows[i].loaded.is_none());
        }
        assert_eq!(
            resolved.rows[1].error.as_deref(),
            Some(language.translate("No plugin path is recorded."))
        );
        assert_eq!(resolved.rows[3].found, Some(local.canonicalize().unwrap()));
        assert_eq!(output(&resolved, &project), 1);
    }
}

#[test]
fn separate_paths_overlap_and_a_shared_fallback_is_probed_once_per_pass() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let temp = Temp::new();
    let (mut project, wasm) = fixture("test.a", 1);
    let (other, _) = fixture("test.b", 0);
    project.plugin_sources.extend(other.plugin_sources);
    let mut resolution = Resolution::new(
        PluginLoader::default(),
        &project,
        temp.0.clone(),
        None,
        vec![],
    );
    for row in &mut resolution.rows {
        row.source.path = format!("{}.wasm", row.source.plugin);
        row.source.fallback = "shared.wasm".into();
    }
    let fallbacks = AtomicUsize::new(0);
    for pass in 1..=2 {
        let started = AtomicUsize::new(0);
        resolve_rows(
            &mut resolution.rows,
            &temp.0,
            &LibrarySearchPaths {
                project_dir: Some(temp.0.clone()),
                ..Default::default()
            },
            &Cancellation::default(),
            |path| {
                if path == temp.path("shared.wasm") {
                    fallbacks.fetch_add(1, Ordering::SeqCst);
                    Plugin::load(&wasm).map(|plugin| (plugin, slew_file::libraries::sha256(&wasm)))
                } else {
                    started.fetch_add(1, Ordering::SeqCst);
                    crate::background::support::wait_until(|| started.load(Ordering::SeqCst) == 2);
                    Err("missing".into())
                }
            },
        );
        assert_eq!(fallbacks.load(Ordering::SeqCst), pass);
        assert!(resolution.rows[0].loaded.is_some());
        assert!(resolution.rows[1].loaded.is_none());
    }
}

#[test]
fn native_store_validates_abi_and_resolves_by_identity_in_tier_order() {
    use crate::install_library_file;
    use slew_plugin::store::{ResolutionError, inspect_wasm_library, resolve_wasm_source};
    let temp = Temp::new();
    let (mut p, wasm) = fixture("test.store", 1);
    let (_, other) = fixture("test.unrelated", 0);
    let paths = LibrarySearchPaths {
        project_dir: Some(temp.path("project")),
        user_dir: Some(temp.path("user")),
        extra_dirs: vec![temp.path("extra")],
        bundled_dirs: vec![temp.path("package/plugins")],
        legacy_fallback_dir: Some(temp.path("old")),
    };
    let files = [
        "project/module.wasm",
        "user/renamed.wasm",
        "extra/sub/extra.wasm",
        "package/plugins/tool/tool.wasm",
        "absolute.wasm",
        "old/module.wasm",
    ]
    .map(|p| temp.path(p));
    for path in &files {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, &wasm).unwrap();
    }
    let user = paths.user_dir.as_ref().unwrap();
    let input = temp.path("renamed.wasm");
    fs::write(&input, &wasm).unwrap();
    assert!(!install_library_file(&input, user, false).unwrap().changed);
    fs::write(&input, &other).unwrap();
    assert!(matches!(
        install_library_file(&input, user, false),
        Err(slew_file::libraries::InstallError::Conflict(_))
    ));
    fs::write(&input, b"\0asm\x01\0\0\0").unwrap();
    assert!(install_library_file(&input, user, true).is_err());
    let (manifest, sha, _) = inspect_wasm_library(&files[1]).unwrap();
    assert_eq!(manifest.id, "test.store");
    assert_eq!(sha, slew_file::libraries::sha256(&wasm));
    p.plugin_sources[0].path = "module.wasm".into();
    p.plugin_sources[0].fallback = files[4].to_string_lossy().into_owned();
    let source = &p.plugin_sources[0];
    // Storage normalizes the primary path in memory. No second hint should
    // cause a same-ID global module to override that project file.
    let mut normalized = p.clone();
    normalized.plugin_sources[0].fallback.clear();
    absolutize(&mut normalized, paths.project_dir.as_ref().unwrap());
    let found = resolve_wasm_source(&normalized.plugin_sources[0], &paths).unwrap();
    assert_eq!(found.tier, LibraryTier::Project);
    assert_eq!(found.path, files[0].canonicalize().unwrap());
    fs::write(user.join("a.wasm"), other).unwrap();
    use LibraryTier::*;
    for (i, tier) in [Project, Global, Global, Bundled, Fallback, LegacyDirectory]
        .into_iter()
        .enumerate()
    {
        let hit = resolve_wasm_source(source, &paths).unwrap();
        assert_eq!((hit.path, hit.tier), (files[i].clone(), tier));
        let res = Resolution::prepare(
            PluginLoader::default(),
            &p,
            paths.project_dir.clone().unwrap(),
            paths.clone(),
            vec![],
            &Cancellation::default(),
        );
        assert_eq!(res.rows[0].found, Some(files[i].canonicalize().unwrap()));
        use slew_file::libraries::Origin;
        assert_eq!(
            res.rows[0].authority.as_ref().unwrap().origin,
            [
                Origin::Project,
                Origin::UserStore,
                Origin::ConfiguredDirectory,
                Origin::Bundled,
                Origin::SavedFallback,
                Origin::LegacyFallback
            ][i]
        );
        assert_eq!(res.rows[0].digest.as_deref(), Some(sha.as_str()));
        assert_eq!(output(&res, &p), 1);
        fs::remove_file(&files[i]).unwrap();
    }
    assert!(matches!(
        resolve_wasm_source(source, &paths),
        Err(ResolutionError::Missing(_))
    ));
    fs::write(&files[1], &wasm).unwrap();
    let mut wrong = source.clone();
    wrong.version = "99".into();
    assert!(matches!(
        resolve_wasm_source(&wrong, &paths),
        Err(ResolutionError::Mismatch(_))
    ));
    p.main_circuit_mut().circuit.components[0]
        .plugin
        .as_mut()
        .unwrap()
        .tool
        .name = "untrusted".into();
    let res = Resolution::prepare(
        PluginLoader::default(),
        &p,
        paths.project_dir.clone().unwrap(),
        paths,
        vec![],
        &Cancellation::default(),
    );
    assert!(res.missing());
    assert!(res.rows[0].error.as_ref().unwrap().contains("definition"));
}
