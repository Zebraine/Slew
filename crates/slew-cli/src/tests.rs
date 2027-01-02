use super::*;

fn native_bytes(mut project: slew_core::Project) -> Vec<u8> {
    // Keep numeric circuit references deterministic across fixture opens.
    for d in &mut project.circuits {
        d.circuit.agent_ids.circuit.get_or_insert(d.id.into());
    }
    slew_file::native::IdentityAssignments::default()
        .complete(&mut project)
        .unwrap();
    slew_file::serialize_native(&project).unwrap()
}

#[test]
fn source_hash_handles_single_and_multiple_padding_blocks() {
    for (input, expected) in [
        (
            "",
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ),
        (
            "abc",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        ),
        (
            "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
        ),
    ] {
        assert_eq!(digest::sha256(input.as_bytes()), expected);
    }
}

struct Temp(std::path::PathBuf);
impl Temp {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!("slew-cli-{:016x}", getrandom::u64().unwrap()));
        std::fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn settings_catalog_and_patch_preserve_unlimited_ticks_in_v23() {
    let catalog = settings::catalog();
    let key = "simulation.tick_hz";
    let entry = catalog["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["key"] == key)
        .unwrap();
    assert_eq!(catalog["version"], 24);
    assert_eq!(entry["minimum"], 0);
    assert_eq!(entry["maximum"], 32768);
    assert_eq!(entry["default"], 4);

    let temp = Temp::new();
    let path = temp.0.join("prefs.json");
    std::fs::write(&path, br#"{"version":20}"#).unwrap();
    let op = Operation {
        key: key.into(),
        value: json!(0),
    };
    let patched = settings::patch(&path, None, vec![op], false).unwrap();
    let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["version"], 24);
    assert_eq!(saved["libraries"]["directories"], json!([]));
    assert_eq!(saved["libraries"]["repositories"], json!([]));
    assert_eq!(saved["simulation"]["tick_hz"], 0);
    let read = settings::get(&path).unwrap();
    assert_eq!(read["settings"], patched["settings"]);
    assert_eq!(read["settings"]["simulation"]["tick_hz"], 0);
}

#[test]
fn settings_patch_preserves_the_catalog_repository_default_and_explicit_removal() {
    let catalog = settings::catalog();
    let entry = catalog["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["key"] == "libraries.repositories")
        .unwrap();
    assert_eq!(entry["default"], json!(["Zebraine/slew-plugins"]));
    let temp = Temp::new();
    let path = temp.0.join("prefs.json");
    for (source, expected) in [
        (
            json!({"version":23,"libraries":{}}),
            entry["default"].clone(),
        ),
        (
            json!({"version":23,"libraries":{"repositories":[]}}),
            json!([]),
        ),
    ] {
        std::fs::write(&path, source.to_string()).unwrap();
        let op = Operation {
            key: "editor.show_grid".into(),
            value: json!(false),
        };
        settings::patch(&path, None, vec![op], false).unwrap();
        assert_eq!(
            settings::get(&path).unwrap()["settings"]["libraries"]["repositories"],
            expected
        );
    }
}

#[test]
fn settings_patch_upgrades_library_paths_atomically_and_preserves_search_order() {
    let key = "libraries.directories";
    let catalog = settings::catalog();
    let entry = catalog["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["key"] == key)
        .unwrap();
    assert_eq!(entry["default"], json!([]));
    assert_eq!(entry["maxItems"], 16);
    assert_eq!(entry["items"]["x-maxUtf8Bytes"], 1024);
    assert_eq!(entry["uniqueItems"], true);
    let temp = Temp::new();
    let path = temp.0.join("preferences.json");
    let original = br#"{"version":21,"simulation":{"tick_hz":0}}"#;
    std::fs::write(&path, original).unwrap();
    let before = settings::get(&path).unwrap();
    assert_eq!(before["settings"]["libraries"]["directories"], json!([]));
    let patch = |value, dry_run| {
        settings::patch(
            &path,
            None,
            vec![Operation {
                key: key.into(),
                value,
            }],
            dry_run,
        )
    };
    assert!(patch(json!(["dup", "dup"]), false).is_err());
    assert!(patch(json!(null), false).is_err());
    let paths = json!(["/z", "/a"]);
    let preview = patch(paths.clone(), true).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), original);
    let applied = patch(paths.clone(), false).unwrap();
    assert_eq!(preview["settings"], applied["settings"]);
    let saved = settings::get(&path).unwrap();
    assert_eq!(saved["settings"]["libraries"]["directories"], paths);
    assert_eq!(saved["settings"]["simulation"]["tick_hz"], 0);
    assert_eq!(saved["version"], 24);
}

#[test]
fn settings_patch_validates_the_entire_transaction_before_writing() {
    use std::fs;
    let temp = Temp::new();
    let path = temp.0.join("prefs.json");
    let bytes=serde_json::to_vec(&json!({"version":16,"recent":[temp.0.join("local.lrs")],"plugins":{"fallback_directory":temp.0}})).unwrap();
    fs::write(&path, &bytes).unwrap();
    let hash = digest::sha256(&bytes);
    let edit = |key: &str, value: Value| Operation {
        key: key.into(),
        value,
    };
    let dark = || edit("appearance.theme", json!("dark"));
    let preview = settings::patch(&path, Some(&hash), vec![dark()], true).unwrap();
    assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 1);
    assert_eq!(preview["source_sha256"], hash);
    for (op, code) in [
        (edit("recent", json!([])), "invalid_arguments"),
        (
            edit("plugins.fallback_directory", json!("/elsewhere")),
            "unknown_setting",
        ),
        (edit("files.autosave", json!(1)), "invalid_settings"),
        (
            edit("editor.default_gate_inputs", json!(33)),
            "invalid_settings",
        ),
        (
            edit("shortcuts.file.save", json!("primary+o")),
            "invalid_settings",
        ),
        (dark(), "invalid_arguments"),
    ] {
        assert_eq!(
            settings::patch(&path, None, vec![dark(), op], false)
                .unwrap_err()
                .code,
            code
        );
    }
    assert_eq!(
        settings::patch(&path, Some(&"0".repeat(64)), vec![dark()], false)
            .unwrap_err()
            .code,
        "conflict"
    );
    assert_eq!(fs::read(&path).unwrap(), bytes);
    let applied = settings::patch(&path, Some(&hash), vec![dark()], false).unwrap();
    assert_eq!(applied["source_sha256"], preview["result_sha256"]);
    assert_eq!(
        applied["source_sha256"],
        digest::sha256(&fs::read(&path).unwrap())
    );
    fs::write(&path, b"broken").unwrap();
    assert_eq!(
        settings::patch(&path, None, vec![dark()], false)
            .unwrap_err()
            .code,
        "invalid_settings"
    );
    assert_eq!(fs::read(&path).unwrap(), b"broken");
}

