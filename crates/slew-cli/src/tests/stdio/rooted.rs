use super::{BIN, Client, tool_error};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, process::Command};

const PROJECT: &str = r#"<project source="logisim-rs-plugin-v1" version="1.0"><main name="top"/><circuit name="top"/></project>"#;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("cli-rooted-{:016x}", getrandom::u64().unwrap()));
        let root = path.join("work");
        fs::create_dir(&path).unwrap();
        fs::create_dir(&root).unwrap();
        fs::write(root.join("top.circ"), PROJECT).unwrap();
        fs::write(root.join("prefs.json"), r#"{"version":16}"#).unwrap();
        Self(path)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn cli_root_applies_to_config_files_and_service_paths() {
    let fixture = Fixture::new();
    let root = fixture.0.join("work");
    fs::write(fixture.0.join("outside.json"), "invalid json").unwrap();
    for (args, error) in [
        (vec!["config", "get", "prefs.json"], None),
        (vec!["inspect", "metrics", "top.circ"], None),
        (
            vec![
                "config",
                "patch",
                "prefs.json",
                "--ops",
                "../outside.json",
                "--apply",
            ],
            Some("path_outside_root"),
        ),
        (
            vec!["sim", "test", "../outside.json"],
            Some("path_outside_root"),
        ),
    ] {
        let output = Command::new(BIN)
            .args(["--root", "work"])
            .args(args)
            .current_dir(&fixture.0)
            .output()
            .unwrap();
        let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(output.status.success(), error.is_none(), "{envelope}");
        assert_eq!(envelope["ok"], error.is_none());
        assert_eq!(envelope["error"]["code"].as_str(), error);
    }
    let mut cli = Client::start(&["--root", root.to_str().unwrap(), "serve"]);
    cli.send(json!({"tool":"settings_get","arguments":{"config":"../outside.json"}}));
    assert_eq!(cli.read()["error"]["code"], "path_outside_root");
    cli.send(json!({"tool":"settings_get","arguments":{"config":"prefs.json"}}));
    assert_eq!(cli.read()["ok"], true);
    cli.finish();
    assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
    assert_eq!(
        fs::read(root.join("prefs.json")).unwrap(),
        br#"{"version":16}"#
    );
}

#[test]
fn config_preview_and_apply_share_a_revision() {
    let fixture = Fixture::new();
    let work = fixture.0.join("work");
    let root = work.to_str().unwrap();
    let get = || super::command(&["--root", root, "config", "get", "prefs.json"]);
    let initial = get();
    let changes = json!({"expected_sha256":initial["source_sha256"],"ops":[{"key":"appearance.theme","value":"dark"}]});
    fs::write(work.join("patch.json"), changes.to_string()).unwrap();
    let args = [
        "--root",
        root,
        "config",
        "patch",
        "prefs.json",
        "--ops",
        "patch.json",
    ];
    for flags in [vec![], vec!["--dry-run", "--apply"]] {
        let result = Command::new(BIN).args(args).args(flags).output().unwrap();
        assert!(!result.status.success());
    }
    let patch = |mode| super::command(&[&args[..], &[mode]].concat());
    let preview = patch("--dry-run");
    assert_eq!(preview["dry_run"], true);
    assert_eq!(get(), initial);
    let applied = patch("--apply");
    assert_eq!(applied["source_sha256"], preview["result_sha256"]);
    assert_eq!(get()["settings"]["appearance"]["theme"], "dark");
}

#[test]
fn convert_selects_the_output_format_and_requires_the_destination_hash() {
    let fixture = Fixture::new();
    let work = fixture.0.join("work");
    let root = work.to_str().unwrap();
    let args = [
        "--root", root, "convert", "top.circ", "--output", "copy.lrs",
    ];
    let first = super::command(&args);
    assert!(
        fs::read(work.join("copy.lrs"))
            .unwrap()
            .starts_with(b"LRS\0")
    );
    let conflict = Command::new(BIN).args(args).output().unwrap();
    assert!(!conflict.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&conflict.stdout).unwrap()["error"]["code"],
        "conflict"
    );
    super::command(
        &[
            &args[..],
            &[
                "--expected-output-sha256",
                first["sha256"].as_str().unwrap(),
                "--no-backup",
            ],
        ]
        .concat(),
    );
    assert!(!work.join("copy.lrs.bak").exists());
    super::command(&[
        "--root",
        root,
        "convert",
        "copy.lrs",
        "--output",
        "export.circ",
    ]);
    let xml = fs::read_to_string(work.join("export.circ")).unwrap();
    assert!(slew_file::parse(&xml).unwrap().warnings.is_empty());
    assert_eq!(fs::read_to_string(work.join("top.circ")).unwrap(), PROJECT);
}

#[test]
fn rooted_serve_returns_domain_errors_and_preserves_the_source() {
    let fixture = Fixture::new();
    let root = fixture.0.join("work");
    let mut parallel = Client::start(&["--root", root.to_str().unwrap(), "serve", "--jobs", "4"]);
    let opened = parallel.tool("project_open", json!({"path":"top.circ"}));
    assert_eq!(opened["ok"], true);
    let session = &opened["data"]["session_id"];
    let args = json!({"session":session});
    let error = tool_error(&parallel.tool("simulation_state", args.clone()));
    assert_eq!(error["code"], "simulation_not_open");
    let error = tool_error(&parallel.tool(
        "project_patch",
        json!({
            "session":session,"dry_run":false,"ops":[{"op":"add_component","circuit":1,
            "kind":"Pin","position":[0,0],"properties":{"bits":0}}]
        }),
    ));
    assert_eq!(error["code"], "invalid_property");
    assert_eq!(error["details"]["op_index"], 0);
    let error = tool_error(&parallel.tool(
        "project_save",
        json!({
            "session":session,"guard":{"source_sha256":"0".repeat(64)}
        }),
    ));
    assert_eq!(error["code"], "conflict");
    fs::create_dir(root.join("top.circ.bak")).unwrap();
    assert_eq!(
        tool_error(&parallel.tool("project_save", args.clone()))["code"],
        "backup_failed"
    );
    assert_eq!(fs::read(root.join("top.circ")).unwrap(), PROJECT.as_bytes());
    fs::remove_file(root.join("top.circ")).unwrap();
    assert_eq!(
        tool_error(&parallel.tool("project_save", args))["code"],
        "conflict"
    );

    let partial = PROJECT.replace("</project>", "<unknown/></project>");
    fs::write(root.join("partial.circ"), &partial).unwrap();
    let opened = parallel.tool("project_open", json!({"path":"partial.circ"}));
    let session = &opened["data"]["session_id"];
    assert_eq!(
        tool_error(&parallel.tool("project_save", json!({"session":session})))["code"],
        "partial_project"
    );
    assert_eq!(
        fs::read(root.join("partial.circ")).unwrap(),
        partial.as_bytes()
    );
    assert!(!root.join("partial.circ.lock").exists());
    parallel.finish();
}

