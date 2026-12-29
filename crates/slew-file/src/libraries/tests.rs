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
    assert_eq!(fs::read_dir(user).unwrap().count(), 1);
}
