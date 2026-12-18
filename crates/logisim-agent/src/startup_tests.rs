use super::*;

#[test]
fn private_cache_is_a_host_startup_option_only() {
    let root = std::env::current_dir().unwrap().into_os_string();
    for args in [
        vec![
            "--root".into(),
            root.clone(),
            "--wasm-cache".into(),
            root.clone(),
            "mcp".into(),
        ],
        vec![
            "--wasm-cache".into(),
            root.clone(),
            "--root".into(),
            root,
            "cli".into(),
        ],
    ] {
        let (_, rest) = startup(&args).unwrap();
        assert_eq!(rest.len(), 1);
    }
    for path in ["", "relative", "/tmp/../other"] {
        let args = ["--wasm-cache".into(), path.into(), "cli".into()];
        assert_eq!(startup(&args).err().unwrap().code, "invalid_arguments");
    }
    assert!(
        Request::from_json(serde_json::json!({
            "tool":"simulation_open","arguments":{"session":"a","wasm_cache":"/tmp"}
        }))
        .is_err()
    );
}
