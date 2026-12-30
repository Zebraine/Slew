use super::support::*;
use crate::*;
use serde_json::{Value, json};
use slew_file::libraries::sha256;
use slew_plugin::Plugin;
use slew_plugin_fixtures::{Fixture, ModuleDir, keyboard};
use std::{
    fs,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};
use url::Url;

const NAMES: [&str; 7] = [
    "course",
    "display",
    "input",
    "lumen-io",
    "ttl",
    "ttl-combinational",
    "ttl-sequential",
];

fn release() -> Value {
    let entries = NAMES.map(|name| json!({
        "name":name, "id":format!("test.{name}"),"version":"1.0.0","abi":5,
        "target_path":format!("plugins/{name}/{name}.wasm"),
        "url":format!("https://github.com/Zebraine/slew-plugins/releases/download/v1.2.3/{name}.wasm"),
        "sha256":"a".repeat(64),"size":100,
    }));
    json!({"schema":1,"repository":"Zebraine/slew-plugins","tag":"v1.2.3","entries":entries})
}

fn parse(document: &Value, policy: TransportPolicy) -> Result<Lockfile> {
    parse_lockfile(document.to_string().as_bytes(), policy)
}

#[test]
fn lock_requires_complete_ordered_pinned_official_assets() {
    let valid = release();
    let lock = parse(&valid, REMOTE).unwrap();
    assert_eq!(lock.tag(), "v1.2.3");
    assert_eq!(lock.entries().len(), 7);
    for object in ["", "/entries/0"] {
        for key in valid.pointer(object).unwrap().as_object().unwrap().keys() {
            let mut bad = valid.clone();
            bad.pointer_mut(object)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(key);
            assert!(parse(&bad, REMOTE).is_err(), "{object}/{key}");
        }
    }
    let mut short = valid.clone();
    short["entries"].as_array_mut().unwrap().pop();
    assert!(parse(&short, REMOTE).is_err());
    let mut extra = valid.clone();
    extra["entries"]
        .as_array_mut()
        .unwrap()
        .push(valid["entries"][0].clone());
    assert!(parse(&extra, REMOTE).is_err());
    let mut unordered = valid.clone();
    unordered["entries"].as_array_mut().unwrap().swap(4, 5);
    assert!(parse(&unordered, REMOTE).is_err());
    for (path, value) in [
        ("/schema", json!(2)),
        ("/repository", json!("other/slew-plugins")),
        ("/tag", json!("latest")),
        ("/tag", json!("..")),
        ("/entries/0/abi", json!(6)),
        ("/entries/0/size", json!(4194305)),
        ("/entries/0/sha256", json!(null)),
        ("/entries/0/name", json!("other")),
        ("/entries/0/id", json!("test.display")),
        ("/entries/0/target_path", json!("../course.wasm")),
        ("/entries/0/url", json!("course.wasm")),
        (
            "/entries/0/url",
            json!("http://127.0.0.1/releases/latest/download/course.wasm"),
        ),
        (
            "/entries/0/url",
            json!("https://github.com/Zebraine/slew-plugins/releases/latest/download/course.wasm"),
        ),
        (
            "/entries/0/url",
            json!("https://github.com/Zebraine/slew-plugins/releases/download/v1.2.4/course.wasm"),
        ),
        (
            "/entries/0/url",
            json!(
                "https://github.com/Zebraine/slew-plugins/releases/download/v1.2.3/../latest/course.wasm"
            ),
        ),
        (
            "/entries/0/url",
            json!("https://evil.example/releases/download/v1.2.3/course.wasm"),
        ),
    ] {
        let mut bad = valid.clone();
        *bad.pointer_mut(path).unwrap() = value.clone();
        assert!(parse(&bad, LOCAL).is_err(), "{path}={value}");
    }
    for (from, to) in [
        (r#""abi":5"#, r#""abi":5,"abi":5"#),
        (r#""schema":1"#, r#""schema":1,"schema":1"#),
        (r#""abi":5"#, r#""abi":5,"extra":1"#),
        ("v1.2.3", "latest"),
    ] {
        assert!(parse_lockfile(valid.to_string().replace(from, to).as_bytes(), REMOTE).is_err());
    }
}

fn modules() -> Vec<Vec<u8>> {
    let plugin = Plugin::load(keyboard()).unwrap();
    NAMES
        .iter()
        .map(|name| {
            let mut manifest = plugin.manifest().clone();
            manifest.id = format!("test.{name}");
            Fixture::new(manifest).wasm()
        })
        .collect()
}

fn set_source(item: &mut Value, url: String, bytes: &[u8]) {
    item["size"] = json!(bytes.len());
    item["sha256"] = json!(sha256(bytes));
    item["url"] = json!(url);
}

#[test]
fn sync_repairs_only_changed_bytes_and_verifies_offline_after_server_shutdown() {
    let dir = ModuleDir::create();
    let root = dir.path("");
    let bytes = modules();
    let requests = Arc::new(AtomicUsize::new(0));
    let counter = requests.clone();
    let assets = bytes.clone();
    let server = Server::new(move |path| {
        counter.fetch_add(1, Ordering::Relaxed);
        response("", &assets[path[1..].parse::<usize>().unwrap()])
    });
    let mut document = release();
    for (index, asset) in bytes.iter().enumerate() {
        set_source(
            &mut document["entries"][index],
            server.url(&format!("/{index}")),
            asset,
        );
    }
    let path = dir.write("plugins.lock.json", document.to_string().as_bytes());
    assert!(read_lockfile(&path, REMOTE).is_err());
    let lock = read_lockfile(&path, LOCAL).unwrap();
    assert!(verify_lockfile_offline(&root, &lock).is_err());
    let transport = local();
    let cancel = AtomicBool::new(true);
    assert!(matches!(
        sync_lockfile(&root, &lock, &transport, &cancel),
        Err(Error::Cancelled)
    ));
    assert_eq!(requests.load(Ordering::Relaxed), 0);
    cancel.store(false, Ordering::Relaxed);
    let sync = || sync_lockfile(&root, &lock, &transport, &cancel).unwrap();
    assert_eq!(
        sync(),
        SyncReport {
            reused: 0,
            downloaded: 7
        }
    );
    assert_eq!(
        sync(),
        SyncReport {
            reused: 7,
            downloaded: 0
        }
    );
    assert_eq!(requests.load(Ordering::Relaxed), 7);
    verify_lockfile_offline(&root, &lock).unwrap();
    let target = dir.path("plugins/input/input.wasm");
    let mut tampered = bytes[2].clone();
    tampered[0] ^= 1;
    fs::write(&target, tampered).unwrap();
    let error = verify_lockfile_offline(&root, &lock)
        .unwrap_err()
        .to_string();
    assert!(error.contains("input") && error.contains("SHA-256"));
    assert_eq!(
        sync(),
        SyncReport {
            reused: 6,
            downloaded: 1
        }
    );
    assert_eq!(requests.load(Ordering::Relaxed), 8);
    assert_eq!(fs::read(&target).unwrap(), bytes[2]);
    drop(server);
    verify_lockfile_offline(&root, &lock).unwrap();
    assert_eq!(sync().reused, 7);
}

#[test]
fn local_lock_assets_are_confined_and_failed_verification_preserves_targets() {
    let dir = ModuleDir::create();
    let outside = ModuleDir::create();
    let root = dir.path("");
    let old = dir.write("plugins/course/course.wasm", b"original");
    let mut document = release();
    let cancel = AtomicBool::default();
    let run = |document: &Value| {
        let lock = parse(document, LOCAL).unwrap();
        let err = sync_lockfile(&root, &lock, &local(), &cancel).unwrap_err();
        assert_eq!(fs::read(&old).unwrap(), b"original");
        assert_eq!(fs::read_dir(old.parent().unwrap()).unwrap().count(), 1);
        err.to_string()
    };
    let outside_url = Url::from_file_path(outside.write("asset.wasm", keyboard())).unwrap();
    set_source(&mut document["entries"][0], outside_url.into(), keyboard());
    assert!(run(&document).contains("URL"));
    for (bytes, reason) in [
        (keyboard().to_vec(), "identity"),
        (
            wat::parse_str(r#"(module (import "env" "f" (func)))"#).unwrap(),
            "imports",
        ),
    ] {
        let source = Url::from_file_path(dir.write("fixtures/course.wasm", &bytes)).unwrap();
        set_source(&mut document["entries"][0], source.into(), &bytes);
        assert!(run(&document).contains(reason));
        document["entries"][0]["sha256"] = json!("0".repeat(64));
        assert!(run(&document).contains("SHA-256"));
    }
}

#[cfg(unix)]
#[test]
fn lock_sync_rejects_symlinked_staging_directories() {
    let dir = ModuleDir::create();
    let outside = ModuleDir::create();
    std::os::unix::fs::symlink(outside.path(""), dir.path("plugins")).unwrap();
    let mut document = release();
    let source = Url::from_file_path(dir.write("fixtures/course.wasm", keyboard())).unwrap();
    set_source(&mut document["entries"][0], source.into(), keyboard());
    let lock = parse(&document, LOCAL).unwrap();
    let result = verify_lockfile_offline(&dir.path(""), &lock);
    assert!(result.unwrap_err().to_string().contains("Unsafe"));
    let sync = sync_lockfile(&dir.path(""), &lock, &local(), &AtomicBool::default());
    assert!(sync.unwrap_err().to_string().contains("Unsafe"));
    assert_eq!(fs::read_dir(outside.path("")).unwrap().count(), 0);
}