#[test]
fn competing_settings_writers_cannot_both_commit_the_same_revision() {
    use std::{fs, sync::Barrier, thread};
    let temp = Temp::new();
    let path = temp.0.join("prefs.json");
    let bytes = br#"{"version":16}"#;
    fs::write(&path, bytes).unwrap();
    let hash = digest::sha256(bytes);
    let barrier = Barrier::new(2);
    thread::scope(|scope| {
        let writers: Vec<_> = ["files.autosave", "appearance.show_wire_values"]
            .map(|key| {
                scope.spawn({
                    let (barrier, path, hash) = (&barrier, &path, &hash);
                    move || {
                        barrier.wait();
                        settings::patch(
                            path,
                            Some(hash),
                            vec![Operation {
                                key: key.into(),
                                value: false.into(),
                            }],
                            false,
                        )
                    }
                })
            })
            .into();
        let outcomes: Vec<_> = writers.into_iter().map(|h| h.join().unwrap()).collect();
        assert_eq!(outcomes.iter().filter(|r| r.is_ok()).count(), 1);
        assert_eq!(
            outcomes.into_iter().find_map(Result::err).unwrap().code,
            "conflict"
        );
    });
}

fn open(service: &mut Service, path: &std::path::Path) -> String {
    service
        .call(Request::ProjectOpen { path: path.into() })
        .unwrap()["session_id"]
        .as_str()
        .unwrap()
        .into()
}

