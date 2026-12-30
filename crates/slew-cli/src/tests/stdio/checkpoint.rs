use super::{Client, action_project::register_file, memory_project::native};
use serde_json::{Value, json};
use slew_core::{Component, Kind, MemoryInterface, Point};
use std::fs;

#[test]
fn replay_and_branch_register_ram_and_opaque_wasm_state() {
    let (_modules, mut project) = register_file();
    let c = &mut project.main_circuit_mut().circuit;
    let mut register = Component::new(Kind::Register, Point::new(600, 200));
    register.bits = 1;
    let ports = register.ports();
    let reg = c.add_component(register);
    let pin = c.add_component(Component::new(Kind::Pin, ports[1]));
    c.add_component(Component::new(Kind::Clock, ports[2]));
    let mut ram = Component::new(Kind::Ram, Point::new(900, 200));
    ram.memory.interface = MemoryInterface::Separate;
    let memory = c.add_component(ram);
    let path =
        std::env::temp_dir().join(format!("checkpoint-{:016x}.lrs", getrandom::u64().unwrap()));
    fs::write(&path, native(project)).unwrap();

    for jobs in ["1", "4"] {
        let mut client = Client::start(&["serve", "--jobs", jobs]);
        let mut call = |tool: &str, args: Value| client.data(tool, args);
        let parent = call("project_open", json!({"path":path}))["session_id"].clone();
        let args = json!({"session":parent});
        let opened = call("simulation_open", json!({"session":parent}));
        assert_eq!(opened["created"], true);
        let write = |session: &Value, value: &str| json!({"session":session,"id":1,"action":"write","argument":format!("1 {value}")});
        call("simulation_reset", args.clone());
        call("simulation_plugin_action", write(&parent, "ABC"));
        call(
            "simulation_memory_write",
            json!({"session":parent,"id":memory,"words":[12,34]}),
        );
        call(
            "simulation_set_input",
            json!({"session":parent,"id":pin,"value":1}),
        );
        call("simulation_tick", args.clone());
        let baseline = call("simulation_state", args.clone());
        let stored = |state: &Value| {
            state["components"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["id"] == reg)
                .unwrap()["value"]["number"]
                .clone()
        };
        assert_eq!(stored(&baseline), 1);
        let saved = call(
            "simulation_checkpoint",
            json!({"session":parent,"label":"one"}),
        );
        assert_eq!(saved["ticks"], 1);
        assert_eq!(saved["steps"], baseline["steps"]);
        for field in ["mode", "engine", "wasm_engine", "fallback_reason"] {
            assert!(saved.get(field).is_none());
        }
        assert_eq!(saved["label"], "one");
        let selection = json!({"session":parent,"checkpoint":saved["checkpoint_id"]});
        call(
            "simulation_set_input",
            json!({"session":parent,"id":pin,"value":0}),
        );
        call("simulation_run", json!({"session":parent,"ticks":2}));
        let linear = call("simulation_state", args.clone());
        assert_eq!(stored(&linear), 0);
        call("simulation_plugin_action", write(&parent, "F00"));
        call(
            "simulation_memory_write",
            json!({"session":parent,"id":memory,"clear":true}),
        );
        let child = call("simulation_fork", selection.clone());
        assert_eq!(child["parent_session_id"], parent);
        assert_eq!(child["checkpoint_id"], saved["checkpoint_id"]);
        assert_eq!(child["ticks"], 1);
        let branch = &child["session_id"];
        assert_ne!(*branch, parent);
        let read = |session: &Value| json!({"session":session,"id":memory,"count":2});
        assert_eq!(
            call("simulation_memory_read", read(branch))["words"],
            json!([12, 34])
        );
        assert_eq!(
            call("simulation_memory_read", read(&parent))["words"],
            json!([0, 0])
        );
        let state = call("simulation_state", json!({"session":branch}));
        assert_eq!(state["probes"][0]["value"]["number"], 0xabc);
        assert_eq!(stored(&state), 1);
        call("simulation_plugin_action", write(branch, "1234"));
        call(
            "simulation_memory_write",
            json!({"session":branch,"id":memory,"words":[55]}),
        );
        assert_eq!(
            call("simulation_state", args.clone())["probes"][0]["value"]["number"],
            0xf00
        );
        for _ in 0..2 {
            assert_eq!(
                call("simulation_restore", selection.clone())["restored"],
                true
            );
            assert_eq!(call("simulation_state", args.clone()), baseline);
            assert_eq!(
                call("simulation_memory_read", read(&parent))["words"],
                json!([12, 34])
            );
            call(
                "simulation_set_input",
                json!({"session":parent,"id":pin,"value":0}),
            );
            call("simulation_run", json!({"session":parent,"ticks":2}));
            assert_eq!(call("simulation_state", args.clone()), linear);
        }
        assert_eq!(
            call("simulation_memory_read", read(branch))["words"],
            json!([55, 34])
        );
        assert_eq!(
            call("simulation_state", json!({"session":branch}))["probes"][0]["value"]["number"],
            0x1234
        );
        client.finish();
    }
    fs::remove_file(path).unwrap();
}
