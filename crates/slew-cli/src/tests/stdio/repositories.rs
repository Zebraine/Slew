//! Repository operations must be explicit shell commands, never service tools.
use super::{BIN, Client, tool_error};
use serde_json::{Value, json};
use slew_file::libraries::sha256;
use slew_plugin::Plugin;
use slew_plugin_fixtures::{Fixture, ModuleDir, keyboard, registers};
use slew_registry::OFFICIAL_MODULES;
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    process::{Command, Output},
    sync::mpsc::{self, Receiver},
    thread::{self, JoinHandle},
    time::Duration,
};
use url::Url;

fn run(dir: &ModuleDir, args: &[&str]) -> Output {
    Command::new(BIN)
        .current_dir(dir.path(""))
        .env("XDG_CONFIG_HOME", dir.path("config"))
        .env("HOME", dir.path("config"))
        .env("APPDATA", dir.path("config"))
        .args(args)
        .output()
        .unwrap()
}

fn reply(dir: &ModuleDir, args: &[&str], success: bool) -> Value {
    let output = run(dir, args);
    assert_eq!(
        output.status.code(),
        Some(if success { 0 } else { 1 }),
        "{args:?}: {output:?}"
    );
    assert!(output.stderr.is_empty(), "{output:?}");
    let mut result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["protocol"], 2);
    assert_eq!(result["ok"], success, "{result}");
    result[if success { "data" } else { "error" }].take()
}