#[test]
fn snapshots_and_settled_signals_share_ids_and_never_write_the_source() {
    use std::fs;
    let temp = Temp::new();
    let path = temp.0.join("demo.lrs");
    use slew_core::{Component, Kind, Point, Project};
    let mut p = Project::default();
    p.add("child".into()).unwrap();
    let c = &mut p.main_circuit_mut().circuit;
    let mut one = Component::new(Kind::Constant, Point::ZERO);
    one.constant = 1;
    c.add_component(one);
    for (kind, x, y, label) in [(Kind::Probe, 60, 0, "sense"), (Kind::Pin, 0, 40, "input")] {
        let mut part = Component::new(kind, Point::new(x, y));
        part.label = label.into();
        c.add_component(part);
    }
    c.add_wire(Point::ZERO, Point::new(60, 0)).unwrap();
    let bytes = native_bytes(p);
    fs::write(&path, &bytes).unwrap();
    let mut s = Service::default();
    let session = open(&mut s, &path);
    let state = || Request::SimulationState {
        options: Default::default(),
        path: None,
        watch: None,
        session: session.clone(),
    };
    let snap = || Request::ProjectSnapshot {
        circuit: None,
        query: Default::default(),
        session: session.clone(),
    };
    assert_eq!(s.call(state()).unwrap_err().code, "simulation_not_open");
    let snapshot = s.call(snap()).unwrap();
    assert_eq!(snapshot, s.call(snap()).unwrap());
    assert_eq!(snapshot["source_sha256"], digest::sha256(&bytes));
    assert_eq!(snapshot["circuits"].as_array().unwrap().len(), 2);
    assert_eq!(
        snapshot["circuits"][0]["interface_ports"][0]["label"],
        "input"
    );
    s.call(Request::SimulationOpen {
        capture: None,
        options: Default::default(),
        circuit: None,
        session: session.clone(),
    })
    .unwrap();
    let data = s.call(state()).unwrap();
    assert_eq!(data.get("fault"), Some(&Value::Null));
    assert_eq!(data["ticks"], 0);
    assert_eq!(data["diagnostics"], json!([]));
    assert_eq!(data["wires"][0]["tone"], "high");
    assert_eq!(
        data["wires"][0]["id"],
        snapshot["circuits"][0]["wires"][0]["id"]
    );
    assert_eq!(data["probes"][0]["value"]["number"], 1);
    assert_eq!(data["pins"][0]["id"], data["inputs"][0]["id"]);
    assert_eq!(s.call(state()).unwrap(), data);
    assert_eq!(s.call(snap()).unwrap(), snapshot);
    s.call(Request::ProjectClose {
        session: session.clone(),
    })
    .unwrap();
    assert_eq!(s.call(state()).unwrap_err().code, "unknown_session");
    assert_eq!(s.call(snap()).unwrap_err().code, "unknown_session");
    assert_ne!(session, open(&mut s, &path));
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 1);
}