#[test]
fn two_sessions_saving_one_source_keep_the_winning_project_and_original_backup() {
    let fixture = Fixture::new();
    let root = fixture.0.join("work");
    let mut c = Client::start(&["--root", root.to_str().unwrap(), "serve", "--jobs", "4"]);
    let sessions:Vec<_> = ["first","second"].into_iter().map(|name| {
        let opened = c.tool("project_open",json!({"path":"top.circ"}));
        let session = opened["data"]["session_id"].clone();
        assert_eq!(c.tool("project_patch",json!({"session":session,"dry_run":false,"ops":[{"op":"add_circuit","name":name}]}))["ok"],true);
        session
    }).collect();
    for session in &sessions {
        c.send(json!({"tool":"project_save","arguments":{"session":session}}));
    }
    let mut winner = None;
    let mut loser = None;
    for (id, session) in sessions.iter().enumerate() {
        let r = c.read();
        if r["ok"] == false {
            assert_eq!(tool_error(&r)["code"], "conflict");
            loser = Some(id);
        } else {
            assert_eq!(r["data"]["session_id"], *session);
            winner = Some(id);
        }
    }
    let names = ["first", "second"];
    let saved = fs::read_to_string(root.join("top.circ")).unwrap();
    assert!(saved.contains(names[winner.unwrap()]));
    assert!(!saved.contains(names[loser.unwrap()]));
    assert_eq!(
        fs::read(root.join("top.circ.bak")).unwrap(),
        PROJECT.as_bytes()
    );
    assert!(slew_preferences::storage::lock_target(&root.join("top.circ")).is_ok());
    c.finish();
}

#[test]
fn pipelined_settings_writes_and_read_share_one_ordered_disk_revision() {
    let fixture = Fixture::new();
    let root = fixture.0.join("work");
    let mut c = Client::start(&["--root", root.to_str().unwrap(), "serve", "--jobs", "4"]);
    let before = c.tool("settings_get", json!({"config":"prefs.json"}));
    let hash = &before["data"]["source_sha256"];
    for theme in ["dark", "light"] {
        c.send(json!({"tool":"settings_patch",
            "arguments":{"config":"prefs.json","dry_run":false,"expected_sha256":hash,"ops":[{"key":"appearance.theme","value":theme}]}}));
    }
    c.send(json!({"tool":"settings_get","arguments":{"config":"prefs.json"}}));
    let applied = c.read();
    assert_eq!(applied["ok"], true);
    let stale = c.read();
    assert_eq!(tool_error(&stale)["code"], "conflict");
    let current = c.read();
    assert_eq!(current["data"]["settings"]["appearance"]["theme"], "dark");
    c.finish();
}

#[test]
fn conversion_checks_the_target_and_keeps_each_session_bound_to_its_format() {
    let fixture = Fixture::new();
    let root = fixture.0.join("work");
    let mut parallel = Client::start(&["--root", root.to_str().unwrap(), "serve", "--jobs", "4"]);
    let open = parallel.tool("project_open", json!({"path":"top.circ"}));
    let session = &open["data"]["session_id"];
    let mut args = json!({"session":session,"output":"board.lrs"});
    let created = parallel.tool("project_convert", args.clone());
    assert_eq!(created["ok"], true, "{created}");
    let sha = &created["data"]["sha256"];
    let original = fs::read(root.join("board.lrs")).unwrap();
    assert_eq!(
        tool_error(&parallel.tool("project_convert", args.clone()))["code"],
        "conflict"
    );
    args["guard"]["destination_sha256"] = sha.clone();
    let lock = slew_preferences::storage::lock_target(&root.join("board.lrs")).unwrap();
    assert_eq!(
        tool_error(&parallel.tool("project_convert", args.clone()))["code"],
        "conflict"
    );
    assert!(!root.join("board.lrs.bak").exists());
    drop(lock);
    let backup = root.join("board.lrs.bak");
    fs::create_dir(&backup).unwrap();
    let failure = tool_error(&parallel.tool("project_convert", args.clone()));
    assert_eq!(failure["code"], "backup_failed", "{failure}");
    assert_eq!(fs::read(root.join("board.lrs")).unwrap(), original);
    fs::remove_dir(&backup).unwrap();
    let changed = parallel.tool(
        "project_patch",
        json!({"session":session,"dry_run":false,"ops":[{"op":"add_circuit","name":"extra"}]}),
    );
    assert_eq!(changed["ok"], true, "{changed}");
    assert_eq!(parallel.tool("project_convert", args)["ok"], true);
    assert_eq!(fs::read(root.join("board.lrs.bak")).unwrap(), original);
    assert_eq!(fs::read_to_string(root.join("top.circ")).unwrap(), PROJECT);
    let snap = parallel.tool("project_snapshot", json!({"session":session}));
    assert_eq!(
        snap["data"]["path"],
        root.join("top.circ").to_str().unwrap()
    );
    let copy_before_save = fs::read(root.join("board.lrs")).unwrap();
    let saved = parallel.tool("project_save", json!({"session":session}));
    assert_eq!(saved["ok"], true, "{saved}");
    assert_eq!(
        fs::read_to_string(root.join("top.circ.bak")).unwrap(),
        PROJECT
    );
    let xml = fs::read_to_string(root.join("top.circ")).unwrap();
    assert!(
        slew_file::parse(&xml)
            .unwrap()
            .document
            .circuits
            .iter()
            .any(|c| c.name == "extra")
    );
    assert_eq!(fs::read(root.join("board.lrs")).unwrap(), copy_before_save);
    let opened = parallel.tool("project_open", json!({"path":"board.lrs"}));
    let native = &opened["data"]["session_id"];
    assert_eq!(
        parallel.tool("project_save", json!({"session":native}))["ok"],
        true
    );
    assert!(slew_file::parse_native(&fs::read(root.join("board.lrs")).unwrap()).is_ok());
    assert_eq!(
        tool_error(&parallel.tool(
            "project_convert",
            json!({"session":native,"output":"../outside.circ"})
        ))["code"],
        "path_outside_root"
    );
    parallel.finish();
}

