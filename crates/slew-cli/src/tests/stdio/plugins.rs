use super::identity::{assert_equivalent_circuits, assert_equivalent_files, disk_hash};
use super::{Client, tool_error};
use serde_json::{Value, json};
use std::{fs, path::Path};

#[test]
fn plugin_instance_lifecycle_matches_on_serial_and_parallel_servers() {
    let dir = std::env::temp_dir().join(format!(
        "plugin-transports-{:016x}",
        getrandom::u64().unwrap()
    ));
    fs::create_dir(&dir).unwrap();
    let root = dir.to_str().unwrap();
    let source = r#"<project source="logisim-rs-plugin-v1" version="1.0"><main name="top"/><circuit name="top"/></project>"#;
    let setup =
        json!({"plugin":"org.slew.input","version":"1.0.0","path":"input.wasm","fallback":""});
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/input/input.wasm"),
        dir.join("input.wasm"),
    )
    .unwrap();
    fs::write(dir.join("cli.circ"), source).unwrap();
    fs::write(dir.join("parallel.circ"), source).unwrap();
    let mut cli = Client::start(&["--root", root, "serve"]);
    let mut parallel = Client::start(&["--root", root, "serve", "--jobs", "4"]);
    let open = |cli: &mut Client, parallel: &mut Client| {
        cli.send(json!({"tool":"project_open","arguments":{"path":"cli.circ"}}));
        let a = cli.read();
        let b = parallel.tool("project_open", json!({"path":"parallel.circ"}));
        assert_eq!(a["data"]["source_sha256"], disk_hash(&dir.join("cli.circ")));
        assert_eq!(
            b["data"]["source_sha256"],
            disk_hash(&dir.join("parallel.circ"))
        );
        (
            a["data"]["session_id"].clone(),
            b["data"]["session_id"].clone(),
        )
    };
    let (mut ca, mut mb) = open(&mut cli, &mut parallel);
    let patch =
        |cli: &mut Client, parallel: &mut Client, ca: &Value, mb: &Value, ops: Value, ok: bool| {
            let a = cli.tool(
                "project_patch",
                json!({"session":ca,"ops":ops,"dry_run":false}),
            );
            let b = parallel.tool(
                "project_patch",
                json!({"session":mb,"ops":ops,"dry_run":false}),
            );
            assert_eq!(a["ok"], ok, "{a}");
            assert_eq!(b["ok"], ok, "{b}");
            if ok {
                super::identity::assert_equivalent_changes(
                    &a["data"]["changes"],
                    &b["data"]["changes"],
                );
            } else {
                assert_eq!(a["error"], tool_error(&b));
            }
            a
        };
    let snapshot = |cli: &mut Client, parallel: &mut Client, ca: &Value, mb: &Value| {
        cli.send(json!({"tool":"project_snapshot","arguments":{"session":ca}}));
        let a = cli.read();
        let b = parallel.tool("project_snapshot", json!({"session":mb}));
        let parallel_data = &b["data"];
        assert_equivalent_circuits(&a["data"]["circuits"], &parallel_data["circuits"]);
        assert_eq!(a["data"]["plugin_sources"], parallel_data["plugin_sources"]);
        assert_eq!(a["data"]["source_sha256"], disk_hash(&dir.join("cli.circ")));
        assert_eq!(
            parallel_data["source_sha256"],
            disk_hash(&dir.join("parallel.circ"))
        );
        a["data"].clone()
    };
    let save = |cli: &mut Client, parallel: &mut Client, ca: &Value, mb: &Value, sha: &Value| {
        let parallel_sha = disk_hash(&dir.join("parallel.circ"));
        cli.send(
            json!({"tool":"project_save","arguments":{"session":ca,"guard":{"source_sha256":sha}}}),
        );
        let a = cli.read();
        let b = parallel.tool(
            "project_save",
            json!({"session":mb,"guard":{"source_sha256":parallel_sha}}),
        );
        assert_eq!(a["data"]["saved"], true);
        assert_eq!(b["ok"], true);
        assert_eq!(a["data"]["source_sha256"], disk_hash(&dir.join("cli.circ")));
        assert_eq!(
            b["data"]["source_sha256"],
            disk_hash(&dir.join("parallel.circ"))
        );
        assert_equivalent_files(&dir.join("cli.circ"), &dir.join("parallel.circ"));
        a["data"]["source_sha256"].clone()
    };
    let added = patch(
        &mut cli,
        &mut parallel,
        &ca,
        &mb,
        json!([{"op":"add_plugin","source":setup,"position":[40,50],"circuit":1,"tool":"keyboard"}]),
        true,
    );
    let id = &added["data"]["changes"][0]["id"];
    let err = patch(
        &mut cli,
        &mut parallel,
        &ca,
        &mb,
        json!([{"op":"update_plugin","id":id,"properties":{"capacity":"0"}}]),
        false,
    );
    assert_eq!(err["error"]["code"], "invalid_property");
    patch(
        &mut cli,
        &mut parallel,
        &ca,
        &mb,
        json!([{"op":"update_plugin","id":id,"properties":{"capacity":"8"},"label":"Keyboard A"},
        {"op":"move_component","id":id,"position":[150,200]}]),
        true,
    );
    let pre = snapshot(&mut cli, &mut parallel, &ca, &mb);
    let sha = save(&mut cli, &mut parallel, &ca, &mb, &pre["source_sha256"]);
    for name in ["cli.circ.bak", "parallel.circ.bak"] {
        assert_eq!(fs::read(dir.join(name)).unwrap(), source.as_bytes());
    }
    cli.send(json!({"tool":"project_close","arguments":{"session":ca}}));
    assert_eq!(cli.read()["data"]["closed"], true);
    assert_eq!(
        parallel.tool("project_close", json!({"session":mb}))["ok"],
        true
    );
    (ca, mb) = open(&mut cli, &mut parallel);
    let post = snapshot(&mut cli, &mut parallel, &ca, &mb);
    assert_eq!(post["source_sha256"], sha);
    assert_eq!(post["plugin_sources"], json!([setup]));
    let c = &post["circuits"][0]["components"][0];
    assert_eq!(c["position"], json!([150, 200]));
    assert_eq!(c["label"], "Keyboard A");
    assert_eq!(c["plugin"]["properties"]["capacity"], "8");
    assert_eq!(c["tool"]["id"], "keyboard");
    let saved_bytes = ["cli.circ", "parallel.circ"].map(|name| fs::read(dir.join(name)).unwrap());
    patch(
        &mut cli,
        &mut parallel,
        &ca,
        &mb,
        json!([{"op":"remove_component","id":c["id"],"circuit":1}]),
        true,
    );
    save(&mut cli, &mut parallel, &ca, &mb, &sha);
    let removed = snapshot(&mut cli, &mut parallel, &ca, &mb);
    assert_eq!(removed["circuits"][0]["components"], json!([]));
    assert_eq!(removed["plugin_sources"], json!([setup]));
    for (name, expected) in ["cli.circ.bak", "parallel.circ.bak"]
        .into_iter()
        .zip(saved_bytes)
    {
        assert_eq!(fs::read(dir.join(name)).unwrap(), expected);
    }
    cli.finish();
    parallel.finish();
    fs::remove_dir_all(dir).unwrap();
}
