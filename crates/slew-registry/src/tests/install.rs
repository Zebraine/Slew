use super::support::*;
use crate::*;
use serde_json::json;
use slew_file::libraries::{InstallError, StoreError, StoreWriter};
use slew_plugin_fixtures::{ModuleDir, keyboard};
use std::{
    fs,
    sync::atomic::{AtomicBool, Ordering},
};

#[test]
fn loopback_pull_installs_only_verified_bytes_and_reuses_the_same_file() {
    let server = Server::new(|path| match path {
        "/index" => response("", &document(entry(keyboard()))),
        "/assets/input.wasm" => redirect("/other.wasm"),
        "/other.wasm" => response(
            "Content-Disposition: attachment; filename=evil.wasm\r\n",
            keyboard(),
        ),
        _ => unreachable!(),
    });
    let dir = ModuleDir::create();
    let store = dir.path("config/slew/libraries");
    let transport = local();
    let pull = || {
        pull_from_repository(
            &server.url("/index"),
            "org.slew.input",
            "1.0.0",
            &store,
            &transport,
            &AtomicBool::default(),
            |_| {},
        )
    };
    let hit = pull().unwrap();
    assert!(hit.changed);
    assert_eq!(hit.path, store.join("input.wasm"));
    assert_eq!(fs::read(hit.path).unwrap(), keyboard());
    assert!(!pull().unwrap().changed);
    assert!(!store.join("evil.wasm").exists());
    let _writer = StoreWriter::acquire(&store).unwrap();
    assert!(matches!(
        pull(),
        Err(Error::Install(InstallError::Store(StoreError::Busy)))
    ));
}

#[test]
fn file_install_refuses_filename_and_identity_conflicts_under_the_lock() {
    let dir = ModuleDir::create();
    let url = repo(&dir, entry(keyboard()));
    dir.write("repo/assets/input.wasm", keyboard());
    let store = dir.path("libraries");
    let path = dir.write("libraries/input.wasm", b"old");
    let pull = || {
        pull_from_repository(
            &url,
            "org.slew.input",
            "1.0.0",
            &store,
            &local(),
            &AtomicBool::default(),
            |_| {},
        )
    };
    assert!(matches!(
        pull(),
        Err(Error::Install(InstallError::Conflict(_)))
    ));
    assert_eq!(fs::read(&path).unwrap(), b"old");
    fs::remove_file(&path).unwrap();
    let mut other = keyboard().to_vec();
    other.extend_from_slice(&[0, 2, 1, b'x']); // custom section, same Describe identity
    let old = dir.write("libraries/subdir/old.wasm", &other);
    assert!(matches!(pull(), Err(Error::Install(InstallError::Conflict(p))) if p == old));
    assert_eq!(fs::read(&old).unwrap(), other);
    fs::remove_file(old).unwrap();
    assert!(pull().unwrap().changed);
    assert_eq!(fs::read(path).unwrap(), keyboard());
}

#[test]
fn checks_eligibility_before_opening_an_asset_or_creating_a_store() {
    let dir = ModuleDir::create();
    let store = dir.path("libraries");
    for (key, value) in [
        ("kind", json!("circuit")),
        ("kind", json!("unknown")),
        ("abi", json!(6)),
        ("min_slew_version", json!("1.0.0")),
    ] {
        let mut item = entry(b"x");
        item[key] = value;
        let mut asset = false;
        let error = pull_from_repository(
            &repo(&dir, item),
            "org.slew.input",
            "1.0.0",
            &store,
            &local(),
            &AtomicBool::default(),
            |event| asset |= matches!(event, Progress::Module { .. }),
        )
        .unwrap_err();
        assert!(matches!(
            error,
            Error::UnsupportedKind(_) | Error::RequiresAbi(6) | Error::RequiresSlew(_)
        ));
        assert!(!asset && !store.exists());
    }
}

#[test]
fn verifies_exact_size_digest_imports_and_described_identity() {
    let dir = ModuleDir::create();
    let store = dir.path("libraries");
    let transport = local();
    let cancel = AtomicBool::default();
    let run = |item| {
        let manifest = fetch_manifest(&repo(&dir, item), &transport, &cancel, |_| {}).unwrap();
        let error = install_entry(&manifest, 0, &store, &transport, &cancel, |_| {}).unwrap_err();
        assert!(!store.exists());
        error
    };
    dir.write("repo/assets/input.wasm", keyboard());
    let mut bad = entry(keyboard());
    bad["size"] = json!(keyboard().len() + 1);
    assert!(matches!(run(bad), Error::Size { .. }));
    let mut bad = entry(keyboard());
    bad["sha256"] = json!("0".repeat(64));
    assert!(matches!(run(bad), Error::Digest));
    for (key, value) in [("id", "Org.slew.input"), ("version", "1.0.1")] {
        let mut bad = entry(keyboard());
        bad[key] = json!(value);
        assert!(matches!(run(bad), Error::Plugin(message) if message.contains("identity")));
    }
    for host in ["env", "wasi_snapshot_preview1"] {
        let wasm = wat::parse_str(format!(r#"(module (import "{host}" "f" (func)))"#)).unwrap();
        dir.write("repo/assets/input.wasm", &wasm);
        assert!(matches!(run(entry(&wasm)), Error::Plugin(message) if message.contains("imports")));
    }
}

#[cfg(unix)]
#[test]
fn rejects_symlink_escape_from_the_canonical_manifest_directory() {
    let dir = ModuleDir::create();
    let source = repo(&dir, entry(keyboard()));
    dir.write("repo-sibling/input.wasm", keyboard());
    std::os::unix::fs::symlink(dir.path("repo-sibling"), dir.path("repo/assets")).unwrap();
    let result = pull_from_repository(
        &source,
        "org.slew.input",
        "1.0.0",
        &dir.path("libraries"),
        &local(),
        &AtomicBool::default(),
        |_| {},
    );
    assert!(matches!(result, Err(Error::InvalidUrl)));
    assert!(!dir.path("libraries").exists());
}

#[test]
fn progress_can_cancel_before_fetch_during_a_transfer_and_before_commit() {
    let dir = ModuleDir::create();
    let source = repo(&dir, entry(keyboard()));
    dir.write("repo/assets/input.wasm", keyboard());
    let store = dir.path("libraries");
    let transport = local();
    let cancel = AtomicBool::new(true);
    assert!(matches!(
        fetch_manifest(&source, &transport, &cancel, |_| panic!()),
        Err(Error::Cancelled)
    ));
    for stop in [
        Progress::Module {
            received: keyboard().len(),
            expected: keyboard().len(),
        },
        Progress::Verifying,
        Progress::Publishing,
    ] {
        cancel.store(false, Ordering::Relaxed);
        let result = pull_from_repository(
            &source,
            "org.slew.input",
            "1.0.0",
            &store,
            &transport,
            &cancel,
            |event| {
                if event == stop {
                    cancel.store(true, Ordering::Relaxed);
                }
            },
        );
        assert!(matches!(result, Err(Error::Cancelled)));
        assert!(!store.exists());
    }
}
