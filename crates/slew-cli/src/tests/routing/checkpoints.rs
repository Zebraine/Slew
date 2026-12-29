use super::{Board, fs, json};
use crate::memory::{Category, MIB};

#[test]
fn restore_reverts_edits_without_reviving_revisions_ids_or_runtime() {
    let mut b = Board::new();
    b.patch(
        json!([
            {"op":"add_component","kind":"Pin","position":[0,0],"circuit":1},
            {"op":"add_component","kind":"NOT Gate","position":[200,0],"circuit":1},
            {"op":"connect_ports","circuit":1,"from":{"id":1,"port":0},"to":{"id":2,"port":"in0"}}
        ]),
        false,
    )
    .unwrap();
    b.call("project_save", json!({})).unwrap();
    let before = b.snapshot();
    let saved = b
        .call("project_checkpoint", json!({"label":"before cut"}))
        .unwrap();
    assert_eq!(saved["checkpoint_id"], "doc-ckpt-1");
    assert_eq!(saved["saved_revision"], before["revision"]);
    assert_eq!(saved["checkpoints"], 1);
    assert_eq!(saved["label"], "before cut");
    assert_eq!(b.snapshot(), before);
    let page = b
        .call("project_metrics", json!({"circuit":1,"net_limit":1}))
        .unwrap();
    let cursor = page["circuits"][0]["next_cursor"].as_str().unwrap();
    let cut = json!({"op":"extract_subcircuit","circuit":1,"components":[{"id":2}],"name":"Cell","appearance":{}});
    let plan = b.call("project_plan", json!({"op":cut})).unwrap();
    assert!(plan["resolved_op"].is_object());
    let add = json!([{"op":"add_component","kind":"Probe","position":[500,0],"circuit":1}]);
    let probe = b.patch(add.clone(), false).unwrap()["changes"][0].clone();
    b.patch(json!([
        {"op":"move_component","id":probe["id"],"circuit":1,"position":[400,0]},
        {"op":"connect_ports","circuit":1,"from":{"id":2,"port":"out"},"to":{"id":probe["id"],"port":0}}
    ]),false).unwrap();
    let edited = b.patch(json!([cut]), false).unwrap();
    assert_eq!(b.snapshot()["circuits"].as_array().unwrap().len(), 2);
    b.call("simulation_open", json!({})).unwrap();
    let runtime = b.call("simulation_checkpoint", json!({})).unwrap();
    let restore = json!({"checkpoint_id":saved["checkpoint_id"]});
    for (args, code) in [
        (
            json!({"checkpoint_id":"missing","guard":{"revision":before["revision"]}}),
            "conflict",
        ),
        (json!({"checkpoint_id":"missing"}), "invalid_checkpoint"),
        (
            json!({"checkpoint_id":saved["checkpoint_id"],"guard":{"source_sha256":"0".repeat(64)}}),
            "conflict",
        ),
        (
            json!({"checkpoint_id":saved["checkpoint_id"],"guard":{"destination_sha256":saved["source_sha256"]}}),
            "invalid_arguments",
        ),
    ] {
        assert_eq!(b.call("project_restore", args).unwrap_err().code, code);
    }
    let sim_restore = json!({"checkpoint":runtime["checkpoint_id"]});
    b.call("simulation_restore", sim_restore.clone()).unwrap();
    let mut guarded = restore.clone();
    guarded["guard"] =
        json!({"revision":edited["revision"],"source_sha256":before["source_sha256"]});
    let result = b.call("project_restore", guarded).unwrap();
    assert_eq!(result["revision"], edited["revision"].as_u64().unwrap() + 1);
    assert_eq!(result["saved_revision"], saved["revision"]);
    assert_eq!(result["restored"], true);
    assert_eq!(result["dirty"], false);
    let mut expected = before.clone();
    expected["revision"] = result["revision"].clone();
    assert_eq!(b.snapshot(), expected);
    assert_eq!(
        b.call("simulation_state", json!({})).unwrap_err().code,
        "simulation_not_open"
    );
    assert_eq!(
        b.call("simulation_restore", sim_restore).unwrap_err().code,
        "invalid_checkpoint"
    );
    assert_eq!(
        b.call("project_metrics", json!({"circuit":1,"net_cursor":cursor}))
            .unwrap_err()
            .code,
        "invalid_arguments"
    );
    assert_eq!(
        b.patch(json!([plan["resolved_op"]]), false)
            .unwrap_err()
            .code,
        "conflict"
    );
    assert_eq!(
        b.call(
            "project_patch",
            json!({"guard":{"revision":before["revision"]},"ops":add})
        )
        .unwrap_err()
        .code,
        "conflict"
    );
    let again = b.call("project_restore", restore).unwrap();
    assert_eq!(again["revision"], result["revision"].as_u64().unwrap() + 1);
    let replacement = b.patch(add, false).unwrap();
    assert_ne!(replacement["changes"][0]["agent_id"], probe["agent_id"]);
}