#[test]
fn course_modules_are_loaded_only_from_recorded_and_matching_paths() {
    use std::{fs, path::Path};
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let real = repo.join("examples/single-cycle.lrs");
    let register = fs::read(repo.join("examples/register-file.lrs")).unwrap();
    let mut local = slew_file::parse_native(&register).unwrap();
    let mut file = slew_file::parse_native(&fs::read(&real).unwrap()).unwrap();
    let temp = Temp::new();
    let local_path = temp.0.join("local.lrs");
    local.plugin_sources[0].path = "course.wasm".into();
    fs::copy(
        repo.join("plugins/course/course.wasm"),
        temp.0.join("course.wasm"),
    )
    .unwrap();
    fs::write(&local_path, slew_file::serialize_native(&local).unwrap()).unwrap();
    let archive = temp.0.join("old-identity.lrs");
    local.plugin_sources[0].plugin = "org.logisim-rs.course".into();
    for c in &mut local.main_circuit_mut().circuit.components {
        if let Some(plugin) = &mut c.plugin {
            plugin.plugin = "org.logisim-rs.course".into();
        }
    }
    fs::write(&archive, slew_file::serialize_native(&local).unwrap()).unwrap();
    let altered = temp.0.join("copy.lrs");
    fs::write(temp.0.join("wrong.wasm"), slew_plugin_fixtures::keyboard()).unwrap();
    for (path, substitute, expected) in [
        (&real, None, "loaded"),
        (&local_path, None, "loaded"),
        // The archive records a different plugin identity at the same module path.
        (&archive, None, "missing"),
        (&altered, Some("missing.wasm"), "missing"),
        (&altered, Some("wrong.wasm"), "missing"),
    ] {
        if let Some(substitute) = substitute {
            file.plugin_sources[0].path = substitute.into();
            fs::write(path, slew_file::serialize_native(&file).unwrap()).unwrap();
        }
        let mut service = Service::default();
        let session = open(&mut service, path);
        let initial = service
            .call(Request::SimulationOpen {
                capture: None,
                options: Default::default(),
                circuit: None,
                session: session.clone(),
            })
            .unwrap();
        assert_eq!(initial["plugins"][0]["status"], expected);
        let data = service
            .call(Request::SimulationState {
                options: Default::default(),
                path: None,
                watch: None,
                session,
            })
            .unwrap();
        if expected == "missing" {
            assert!(!data["plugins"][0]["error"].as_str().unwrap().is_empty());
            assert!(
                data["diagnostics"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|d| d["problem"] == "plugin_error")
            );
        }
        assert_eq!(data["ticks"], 0);
    }
}

#[test]
fn parse_problems_are_reported_and_sessions_are_process_local() {
    let temp = Temp::new();
    let path = temp.0.join("problem.lrs");
    let mut s = Service::default();
    assert_eq!(
        s.call(Request::ProjectOpen { path: path.clone() })
            .unwrap_err()
            .code,
        "not_found"
    );
    std::fs::write(&path, "<invalid/>").unwrap();
    assert_eq!(
        s.call(Request::ProjectOpen { path: path.clone() })
            .unwrap_err()
            .code,
        "invalid_project"
    );
    std::fs::write(&path, native_bytes(slew_core::Project::default())).unwrap();
    let session = open(&mut s, &path);
    assert_eq!(
        Service::default()
            .call(Request::ProjectSnapshot {
                circuit: None,
                query: Default::default(),
                session
            })
            .unwrap_err()
            .code,
        "unknown_session"
    );
}

#[test]
fn positional_json_sections_cannot_be_overwritten_as_settings_objects() {
    let temp = Temp::new();
    let path = temp.0.join("prefs.json");
    for bytes in [r#"[16]"#, r#"{"version":16,"editor":[]}"#] {
        std::fs::write(&path, bytes).unwrap();
        let ops = vec![Operation {
            key: "editor.default_font_size".into(),
            value: 24.into(),
        }];
        assert_eq!(
            settings::patch(&path, None, ops, false).unwrap_err().code,
            "invalid_settings"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), bytes);
    }
}

mod create;
mod project_patch;
mod routing;

#[test]
fn repeat_open_and_save_retain_the_initialized_observations() {
    let temp = Temp::new();
    let path = temp.0.join("clock.lrs");
    let mut p = slew_core::Project::single("top", Default::default());
    p.main_circuit_mut()
        .circuit
        .add_component(slew_core::Component::new(
            slew_core::Kind::Clock,
            slew_core::Point::new(20, 20),
        ));
    std::fs::write(&path, native_bytes(p)).unwrap();
    let mut service = Service::default();
    let session = open(&mut service, &path);
    let mut call = |name: &str, mut args: Value| {
        args["session"] = json!(session);
        service
            .call(Request::from_arguments(name, args).unwrap())
            .unwrap()
    };
    let initial = call("simulation_open", json!({}));
    assert_eq!(initial["created"], true);
    assert_eq!(initial["pending_count"], 0);
    let observed = call("simulation_state", json!({}));
    assert!(observed.get("changed").is_none());
    call("project_save", json!({"backup":false}));
    let reopened = call("simulation_open", json!({}));
    assert_eq!(reopened["created"], false);
    assert_eq!(call("simulation_state", json!({})), observed);
}
mod simulation_control;

mod safety;