fn text(dir: &ModuleDir, args: &[&str]) -> String {
    let output = run(dir, args);
    assert!(output.status.success(), "{args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn an_implicit_v23_official_repository_can_be_removed_explicitly() {
    let dir = ModuleDir::create();
    let file = dir.write("prefs.json", br#"{"version":23}"#);
    let repo = |args: &[&str]| {
        reply(
            &dir,
            &[
                &["library", "repo"][..],
                args,
                &["--library-config", "prefs.json", "--json"],
            ]
            .concat(),
            true,
        )
    };
    let official = "Zebraine/slew-plugins";
    assert_eq!(repo(&["list"])["repositories"][0]["reference"], official);
    assert_eq!(repo(&["add", official])["changed"], false);
    assert_eq!(fs::read_to_string(file).unwrap(), r#"{"version":23}"#);
    assert_eq!(repo(&["remove", official])["changed"], true);
    assert_eq!(repo(&["list"])["repositories"], json!([]));
}

#[test]
fn sources_require_explicit_config_and_preserve_other_settings() {
    let dir = ModuleDir::create();
    let source = json!({"version":22,"general":{"language":"zh-CN"},"appearance":{"theme":"dark"},
        "simulation":{"tick_hz":0},"libraries":{"directories":["other","shared"]},
        "plugins":{"fallback_directory":"old"}});
    let file = dir.write("prefs.json", source.to_string().as_bytes());
    for cmd in [
        &["list"][..],
        &["add", "test/repo"],
        &["remove", "test/repo"],
    ] {
        let error = reply(&dir, &[&["library", "repo"][..], cmd].concat(), false);
        assert!(
            error["message"]
                .as_str()
                .unwrap()
                .contains("--library-config")
        );
    }
    let repo = |args: &[&str], success| {
        reply(
            &dir,
            &[
                &["library", "repo"][..],
                args,
                &["--library-config", "prefs.json", "--json"],
            ]
            .concat(),
            success,
        )
    };
    assert_eq!(repo(&["list"], true)["repositories"], json!([]));
    for bad in [
        "file:///tmp/a",
        "http://127.0.0.1/a",
        "a/b@..",
        "https://user@example.org",
    ] {
        assert_eq!(repo(&["add", bad], false)["code"], "invalid_arguments");
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), source.to_string());
    assert_eq!(repo(&["add", "owner/tools@v1"], true)["changed"], true);
    let url = "https://github.com/owner/tools/releases/download/v1/slew-plugins.json";
    let saved = fs::read(&file).unwrap();
    let config: Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(config["version"], 24);
    for field in ["general", "plugins", "simulation"] {
        assert_eq!(config[field], source[field]);
    }
    assert_eq!(config["appearance"]["theme"], "dark");
    assert_eq!(
        config["libraries"]["directories"],
        source["libraries"]["directories"]
    );
    let alias = url.replace("github.com", "GITHUB.com:443");
    assert_eq!(repo(&["add", &alias], true)["changed"], false);
    assert_eq!(
        repo(&["remove", "missing/tools"], false)["code"],
        "not_found"
    );
    assert_eq!(fs::read(&file).unwrap(), saved);
    repo(&["add", "owner/other"], true);
    let rows = repo(&["list"], true);
    assert_eq!(
        rows["repositories"][0],
        json!({"reference":"owner/tools@v1","url":url})
    );
    assert_eq!(rows["repositories"][1]["reference"], "owner/other");
    assert!(
        text(
            &dir,
            &["--library-config", "prefs.json", "library", "repo", "list"]
        )
        .contains(url)
    );
    assert_eq!(
        repo(&["remove", &alias], true)["repositories"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        repo(&["remove", "owner/other"], true)["repositories"],
        json!([])
    );
    for i in 0..16 {
        repo(&["add", &format!("owner/tools{i}")], true);
    }
    let full = fs::read(&file).unwrap();
    assert_eq!(repo(&["add", "owner/tools0"], true)["changed"], false);
    assert_eq!(
        repo(&["add", "owner/extra"], false)["code"],
        "invalid_arguments"
    );
    assert_eq!(fs::read(&file).unwrap(), full);
}

struct Server {
    address: SocketAddr,
    requests: Receiver<String>,
    worker: Option<JoinHandle<()>>,
}

impl Server {
    fn new(files: HashMap<String, Vec<u8>>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (tx, requests) = mpsc::channel();
        let worker = thread::spawn(move || {
            for connection in listener.incoming() {
                let mut socket = connection.unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut lines = BufReader::new(&socket).lines();
                let Some(request) = lines.next() else { break };
                let path = request
                    .unwrap()
                    .split_whitespace()
                    .nth(1)
                    .unwrap()
                    .to_owned();
                for header in lines {
                    if header.unwrap().is_empty() {
                        break;
                    }
                }
                tx.send(path.clone()).unwrap();
                let body = &files[&path];
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                    body.len()
                )
                .unwrap();
                socket.write_all(body).unwrap();
            }
        });
        Self {
            address,
            requests,
            worker: Some(worker),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        drop(TcpStream::connect(self.address));
        self.worker.take().unwrap().join().unwrap();
    }
}

fn entry(name: &str, bytes: &[u8]) -> Value {
    json!({
        "kind":"wasm","id":format!("org.slew.{name}"),"version":"1.0.0","abi":5,
        "name":format!("{name} peripheral"),"filename":format!("{name}.wasm"),
        "url":format!("{name}.wasm"),"size":bytes.len(),"sha256":sha256(bytes)
    })
}

fn document(entries: &[Value]) -> Vec<u8> {
    serde_json::to_vec(&json!({"schema":1,"entries":entries})).unwrap()
}

fn local(dir: &ModuleDir, entries: &[Value]) -> String {
    Url::from_file_path(dir.write("repo/index.json", &document(entries)))
        .unwrap()
        .into()
}

#[test]
fn remote_is_opt_in_and_filters_names_translations_and_metadata() {
    let dir = ModuleDir::create();
    let mut input = entry("input", keyboard());
    input["locales"] = json!({"zh-CN":"键盘"});
    input["name"] = json!("Keyboard");
    let mut abi = entry("future", b"x");
    abi["abi"] = json!(6);
    let mut host = entry("new", b"x");
    host["min_slew_version"] = json!("99.0.0");
    host["version"] = json!("2.9.0");
    let entries = [input, abi, host];
    let server = Server::new(HashMap::from([("/index".into(), document(&entries))]));
    let http = server.url("/index");
    let file = local(&dir, &entries);
    for reference in [&http, &file] {
        assert_eq!(
            reply(&dir, &["library", "remote", reference, "--json"], false)["code"],
            "invalid_arguments"
        );
        let result = reply(
            &dir,
            &["library", "remote", reference, "--allow-local", "--json"],
            true,
        );
        assert_eq!(result["source"], *reference);
        let rows = &result["entries"];
        assert_eq!(rows[0]["compatible"], true);
        assert_eq!(rows[0]["reason"], Value::Null);
        for field in [
            "kind", "id", "version", "name", "abi", "filename", "size", "sha256",
        ] {
            assert_eq!(rows[0][field], entries[0][field]);
        }
        assert_eq!(rows[1]["compatible"], false);
        assert_eq!(rows[1]["reason"], json!({"kind":"requires_abi","abi":6}));
        assert_eq!(
            rows[2]["reason"],
            json!({"kind":"requires_slew","version":"99.0.0"})
        );
    }
    let human = text(&dir, &["library", "remote", &http, "--allow-local"]);
    for token in [
        http.as_str(),
        "Keyboard",
        "Requires ABI 6",
        "Requires Slew 99.0.0",
    ] {
        assert!(human.contains(token), "{human}");
    }
    assert_eq!(
        server.requests.try_iter().collect::<Vec<_>>(),
        ["/index", "/index"]
    );
    for (query, id) in [
        ("SLEW.INPUT", "input"),
        ("kEyBOARD", "input"),
        ("键盘", "input"),
        ("Future.WASM", "future"),
        ("2.9", "new"),
    ] {
        let rows = reply(
            &dir,
            &[
                "library",
                "remote",
                &file,
                "--query",
                query,
                "--allow-local",
                "--json",
            ],
            true,
        );
        assert_eq!(rows["entries"].as_array().unwrap().len(), 1);
        assert_eq!(rows["entries"][0]["id"], format!("org.slew.{id}"));
    }
    let mut escaped = entries[0].clone();
    escaped["url"] = json!("../outside.wasm");
    reply(
        &dir,
        &[
            "library",
            "remote",
            &local(&dir, &[escaped]),
            "--allow-local",
        ],
        false,
    );
}

#[test]
fn pull_selects_verifies_reuses_and_refuses_conflicting_files() {
    let dir = ModuleDir::create();
    let mut skip = entry("future", b"x");
    skip["abi"] = json!(6);
    let entries = [
        entry("input", keyboard()),
        skip,
        entry("course", registers()),
    ];
    let server = Server::new(HashMap::from([
        ("/index".into(), document(&entries)),
        ("/input.wasm".into(), keyboard().to_vec()),
        ("/course.wasm".into(), registers().to_vec()),
    ]));
    let source = server.url("/index");
    let pull = |args: &[&str], ok| {
        reply(
            &dir,
            &[
                &["library", "pull", &source, "--allow-local", "--json"][..],
                args,
            ]
            .concat(),
            ok,
        )
    };
    for bad in [
        &["--all"][..],
        &["--all", "--store", "libs", "--user-store"],
        &["--store", "libs"],
        &["--id", "abc", "--store", "libs"],
        &["--version", "1", "--store", "libs"],
        &["--id", "abc", "--all", "--store", "libs"],
        &["--id", "abc", "--version", "1", "--all", "--store", "libs"],
    ] {
        assert_eq!(pull(bad, false)["code"], "invalid_arguments");
    }
    assert!(server.requests.try_recv().is_err());
    let single = |version: &str, ok| {
        pull(
            &[
                "--id",
                "org.slew.input",
                "--version",
                version,
                "--store",
                "libs",
            ],
            ok,
        )
    };
    assert_eq!(single("2", false)["code"], "not_found");
    assert_eq!(
        pull(
            &[
                "--id",
                "org.slew.future",
                "--version",
                "1.0.0",
                "--store",
                "libs"
            ],
            false
        )["code"],
        "plugin_unavailable"
    );
    assert!(!dir.path("libs").exists());
    let first = single("1.0.0", true);
    let path = dir.path("libs/input.wasm");
    assert_eq!(
        fs::canonicalize(first["installed"][0]["path"].as_str().unwrap()).unwrap(),
        path.canonicalize().unwrap()
    );
    assert_eq!(first["installed"][0]["changed"], true);
    assert_eq!(first["installed"][0]["sha256"], sha256(keyboard()));
    assert_eq!(fs::read(&path).unwrap(), keyboard());
    assert_eq!(single("1.0.0", true)["installed"][0]["changed"], false);
    let all = pull(&["--all", "--store", "libs"], true);
    let files = all["installed"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0]["changed"], false);
    assert_eq!(files[1]["changed"], true);
    assert_eq!(fs::read(dir.path("libs/course.wasm")).unwrap(), registers());
    fs::write(&path, b"keep me").unwrap();
    assert_eq!(
        pull(&["--all", "--store", "libs"], false)["code"],
        "conflict"
    );
    assert_eq!(fs::read(path).unwrap(), b"keep me");
}

#[test]
fn file_pull_respects_user_store_and_startup_root_without_reading_host_preferences() {
    let dir = ModuleDir::create();
    let source = local(&dir, &[entry("input", keyboard())]);
    dir.write("repo/input.wasm", keyboard());
    let config = if cfg!(target_os = "macos") {
        "config/Library/Application Support/slew"
    } else {
        "config/slew"
    };
    dir.write(&format!("{config}/preferences.json"), b"not preferences");
    let pull = [
        "library",
        "pull",
        &source,
        "--allow-local",
        "--all",
        "--user-store",
        "--json",
    ];
    reply(&dir, &pull, true);
    assert_eq!(
        fs::read(dir.path(&format!("{config}/libraries/input.wasm"))).unwrap(),
        keyboard()
    );
    dir.write("workspace/prefs.json", br#"{"version":23}"#);
    reply(
        &dir,
        &[&["--library-config", "workspace/prefs.json"][..], &pull].concat(),
        true,
    );
    assert_eq!(
        fs::read(dir.path("workspace/libraries/input.wasm")).unwrap(),
        keyboard()
    );
    let error = reply(&dir, &[&["--root", "workspace"][..], &pull].concat(), false);
    assert_eq!(error["code"], "path_outside_root");
    let error = reply(
        &dir,
        &[
            "--root",
            "repo",
            "library",
            "pull",
            &source,
            "--allow-local",
            "--all",
            "--store",
            "../escape",
        ],
        false,
    );
    assert_eq!(error["code"], "path_outside_root");
    assert!(!dir.path("escape").exists());
}

#[test]
fn failed_module_verification_never_publishes_untrusted_bytes() {
    let dir = ModuleDir::create();
    let run = |entry| {
        let source = local(&dir, &[entry]);
        let error = reply(
            &dir,
            &[
                "library",
                "pull",
                &source,
                "--allow-local",
                "--all",
                "--store",
                "libs",
                "--json",
            ],
            false,
        );
        assert!(!dir.path("libs").exists());
        error
    };
    let mut input = entry("input", keyboard());
    input["min_slew_version"] = json!("99.0.0");
    assert_eq!(run(input)["code"], "not_found");
    dir.write("repo/input.wasm", keyboard());
    let mut corrupt = entry("input", keyboard());
    corrupt["sha256"] = json!("a".repeat(64));
    assert!(
        run(corrupt)["message"]
            .as_str()
            .unwrap()
            .contains("SHA-256")
    );
    let mut other = entry("input", keyboard());
    other["id"] = json!("wrong.id");
    assert_eq!(run(other)["code"], "plugin_unavailable");
    let imported = wat::parse_str(r#"(module (import "host" "f" (func)))"#).unwrap();
    dir.write("repo/input.wasm", &imported);
    assert!(
        run(entry("input", &imported))["message"]
            .as_str()
            .unwrap()
            .contains("imports")
    );
}

#[test]
fn locked_sync_downloads_only_invalid_targets_and_verifies_after_shutdown() {
    let dir = ModuleDir::create();
    let manifest = Plugin::load(keyboard()).unwrap().manifest().clone();
    let assets: HashMap<_, _> = OFFICIAL_MODULES
        .into_iter()
        .map(|name| {
            let mut module = manifest.clone();
            module.id = format!("test.{name}");
            (format!("/{name}.wasm"), Fixture::new(module).wasm())
        })
        .collect();
    let server = Server::new(assets.clone());
    let entries = OFFICIAL_MODULES.map(|name| {
        let path = format!("/{name}.wasm");
        let bytes = &assets[&path];
        json!({"name":name,"id":format!("test.{name}"),"version":"1.0.0","abi":5,
            "target_path":format!("plugins/{name}/{name}.wasm"),
            "url":server.url(&path),"size":bytes.len(),"sha256":sha256(bytes)})
    });
    let lock =
        json!({"schema":1,"repository":"Zebraine/slew-plugins","tag":"v1.2.3","entries":entries});
    dir.write("stage/lock.json", lock.to_string().as_bytes());
    let args = ["library", "sync", "--lockfile", "stage/lock.json", "--json"];
    reply(&dir, &args, false);
    let sync = |additional: &[&str], success| {
        reply(
            &dir,
            &[&args[..], &["--allow-local"], additional].concat(),
            success,
        )
    };
    assert_eq!(sync(&["--verify-only"], false)["code"], "not_found");
    assert!(server.requests.try_recv().is_err());
    let first = sync(&[], true);
    assert_eq!(first["repository"], lock["repository"]);
    assert_eq!(first["tag"], lock["tag"]);
    assert_eq!(first["entries"], lock["entries"]);
    assert_eq!(
        (first["reused"].as_u64(), first["downloaded"].as_u64()),
        (Some(0), Some(7))
    );
    assert_eq!(server.requests.try_iter().count(), 7);
    let repeat = sync(&["--root", "stage"], true);
    assert_eq!(
        (repeat["reused"].as_u64(), repeat["downloaded"].as_u64()),
        (Some(7), Some(0))
    );
    assert!(server.requests.try_recv().is_err());
    let mut damaged = assets["/input.wasm"].clone();
    damaged[0] ^= 1;
    let target = dir.write("stage/plugins/input/input.wasm", &damaged);
    let error = sync(&["--verify-only"], false);
    assert_eq!(error["details"]["module"], "input");
    assert_eq!(fs::read(&target).unwrap(), damaged);
    assert!(server.requests.try_recv().is_err());
    let repair = sync(&[], true);
    assert_eq!(
        (repair["reused"].as_u64(), repair["downloaded"].as_u64()),
        (Some(6), Some(1))
    );
    assert_eq!(
        server.requests.try_iter().collect::<Vec<_>>(),
        ["/input.wasm"]
    );
    assert_eq!(fs::read(&target).unwrap(), assets["/input.wasm"]);
    drop(server);
    assert_eq!(sync(&["--verify-only"], true)["downloaded"], 0);
    fs::write(&target, damaged).unwrap();
    assert_eq!(
        sync(&["--verify-only"], false)["details"]["module"],
        "input"
    );

    // A relative lockfile with no directory prefix uses the working directory
    // for both the fixed target tree and canonical confinement of file assets.
    let mut local = lock;
    for entry in local["entries"].as_array_mut().unwrap() {
        let name = entry["name"].as_str().unwrap();
        let path = dir.write(
            &format!("assets/{name}.wasm"),
            &assets[&format!("/{name}.wasm")],
        );
        entry["url"] = json!(Url::from_file_path(path).unwrap().as_str());
    }
    dir.write("lock.json", local.to_string().as_bytes());
    let result = text(
        &dir,
        &[
            "library",
            "sync",
            "--lockfile",
            "lock.json",
            "--allow-local",
        ],
    );
    assert!(result.contains("downloaded: 7"), "{result}");
    assert_eq!(
        fs::read(dir.path("plugins/input/input.wasm")).unwrap(),
        assets["/input.wasm"]
    );
}

#[test]
fn service_rejects_repository_operations_and_never_fetches() {
    let server = Server::new(HashMap::new());
    let mut client = Client::start(&["serve"]);
    for tool in ["library_remote", "library_pull", "library_sync"] {
        let error = tool_error(&client.tool(
            tool,
            json!({"reference":server.url("/index"),"allow_local":true}),
        ));
        assert_eq!(error["code"], "invalid_arguments");
    }
    client.finish();
    assert!(server.requests.try_recv().is_err());
}