#[test]
fn partial_import_and_unrepresentable_native_copy_preserve_both_files() {
    let fixture = Fixture::new();
    let root = fixture.0.join("work");
    let partial = PROJECT.replace("</project>", "<unknown/></project>");
    fs::write(root.join("partial.circ"), &partial).unwrap();
    let mut cli = Client::start(&["--root", root.to_str().unwrap(), "serve"]);
    cli.send(json!({"tool":"project_open","arguments":{"path":"partial.circ"}}));
    let s = cli.read()["data"]["session_id"].clone();
    cli.send(json!({"tool":"project_convert","arguments":{"session":s,"output":"blocked.lrs"}}));
    let e = cli.read();
    assert_eq!(e["error"]["code"], "partial_project");
    assert!(
        !e["error"]["details"]["warnings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(!root.join("blocked.lrs").exists());
    assert_eq!(
        fs::read_to_string(root.join("partial.circ")).unwrap(),
        partial
    );
    let mut p = slew_core::Project::default();
    let mut c = slew_core::Component::new(slew_core::Kind::Joystick, slew_core::Point::ZERO);
    c.label = "Player".into();
    p.main_circuit_mut().circuit.add_component(c);
    slew_file::native::IdentityAssignments::default()
        .complete(&mut p)
        .unwrap();
    let bytes = slew_file::serialize_native(&p).unwrap();
    fs::write(root.join("stick.lrs"), &bytes).unwrap();
    cli.send(json!({"tool":"project_open","arguments":{"path":"stick.lrs"}}));
    let s = cli.read()["data"]["session_id"].clone();
    cli.send(json!({"tool":"project_open","arguments":{"path":"top.circ"}}));
    let sha = cli.read()["data"]["source_sha256"].clone();
    cli.send(json!({"tool":"project_convert","arguments":{"session":s,"output":"top.circ","guard":{"destination_sha256":sha}}}));
    let e = cli.read();
    assert_eq!(e["error"]["code"], "invalid_project");
    assert!(
        e["error"]["message"]
            .as_str()
            .unwrap()
            .contains("component c-")
    );
    assert_eq!(fs::read(root.join("stick.lrs")).unwrap(), bytes);
    assert_eq!(fs::read_to_string(root.join("top.circ")).unwrap(), PROJECT);
    assert!(!root.join("top.circ.lock").exists() && !root.join("top.circ.bak").exists());
    cli.finish();
}

#[test]
fn legacy_json_migration_is_explicit_rooted_and_create_only() {
    let fixture = Fixture::new();
    let root = fixture.0.join("work");
    let run = |args: &[&str]| {
        let output = Command::new(BIN)
            .args(["--root", "work"])
            .args(args)
            .current_dir(&fixture.0)
            .output()
            .unwrap();
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(value["ok"], output.status.success(), "{value}");
        value
    };
    let source = include_bytes!("../../../../../examples/register-file.lrs");
    fs::write(root.join("current.lrs"), source).unwrap();
    let dump = run(&["inspect", "file", "current.lrs", "--output", "old.json"]);
    assert_eq!(dump["ok"], true, "{dump}");
    let legacy = fs::read(root.join("old.json")).unwrap();
    fs::write(root.join("old.lrs"), &legacy).unwrap();
    let open = run(&["inspect", "check", "old.lrs"]);
    assert_eq!(open["error"]["code"], "invalid_project");
    assert!(
        open["error"]["message"]
            .as_str()
            .unwrap()
            .contains("slew-cli convert --migrate-legacy OLD.lrs --output NEW.lrs")
    );
    let migrate = |output| run(&["convert", "--migrate-legacy", "old.lrs", "--output", output]);
    assert_eq!(
        migrate("../outside.lrs")["error"]["code"],
        "path_outside_root"
    );
    assert_eq!(migrate("old.lrs")["ok"], false);
    assert_eq!(migrate("current.lrs")["error"]["code"], "conflict");
    assert_eq!(migrate("copy.lrs")["ok"], true);
    assert_eq!(fs::read(root.join("copy.lrs")).unwrap(), source);
    assert_eq!(fs::read(root.join("old.lrs")).unwrap(), legacy);
    assert_eq!(fs::read(root.join("current.lrs")).unwrap(), source);
    assert!(!root.join("old.lrs.bak").exists());
    fs::write(root.join("old.lrs"), br#"{"version":20}"#).unwrap();
    assert_eq!(migrate("bad.lrs")["error"]["code"], "invalid_project");
    assert!(!root.join("bad.lrs").exists() && !root.join("bad.lrs.lock").exists());
    assert_eq!(
        run(&["inspect", "file", "current.lrs", "--output", "old.json"])["error"]["code"],
        "conflict"
    );
}

#[test]
fn rooted_memory_images_and_tick_traces() {
    let fixture = Fixture::new();
    let root = fixture.0.join("work");
    fs::write(
        root.join("banks.lrs"),
        super::memory_project::memory_project(),
    )
    .unwrap();
    fs::write(root.join("init.hex"), "v2.0 raw\n2A 3F\n").unwrap();
    fs::write(fixture.0.join("outside.hex"), "v2.0 raw\nFF\n").unwrap();
    let root = root.to_str().unwrap();
    let mut cli = Client::start(&["--root", root, "serve"]);
    let b = cli.data("project_open", json!({"path":"banks.lrs"}))["session_id"].clone();
    let mut call = |tool: &str, mut args: Value| {
        args["session"] = b.clone();
        cli.data(tool, args)
    };
    call("simulation_open", json!({}));
    call(
        "simulation_memory_write",
        json!({"path":["Left"],"label":"Data","hex_path":"init.hex"}),
    );
    let memory = call(
        "simulation_memory_read",
        json!({"path":[1],"id":1,"count":2}),
    );
    assert_eq!(memory["words"], json!([42, 63]));
    let state = call("simulation_state", json!({"watch":["Left/Output"]}));
    assert_eq!(state["watch"][0]["number"], 42);
    let run = call(
        "simulation_run",
        json!({"ticks":8,"until":{"target":"Left/Clk","op":"falling"},"watch":["Left/Output","Right/Output"],"sample_every":1}),
    );
    assert_eq!(run["ticks"], 2);
    assert_eq!(run["trace"][1]["values"], json!(["00101010", "00000000"]));
    let err = tool_error(&cli.tool(
        "simulation_memory_write",
        json!({"session":b,"path":[1],"id":1,"hex_path":"../outside.hex"}),
    ));
    assert_eq!(err["code"], "path_outside_root");
    cli.finish();
}

#[test]
fn seeded_project_creation_matches_between_serial_and_parallel_servers() {
    let fixture = Fixture::new();
    let root = fixture.0.join("work");
    let dir = root.to_str().unwrap();
    let mut bytes = vec![];
    for (name, jobs) in [("serial.lrs", "1"), ("parallel.lrs", "4")] {
        let mut c = Client::start(&["--root", dir, "serve", "--jobs", jobs]);
        let mut call = |tool: &str, arguments: Value| c.data(tool, arguments);
        let created = call(
            "project_create",
            json!({"path":name,"id_seed":"example","main":"Board"}),
        );
        let session = &created["session_id"];
        assert_eq!(created["has_baseline"], false);
        assert!(!root.join(name).exists());
        let snapshot = call("project_snapshot", json!({"session":session}));
        assert_eq!(snapshot["circuits"][0]["name"], "Board");
        call("project_save", json!({"session":session}));
        call("project_close", json!({"session":session}));
        c.finish();
        bytes.push(fs::read(root.join(name)).unwrap());
    }
    assert_eq!(bytes[0], bytes[1]);
}

#[test]
fn protocol2_validates_before_dispatch_and_recovers_in_order() {
    use std::io::Write;
    let fixture = Fixture::new();
    let root = fixture.0.join("work");
    for jobs in ["1", "4"] {
        let mut cli = Client::start(&[
            "--root",
            root.to_str().unwrap(),
            "serve",
            "--protocol",
            "2",
            "--jobs",
            jobs,
        ]);
        let session =
            cli.data("project_create", json!({"path":"unpublished.lrs"}))["session_id"].clone();
        let before = cli.data("project_snapshot", json!({"session":session}));
        let versions = [
            None,
            Some(json!(1)),
            Some(json!(3)),
            Some(json!("2")),
            Some(json!(null)),
            Some(json!(2.0)),
            Some(json!(true)),
        ];
        for version in &versions {
            let mut line = json!({"tool":"project_save","arguments":{"session":session}});
            if let Some(v) = version {
                line["protocol"] = v.clone();
            }
            cli.send_raw(line);
        }
        cli.send(json!({"tool":"project_snapshot","arguments":{"session":session}}));
        for version in versions {
            let e = tool_error(&cli.read());
            assert_eq!(e["code"], "unsupported_protocol");
            assert_eq!(e["details"], json!({"expected":2,"received":version}));
        }
        assert_eq!(cli.read()["data"], before);
        for (raw, path) in [
            (
                r#"{"protocol":1,"protocol":2,"tool":"project_close","arguments":{"session":"missing"}}"#,
                "protocol",
            ),
            (
                r#"{"protocol":2,"tool":"project_save","arguments":{"session":"missing","guard":{"revision":0,"revision":1}}}"#,
                "arguments.guard.revision",
            ),
            (
                r#"{"protocol":2,"tool":"project_plan","arguments":{"session":"missing","op":{"op":"layout_circuit","pinned":[{"id":1,"id":2}]}}}"#,
                "arguments.op.pinned[0].id",
            ),
        ] {
            writeln!(cli.process.stdin.as_mut().unwrap(), "{raw}").unwrap();
            let e = tool_error(&cli.read());
            assert_eq!(e["code"], "invalid_arguments");
            assert_eq!(e["details"]["field_path"], path);
        }
        for line in [
            json!({"tool":"project_save","arguments":{"session":session},"extra":1}),
            json!({"tool":"project_save","arguments":{"session":session,"guard":[0]}}),
            json!({"tool":"project_save","arguments":{"session":session,"guard":{"revision":null}}}),
            json!({"tool":"project_save","arguments":{"session":session,"expected_sha256":"0".repeat(64)}}),
            json!({"tool":"project_patch","arguments":{"session":session,"expected_revision":0,"ops":[]}}),
            json!({"tool":"component_catalog"}),
            json!({"tool":"component_catalog","arguments":[]}),
            json!({"tool":"project_plan","arguments":["missing",[],{"op":"layout_circuit","circuit":1}]}),
            json!({"tool":"simulation_run","arguments":{"session":"missing","observe":[["e"]]}}),
            json!({"tool":"simulation_plugin_action","arguments":{"session":"missing","action":"key","id":2,"agent_id":"a"}}),
            json!({"tool":"simulation_state","arguments":{"session":"missing","watch":[{"id":1,"label":"x"}]}}),
        ] {
            cli.send(line.clone());
            assert_eq!(
                tool_error(&cli.read())["code"],
                "invalid_arguments",
                "{line}"
            );
        }
        for (tool, args, path) in [
            (
                "project_patch",
                json!({"ops":[{"op":"add_component","kind":"Pin","position":[0,{"of":{"alias":"a","id":3},"port":0}]}]}),
                "ops[0].position[1].of",
            ),
            (
                "project_plan",
                json!({"op":{"op":"layout_circuit","circuit":1,"circuit_alias":"a"}}),
                "op",
            ),
            (
                "project_patch",
                json!({"ops":[["add_circuit","C"]]}),
                "ops[0]",
            ),
            (
                "project_patch",
                json!({"ops":[{"op":"route_nets","nets":[[]]}]}),
                "ops[0].nets[0]",
            ),
            (
                "project_plan",
                json!({"op":{"op":"layout_circuit","columns":[[[1]]]}}),
                "op.columns[0][0]",
            ),
            (
                "project_plan",
                json!({"op":{"op":"layout_circuit","keep_facing":[[1]]}}),
                "op.keep_facing[0]",
            ),
            (
                "project_plan",
                json!({"op":{"op":"set_appearance","ports":[[{"id":1}]]}}),
                "op.ports[0]",
            ),
            (
                "project_plan",
                json!({"op":{"op":"auto_partition","groups":[{"components":[[1]]}]}}),
                "op.groups[0].components[0]",
            ),
            (
                "project_plan",
                json!({"op":{"op":"auto_partition","policy":{"routing":{"max_crossings":null}}}}),
                "op.policy.routing.max_crossings",
            ),
            (
                "project_plan",
                json!({"prefix_ops":[{"op":"route_nets","nets":[],"policy":[]}],"op":{"op":"layout_circuit"}}),
                "prefix_ops[0].policy",
            ),
            (
                "project_plan",
                json!({"prefix_ops":[{"op":"update_component","properties":{"label":null}}],"op":{}}),
                "prefix_ops[0].properties.label",
            ),
        ] {
            let mut args = args;
            args["session"] = "missing".into();
            let e = tool_error(&cli.tool(tool, args));
            assert_eq!(e["code"], "invalid_arguments");
            assert_eq!(e["details"]["field_path"], path, "{e}");
            assert_eq!(e["details"]["phase"], "decode");
        }
        assert_eq!(
            cli.data("project_snapshot", json!({"session":session})),
            before
        );
        assert!(!root.join("unpublished.lrs").exists());
        assert!(!root.join("unpublished.lrs.lock").exists());
        cli.finish();
    }
}

#[test]
fn protocol2_versions_suite_documents_and_checks_launch_assertions() {
    let fixture = Fixture::new();
    let root = fixture.0.join("work");
    let failure = |args: &[&str]| {
        let result = Command::new(BIN)
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(!result.status.success());
        tool_error(&serde_json::from_slice(&result.stdout).unwrap())
    };
    for version in ["1", "3", "2.0", "unknown"] {
        assert_eq!(
            failure(&["serve", "--protocol", version])["code"],
            "invalid_arguments"
        );
    }
    fs::write(
        root.join("suite.json"),
        r#"{"protocol":2,"path":"absent.lrs","cases":[],"jobs":null}"#,
    )
    .unwrap();
    let error = failure(&["sim", "test", "suite.json", "--jobs", "1"]);
    assert_eq!(error["code"], "invalid_arguments");
    assert_eq!(error["details"]["field_path"], "jobs");
    for suite in [
        json!({"path":"absent.lrs","steps":[]}),
        json!({"protocol":"2","path":"absent.lrs","cases":[]}),
    ] {
        fs::write(root.join("suite.json"), suite.to_string()).unwrap();
        let error = failure(&["sim", "test", "suite.json"]);
        assert_eq!(error["code"], "unsupported_protocol");
        assert_eq!(
            error["details"],
            json!({"expected":2,"received":suite["protocol"]})
        );
    }
}

#[test]
fn library_and_bundle_paths_are_confined_and_publication_is_explicit() {
    let f = Fixture::new();
    let work = f.0.join("work");
    let root = work.to_str().unwrap();
    let run = |args: &[&str]| {
        let output = Command::new(BIN)
            .args(["--root", root, "--library-config", "prefs.json"])
            .args(args)
            .output()
            .unwrap();
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(output.status.success(), reply["ok"], "{args:?} {reply}");
        reply
    };
    let mut project = slew_core::Project::default();
    project.main_circuit_mut().circuit.agent_ids.circuit = Some(1);
    let native = slew_file::serialize_native(&project).unwrap();
    fs::write(work.join("cell.lrs"), &native).unwrap();
    let store = work.join("libraries");
    assert_eq!(
        run(&["library", "paths"])["data"]["user_dir"],
        json!(work.canonicalize().unwrap().join("libraries"))
    );
    for changed in [true, false] {
        let r = run(&["library", "install", "cell.lrs"]);
        assert_eq!(r["data"]["changed"], changed, "{r}");
    }
    let export = ["bundle", "export", "cell.lrs", "--output", "a.lrsb"];
    let r = run(&export);
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(run(&export)["ok"], false);
    let summary = run(&["bundle", "inspect", "a.lrsb"]);
    assert_eq!(summary["data"], r["data"]["summary"]);
    let import = ["bundle", "import", "a.lrsb", "--output", "dir"];
    assert_eq!(run(&import)["ok"], true);
    assert_eq!(fs::read(work.join("dir/cell.lrs")).unwrap(), native);
    assert_eq!(run(&import)["ok"], false);
    for args in [
        &["library", "install", "../cell.lrs"][..],
        &["library", "install", "cell.lrs", "--store", "../store"],
        &["library", "remove", "cell.lrs", "--store", "../store"],
        &["bundle", "export", "cell.lrs", "--output", "../a.lrsb"],
        &["bundle", "export", "../cell.lrs", "--output", "b.lrsb"],
        &["bundle", "inspect", "../a.lrsb"],
        &["bundle", "import", "../a.lrsb", "--output", "dir"],
        &["bundle", "import", "a.lrsb", "--output", "../other"],
        &[
            "bundle",
            "import",
            "a.lrsb",
            "--output",
            "copy",
            "--dependencies",
            "global",
            "--store",
            "../other",
        ],
    ] {
        assert_eq!(run(args)["error"]["code"], "path_outside_root", "{args:?}");
    }
    for name in ["../cell.lrs", r"..\cell.lrs", "./cell.lrs", "prefs.json"] {
        assert_eq!(run(&["library", "remove", name])["ok"], false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(work.join("cell.lrs"), store.join("alias.lrs")).unwrap();
        assert_eq!(run(&["library", "remove", "alias.lrs"])["ok"], false);
        symlink(&f.0, work.join("escape")).unwrap();
        for args in [
            &["library", "install", "cell.lrs", "--store", "escape/store"][..],
            &["library", "remove", "cell.lrs", "--store", "escape"],
            &[
                "bundle",
                "export",
                "cell.lrs",
                "--output",
                "escape/out.lrsb",
            ],
            &["bundle", "inspect", "escape/out.lrsb"],
            &["bundle", "import", "a.lrsb", "--output", "escape/copy"],
        ] {
            assert_eq!(run(args)["error"]["code"], "path_outside_root", "{args:?}");
        }
    }
    assert_eq!(
        run(&["library", "remove", "cell.lrs"])["data"]["removed"],
        true
    );
    assert!(!store.join("cell.lrs").exists());
    assert_eq!(fs::read(work.join("cell.lrs")).unwrap(), native);
    let large = fs::File::create(work.join("bad.lrsb")).unwrap();
    large
        .set_len(slew_file::bundle::MAX_BUNDLE_BYTES as u64 + 1)
        .unwrap();
    assert_eq!(
        run(&["bundle", "inspect", "bad.lrsb"])["error"]["code"],
        "too_large"
    );
    fs::write(work.join("bad.lrsb"), b"LRSB").unwrap();
    assert_eq!(
        run(&["bundle", "import", "bad.lrsb", "--output", "bad"])["error"]["code"],
        "invalid_bundle"
    );
    assert!(!work.join("bad").exists());
}

#[test]
fn circuit_library_add_and_copy_store_portable_relative_hints() {
    let fixture = Fixture::new();
    let root = fixture.0.join("work");
    fs::create_dir(root.join("library")).unwrap();
    fs::create_dir(root.join("copies")).unwrap();
    let mut cli = Client::start(&["--root", root.to_str().unwrap(), "serve"]);
    let path = "library/cells.lrs";
    let library = cli.data("project_create", json!({"path":path,"main":"Cell"}));
    cli.data("project_save", json!({"session":library["session_id"]}));
    let project = cli.data("project_create", json!({"path":"board.lrs","main":"Board"}));
    let session = &project["session_id"];
    let added = cli.data(
        "project_library_add",
        json!({"session":session,"path":path}),
    );
    assert_eq!(added["library"]["path"], path);
    assert_eq!(added["library"]["fallback"], "");
    cli.data("project_save", json!({"session":session}));
    cli.data(
        "project_convert",
        json!({"session":session,"output":"copies/board.lrs"}),
    );
    for (file, hint) in [
        ("board.lrs", path),
        ("copies/board.lrs", "../library/cells.lrs"),
    ] {
        let saved = slew_file::parse_native(&fs::read(root.join(file)).unwrap()).unwrap();
        let source = &saved.circuit_libraries[0];
        assert_eq!(source.path, hint);
        assert!(source.fallback.is_empty());
    }
}

#[test]
fn parallel_library_edits_preview_guard_and_detach_without_touching_the_source() {
    let f = Fixture::new();
    let work = f.0.join("work");
    let mut cli = Client::start(&["--root", work.to_str().unwrap(), "serve", "--jobs", "3"]);
    let source =
        cli.data("project_create", json!({"path":"cells.lrs","main":"Cell"}))["session_id"].clone();
    let build = cli.data("project_patch",json!({"session":source,"ops":[
        {"op":"add_circuit","name":"Helper","alias":"h"},
        {"op":"set_circuit_visibility","circuit_alias":"h","visibility":"private"},
        {"op":"add_component","circuit":1,"kind":"Subcircuit","circuit_target_alias":"h","position":[100,100]},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[200,100],"properties":{"output":true,"label":"Y"}}
    ]}));
    let pin = &build["changes"][3]["agent_id"];
    cli.data("project_save", json!({"session":source}));
    let doc = cli.data(
        "project_create",
        json!({"path":"consumer.lrs","main":"Main"}),
    )["session_id"]
        .clone();
    let initial = cli.data("project_snapshot", json!({"session":doc}));
    assert!(
        initial.get("circuit_libraries").is_none()
            && initial["circuits"][0].get("visibility").is_none()
    );
    let opt = cli.data(
        "project_snapshot",
        json!({"session":doc,"fields":["libraries","dependencies"]}),
    );
    assert_eq!(opt["circuit_libraries"], json!([]));
    assert_eq!(opt["circuits"][0]["visibility"], "public");
    assert_eq!(opt["dependencies"], json!([]));
    for (tool, args) in [
        (
            "project_library_add",
            json!({"session":doc,"path":"cells.lrs","guard":{"unknown":0}}),
        ),
        (
            "project_library_check_updates",
            json!({"session":doc,"library_id":null}),
        ),
        (
            "project_library_update",
            json!({"session":doc,"library_id":"cells","allow_breaking":1}),
        ),
        (
            "project_library_detach",
            json!({"session":doc,"circuit":{} }),
        ),
        ("library_catalog", json!({"kind":"other"})),
        (
            "project_export_bundle",
            json!({"session":doc,"output":"test.lrsb","replace":true}),
        ),
        ("bundle_inspect", json!({"path":"missing","extra":true})),
        (
            "bundle_import",
            json!({"path":"missing","destination_dir":"a","mode":"bad"}),
        ),
    ] {
        assert_eq!(
            tool_error(&cli.tool(tool, args))["code"],
            "invalid_arguments",
            "{tool}"
        );
    }
    for (path, selection, error) in [
        ("../cells.lrs", json!([]), "path_outside_root"),
        ("cells.lrs", json!(["Helper"]), "invalid_circuit"),
    ] {
        assert_eq!(
            tool_error(&cli.tool(
                "project_library_add",
                json!({"session":doc,"path":path,"circuits":selection})
            ))["code"],
            error
        );
    }
    let catalog = cli.data("library_catalog", json!({"kind":"circuit","session":doc}));
    let export = &catalog["libraries"][0]["circuits"][0];
    assert_eq!(export["pin_count"], 1);
    assert_eq!(
        catalog["libraries"][0]["circuits"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    cli.data("simulation_open", json!({"session":doc}));
    let trial = cli.data(
        "project_library_add",
        json!({"session":doc,"path":"cells.lrs","circuits":[export["agent_id"]],"dry_run":true}),
    );
    assert_eq!(trial["projected_revision"], 1);
    assert_eq!(
        cli.data("project_snapshot", json!({"session":doc})),
        initial
    );
    cli.data("simulation_state", json!({"session":doc}));
    let added = cli.data(
        "project_library_add",
        json!({"session":doc,"path":"cells.lrs","circuits":[],"guard":{"revision":0}}),
    );
    assert_eq!(added["circuits"], trial["circuits"]);
    assert_eq!(added["revision"], 1);
    let cell = &added["circuits"][0];
    let helper = &added["circuits"][1];
    assert_eq!(helper["transitive"], true);
    assert_eq!(cell["source_circuit_agent_id"], export["agent_id"]);
    assert_eq!(
        tool_error(&cli.tool("simulation_state", json!({"session":doc})))["code"],
        "simulation_not_open"
    );
    let visibility = json!({"op":"set_circuit_visibility","owner_agent_id":cell["agent_id"],"visibility":"private"});
    let denied = tool_error(&cli.tool("project_patch", json!({"session":doc,"ops":[visibility]})));
    assert!(denied["message"].as_str().unwrap().contains("read-only"));
    cli.data("project_patch",json!({"session":doc,"ops":[
        {"op":"add_component","circuit":1,"kind":"Subcircuit","circuit_agent_id":cell["agent_id"],"position":[200,200]},
        {"op":"add_raw_wire","circuit":1,"from":[200,200],"to":[100,200]},
        {"op":"add_component","circuit":1,"kind":"Pin","position":[100,200],"properties":{"output":true}}
    ]}));
    let saved = cli.data("project_save", json!({"session":doc}));
    let guard = json!({"revision":saved["revision"],"source_sha256":saved["source_sha256"]});
    assert_eq!(
        &fs::read(work.join("consumer.lrs")).unwrap()[..6],
        b"LRS\0\0\x02"
    );
    cli.data(
        "project_patch",
        json!({"session":source,"ops":[{"op":"set_circuit_label","circuit":1,"text":"New"}]}),
    );
    cli.data("project_save", json!({"session":source}));
    let check = cli.data(
        "project_library_check_updates",
        json!({"session":doc,"library_id":"cells"}),
    );
    assert_eq!(check["libraries"][0]["status"], "update_available");
    assert_eq!(
        check["libraries"][0]["preview"]["interface_compatible"],
        true
    );
    let update = cli.data(
        "project_library_update",
        json!({"session":doc,"library_id":"cells","guard":guard}),
    );
    assert_eq!(update["preview"], check["libraries"][0]["preview"]);
    assert_eq!(
        tool_error(&cli.tool(
            "project_library_update",
            json!({"session":doc,"library_id":"cells","guard":guard})
        ))["code"],
        "conflict"
    );
    cli.data("project_patch",json!({"session":source,"ops":[{"op":"update_component","circuit":1,"agent_id":pin,"properties":{"bits":8}}]}));
    cli.data("project_save", json!({"session":source}));
    let check = cli.data("project_library_check_updates", json!({"session":doc}));
    let preview = &check["libraries"][0]["preview"];
    assert_eq!(preview["interface_compatible"], false);
    let delta = &preview["circuits"][0];
    assert_eq!(delta["changed_pins"][0]["new"]["bits"], 8);
    assert_eq!(delta["parent_contacts"][0]["width_mismatch"], true);
    cli.data("simulation_open", json!({"session":doc}));
    let err = tool_error(&cli.tool(
        "project_library_update",
        json!({"session":doc,"library_id":"cells"}),
    ));
    assert_eq!(err["code"], "breaking_library_update");
    assert_eq!(&err["details"]["preview"], preview);
    cli.data("simulation_state", json!({"session":doc}));
    let accepted = cli.data(
        "project_library_update",
        json!({"session":doc,"library_id":"cells","allow_breaking":true}),
    );
    assert_eq!(&accepted["preview"], preview);
    assert_eq!(
        tool_error(&cli.tool("simulation_state", json!({"session":doc})))["code"],
        "simulation_not_open"
    );
    fs::remove_file(work.join("cells.lrs")).unwrap();
    assert_eq!(
        cli.data("project_library_check_updates", json!({"session":doc}))["libraries"][0]["status"],
        "source_offline"
    );
    for selector in [&cell["name"], &cell["id"], &cell["agent_id"]] {
        let detached = cli.data(
            "project_library_detach",
            json!({"session":doc,"circuit":selector,"dry_run":selector!=&cell["agent_id"]}),
        );
        assert_eq!(detached["promoted_helper_ids"], json!([helper["id"]]));
        assert_eq!(detached["pruned_library_id"], "cells");
    }
    let edited = cli.data(
        "project_patch",
        json!({"session":doc,"ops":[visibility],"inspect":["diff"]}),
    );
    assert_eq!(edited["changes"][0]["visibility"], "private");
    let final_doc = cli.data("project_snapshot", json!({"session":doc}));
    assert_eq!(final_doc["circuit_libraries"], json!([]));
    assert!(
        final_doc["circuits"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["library_origin"].is_null())
    );
    cli.finish();
}

#[test]
fn transitive_wasm_hints_survive_checkout_order_updates_and_copies() {
    use slew_plugin_fixtures::{keyboard, registers};
    let mut expected = None;
    for _ in 0..2 {
        let f = Fixture::new();
        let root = f.0.join("work");
        for dir in [
            "examples/library",
            "examples/copies",
            "plugins/input",
            "plugins/course",
        ] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        let module = root.join("plugins/input/input.wasm");
        fs::write(&module, keyboard()).unwrap();
        fs::write(root.join("plugins/course/course.wasm"), registers()).unwrap();
        let mut cli = Client::start(&["--root", root.to_str().unwrap(), "serve"]);
        let lib = "examples/library/cells.lrs";
        let source = cli.data(
            "project_create",
            json!({"path":lib,"main":"Cell","id_seed":"cells"}),
        )["session_id"]
            .clone();
        let hint = "../plugins/input/input.wasm";
        let dep = json!({"plugin":"org.slew.input","version":"1.0.0","path":hint,"fallback":""});
        let mut upstream = dep.clone();
        upstream["path"] = format!("../{hint}").into();
        cli.data("project_patch",json!({"session":source,"ops":[
            {"op":"add_circuit","name":"Helper","alias":"h"},
            {"op":"set_circuit_visibility","circuit_alias":"h","visibility":"private"},
            {"op":"add_component","circuit":1,"kind":"Subcircuit","circuit_target_alias":"h","position":[100,100]},
            {"op":"add_plugin","circuit_alias":"h","tool":"keyboard","position":[0,0],"source":upstream},
            {"op":"add_circuit","name":"Unused","alias":"u"},
            {"op":"set_circuit_visibility","circuit_alias":"u","visibility":"private"},
            {"op":"add_plugin","circuit_alias":"u","tool":"register-file","position":[0,0],
             "source":{"plugin":"org.slew.course","version":"1.0.0","path":"../../plugins/course/course.wasm"}}
        ]}));
        cli.data("project_save", json!({"session":source}));
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("examples/library"), root.join("linked")).unwrap();
        let path = if cfg!(unix) { "linked/cells.lrs" } else { lib };
        for i in 0..2 {
            let board = format!("examples/board{i}.lrs");
            let doc = cli.data(
                "project_create",
                json!({"path":board,"main":"Board","id_seed":"test"}),
            )["session_id"]
                .clone();
            let place = json!({"session":doc,"ops":[{"op":"add_plugin","circuit":1,"position":[0,0],"source":dep,"tool":"keyboard"}]});
            if i == 1 {
                cli.data("project_patch", place.clone());
            }
            let request = json!({"session":doc,"path":path,"circuits":["Cell"]});
            let added = cli.data("project_library_add", request);
            let id = &added["library"]["id"];
            assert_eq!(added["circuits"].as_array().unwrap().len(), 2);
            for c in added["circuits"].as_array().unwrap() {
                assert_eq!(
                    added["import_ids"][id.as_str().unwrap()]
                        [c["source_circuit_agent_id"].as_str().unwrap()],
                    c["id"]
                );
            }
            assert_eq!(added["registered_plugins"].as_array().unwrap().len(), 1 - i);
            if i == 0 {
                cli.data("project_patch", place);
            }
            cli.data("project_patch",json!({"session":source,"ops":[{"op":"add_component","circuit":1,"kind":"Text","position":[i*100,400],"properties":{"text":"Changed"}}]}));
            cli.data("project_save", json!({"session":source}));
            cli.data(
                "project_library_update",
                json!({"session":doc,"library_id":id}),
            );
            let snap = cli.data("project_snapshot", json!({"session":doc}));
            assert_eq!(snap["plugin_sources"], json!([dep]));
            assert_eq!(
                expected.get_or_insert_with(|| snap["plugin_sources"].clone()),
                &snap["plugin_sources"]
            );
            cli.data("project_save", json!({"session":doc}));
            let copy = format!("examples/copies/board{i}.lrs");
            cli.data("project_convert", json!({"session":doc,"output":copy}));
            let reopen = cli.data("project_open", json!({"path":copy}));
            let copy = cli.data("project_snapshot", json!({"session":reopen["session_id"]}));
            assert_eq!(copy["plugin_sources"], json!([upstream]));
            assert!(
                copy["circuits"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .flat_map(|c| c["components"].as_array().unwrap())
                    .all(|c| c.get("plugin_error").is_none())
            );
        }
        let doc = cli.data("project_create", json!({"path":"examples/conflict.lrs"}))["session_id"]
            .clone();
        let request = json!({"session":doc,"path":path});
        let initial = cli.data("project_snapshot", json!({"session":doc}));
        let original = slew_plugin::Plugin::load(keyboard())
            .unwrap()
            .manifest()
            .clone();
        for mode in ["version", "tool", "identity"] {
            let mut manifest = original.clone();
            match mode {
                "version" => manifest.version = "2.0.0".into(),
                "tool" => manifest.tools[0].name = "Other".into(),
                _ => manifest.id = "org.example.other".into(),
            }
            fs::write(&module, slew_plugin_fixtures::Fixture::new(manifest).wasm()).unwrap();
            assert_eq!(
                tool_error(&cli.tool("project_library_add", request.clone()))["code"],
                "plugin_unavailable"
            );
            assert_eq!(
                cli.data("project_snapshot", json!({"session":doc})),
                initial
            );
        }
        #[cfg(unix)]
        {
            let outside = f.0.join("outside.wasm");
            fs::write(&outside, keyboard()).unwrap();
            fs::remove_file(&module).unwrap();
            std::os::unix::fs::symlink(outside, &module).unwrap();
            assert_eq!(
                tool_error(&cli.tool("project_library_add", request))["code"],
                "path_outside_root"
            );
        }
        cli.finish();
    }
}