#[test]
fn checkpoint_dirty_state_follows_current_publication() {
    let mut b = Board::new();
    let empty = b.call("project_checkpoint", json!({})).unwrap();
    let restore = |id: &str| json!({"checkpoint_id":id});
    let initial = b.call("project_restore", restore("doc-ckpt-1")).unwrap();
    assert_eq!(initial["dirty"], true);
    assert!(initial.get("source_sha256").is_none());
    b.call("project_save", json!({})).unwrap();
    let clean = b.call("project_checkpoint", json!({})).unwrap();
    assert_eq!(clean["dirty"], false);
    b.patch(json!([{"op":"add_circuit","name":"New"}]), false)
        .unwrap();
    let dirty = b.call("project_checkpoint", json!({})).unwrap();
    assert_eq!(dirty["dirty"], true);
    let published = b.call("project_save", json!({})).unwrap();
    let disk = fs::read(b.dir.0.join("board.lrs")).unwrap();
    for (id, changed) in [
        ("doc-ckpt-2", true),
        ("doc-ckpt-3", false),
        ("doc-ckpt-1", true),
    ] {
        let result = b.call("project_restore", restore(id)).unwrap();
        assert_eq!(result["dirty"], changed);
        assert_eq!(result["source_sha256"], published["source_sha256"]);
        assert_eq!(result["circuits"], if changed { 1 } else { 2 });
    }
    assert_eq!(fs::read(b.dir.0.join("board.lrs")).unwrap(), disk);
    let list = b.call("project_checkpoints", json!({})).unwrap();
    assert_eq!(list["count"], 3);
    for (i, saved) in [empty, clean, dirty].iter().enumerate() {
        let row = &list["checkpoints"][i];
        assert!(row.get("label").is_none());
        for key in [
            "checkpoint_id",
            "saved_revision",
            "bytes",
            "main",
            "circuits",
        ] {
            assert_eq!(row[key], saved[key]);
        }
    }
}

#[test]
fn document_checkpoint_budget_and_close_release() {
    let mut b = Board::with_limit(Some(1));
    for (tool, args) in [
        ("project_checkpoint", json!({"label":"界".repeat(129)})),
        ("project_checkpoint", json!({"label":null})),
        ("project_checkpoints", json!({"extra":1})),
        ("project_restore", json!({"checkpoint_id":"x","guard":null})),
        (
            "project_restore",
            json!({"checkpoint_id":"x","guard":{"revision":null}}),
        ),
        (
            "project_restore",
            json!({"checkpoint_id":"x","guard":{"extra":1}}),
        ),
    ] {
        assert_eq!(b.call(tool, args).unwrap_err().code, "invalid_arguments");
    }
    let memory = b.service.cache.memory.clone();
    let mut bytes = 0;
    for i in 1..=32 {
        let reply = b
            .call("project_checkpoint", json!({"label":"界".repeat(128)}))
            .unwrap();
        assert_eq!(reply["checkpoint_id"], format!("doc-ckpt-{i}"));
        bytes += reply["bytes"].as_u64().unwrap();
    }
    let list = b.call("project_checkpoints", json!({})).unwrap();
    let err = b.call("project_checkpoint", json!({})).unwrap_err();
    assert_eq!(err.code, "resource_limit");
    assert_eq!(err.details["max_checkpoints"], 32);
    assert_eq!(err.details["bytes"], bytes);
    assert_eq!(list["total_bytes"], bytes);
    assert_eq!(b.call("project_checkpoints", json!({})).unwrap(), list);
    let error = memory.try_reserve(MIB, Category::Batch).err().unwrap();
    assert_eq!(error.details["breakdown"]["checkpoints"], bytes);
    b.call("project_close", json!({})).unwrap();
    assert_eq!(
        b.call("project_checkpoints", json!({})).unwrap_err().code,
        "unknown_session"
    );
    memory.try_reserve(MIB, Category::Batch).unwrap();
}

#[test]
fn document_byte_limit_is_atomic_before_count_limit() {
    let mut b = Board::new();
    let ops: Vec<_> = (0..24).map(|x| json!({"op":"add_component","kind":"Pin","circuit":1,"position":[x*100,0],"properties":{"label":"x".repeat(65536)}})).collect();
    b.patch(ops.into(), false).unwrap();
    b.call("project_save", json!({})).unwrap();
    let first = b.call("project_checkpoint", json!({})).unwrap();
    let bytes = first["bytes"].as_u64().unwrap();
    let limit = (64 * MIB) as u64;
    let count = limit / bytes;
    assert!((1..32).contains(&count));
    for _ in 1..count {
        b.call("project_checkpoint", json!({})).unwrap();
    }
    let err = b.call("project_checkpoint", json!({})).unwrap_err();
    assert_eq!(err.code, "resource_limit");
    assert_eq!(err.details["max_bytes"], limit);
    assert_eq!(err.details["requested_bytes"], bytes);
    let list = b.call("project_checkpoints", json!({})).unwrap();
    assert_eq!(list["count"], count);
    assert_eq!(list["total_bytes"], count * bytes);
    assert_eq!(
        b.call("project_restore", json!({"checkpoint_id":"doc-ckpt-1"}))
            .unwrap()["dirty"],
        false
    );
}
