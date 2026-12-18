use super::*;

#[test]
fn private_cache_is_a_host_startup_option_only() {
    let root = std::env::current_dir().unwrap();
    let root = root.to_str().unwrap();
    for args in [
        ["--root", root, "--wasm-cache", root, "serve"],
        ["--wasm-cache", root, "--root", root, "serve"],
    ] {
        let matches = cli_app::app()
            .no_binary_name(true)
            .try_get_matches_from(args)
            .unwrap();
        assert!(host(&matches).is_ok());
    }
    for path in ["", "relative", "/tmp/../other"] {
        if let Ok(matches) =
            cli_app::app().try_get_matches_from(["logisim-cli", "--wasm-cache", path, "serve"])
        {
            assert_eq!(host(&matches).err().unwrap().code, "invalid_arguments");
        }
    }
    assert!(
        Request::from_json(serde_json::json!({
            "tool":"simulation_open","arguments":{"session":"a","wasm_cache":"/tmp"}
        }))
        .is_err()
    );
}

#[test]
fn memory_is_controlled_only_at_startup() {
    for limit in ["0", "-1", "16385", "1.2", ""] {
        assert!(
            cli_app::app()
                .try_get_matches_from(["logisim-cli", "--memory-limit-mib", limit, "serve"])
                .is_err()
        );
    }
    for tool in ["project_open", "simulation_open", "simulation_test"] {
        let mut args = match tool {
            "project_open" => serde_json::json!({"path":"test.lrs"}),
            "simulation_test" => serde_json::json!({"session":"a","steps":[{"reset":{}}]}),
            _ => serde_json::json!({"session":"a"}),
        };
        args["memory_limit_mib"] = 1.into();
        assert!(Request::from_json(serde_json::json!({"tool":tool,"arguments":args})).is_err());
    }
}
