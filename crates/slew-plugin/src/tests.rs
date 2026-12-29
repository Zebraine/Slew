use super::*;
use slew_plugin_api::*;
fn wasm(response: &Response, abi: u32, call: &str) -> Vec<u8> {
    wasm_entry(response, abi, ABI_ENTRY, call)
}

fn wasm_entry(response: &Response, abi: u32, entry: &str, call: &str) -> Vec<u8> {
    let json = serde_json::to_vec(response).unwrap();
    let data = json
        .iter()
        .map(|b| format!("\\{b:02x}"))
        .collect::<String>();
    let packed = ((json.len() as u64) << 32) | 4096;
    wat::parse_str(format!(
        r#"(module
        (memory (export "memory") 1)
        (data (i32.const 4096) "{data}")
        (func (export "{entry}") (result i32) i32.const {abi})
        (func (export "slew_buffer") (param i32) (result i32) i32.const 0)
        (func (export "slew_call") (param i32) (result i64) {call} i64.const {packed})
    )"#
    ))
    .unwrap()
}
fn manifest() -> Manifest {
    Manifest {
        abi: 5,
        id: "test.example".into(),
        version: "1.0".into(),
        name: "Test".into(),
        tools: vec![Tool {
            id: "custom-tool".into(),
            name: "Custom".into(),
            bounds: [[-20, -20], [20, 20]],
            ports: vec![],
            graphics: vec![],
            properties: vec![],
            actions: vec![],
        }],
    }
}
#[test]
fn bundle_checks_every_instance_and_requires_matching_abi_and_identity() {
    use store::validate_bundled_wasm;
    let m = manifest();
    let saved = m.components();
    let bytes = wasm(&Response::Manifest(m.clone()), ABI_VERSION, "");
    validate_bundled_wasm(&saved, &m.id, &m.version, &bytes).unwrap();
    let mut changed = saved[0].clone();
    changed.tool.name.push('!');
    assert!(validate_bundled_wasm([&saved[0], &changed], &m.id, &m.version, &bytes).is_err());
    assert!(validate_bundled_wasm([], "other", &m.version, &bytes).is_err());
    assert!(validate_bundled_wasm([], &m.id, "other", &bytes).is_err());
    let bad = wasm(&Response::Manifest(m.clone()), 4, "");
    assert!(validate_bundled_wasm([], &m.id, &m.version, &bad).is_err());
}

#[test]
fn requires_exactly_one_matching_abi_entry_before_start() {
    let m = Response::Manifest(manifest());
    for name in [
        "slew_abi",
        "slew_abi4_wasmtime",
        "slew_abi4_other",
        "slew_abi4_both",
    ] {
        assert!(admission::validate(&wasm_entry(&m, 4, name, "")).is_err());
    }
    for abi in [1, 2, 3, 4, 6] {
        assert!(
            Plugin::load(&wasm(&m, abi, ""))
                .err()
                .unwrap()
                .contains("Unsupported plugin ABI")
        );
    }
    let ambiguous = wat::parse_str(
        r#"(module
        (func (export "slew_abi") (export "slew_abi5") (result i32) i32.const 5)
        (func $stop unreachable) (start $stop))"#,
    )
    .unwrap();
    assert!(
        Plugin::load(&ambiguous)
            .err()
            .unwrap()
            .contains("Expected only")
    );
}

#[test]
fn admission_rejects_malformed_binaries_and_disabled_proposals() {
    let module = |extra: &str| {
        wat::parse_str(format!(
            r#"(module {extra} (func (export "{ABI_ENTRY}") (result i32) i32.const {ABI_VERSION}))"#
        ))
        .unwrap()
    };
    let valid = module("(memory 1) (table 1 funcref)");
    assert!(admission::validate(&valid).is_ok());
    for end in [0, 3, 7, valid.len() - 1] {
        assert!(admission::validate(&valid[..end]).is_err());
    }
    let mut oversized = valid.clone();
    oversized.resize(MAX_MODULE + 1, 0);
    assert!(Plugin::load(&oversized).err().unwrap().contains("4 MiB"));
    for extra in [
        "(func (result i32) i64.const 0)",
        "(func call 999)",
        "(func (export \"duplicate\")) (func (export \"duplicate\"))",
        "(import \"env\" \"host\" (func))",
        "(import \"wasi_snapshot_preview1\" \"memory\" (memory 1))",
        "(memory 1) (memory 1)",
        "(table 1 funcref) (table 1 funcref)",
        "(memory 257)",
        "(table 10001 funcref)",
        "(memory i64 1)",
        "(memory 1 1 shared)",
        "(func v128.const i32x4 0 0 0 0 drop)",
        "(func ref.null extern drop)",
        "(type (struct (field i32)))",
        "(func return_call 0)",
        "(tag (param i32))",
    ] {
        assert!(admission::validate(&module(extra)).is_err(), "{extra}");
    }
}

#[test]
fn growth_reaches_the_limit_then_traps_and_bounds_remain_checked() {
    let m = Response::Manifest(manifest());
    let grow = "i32.const 255 memory.grow drop i32.const 16777215 i32.const 1 i32.store8";
    let cache = crate::module_cache::ModuleMemoryCache::default();
    let bytes = wasm(&m, ABI_VERSION, grow);
    cache.load_compact(&bytes).unwrap();
    // The same cache must not reuse a compact compilation for the default policy.
    assert_eq!(
        cache.load(&bytes, None).unwrap().1,
        crate::module_cache::Outcome::Miss
    );
    assert_eq!(
        cache.load(&bytes, None).unwrap().1,
        crate::module_cache::Outcome::RamHit
    );
    for violation in [
        "i32.const 1 memory.grow drop",
        "i32.const 16777216 i32.load8_u drop",
    ] {
        let bytes = wasm(&m, ABI_VERSION, &format!("{grow} {violation}"));
        assert!(Plugin::load(&bytes).is_err());
        assert!(cache.load_compact(&bytes).is_err());
    }
}

#[test]
fn handshake_definition_identity_duplicates_and_imports_are_checked() {
    let m = manifest();
    let bytes = wasm(&Response::Manifest(m.clone()), ABI_VERSION, "");
    let mut registry = Registry::default();
    registry.load(&bytes).unwrap();
    assert!(registry.load(&bytes).is_err());
    registry.instantiate(&m.components()[0]).unwrap();
    let mut wrong = m.components()[0].clone();
    wrong.tool.bounds[1][0] = 30;
    assert!(registry.instantiate(&wrong).is_err());
    wrong = m.components()[0].clone();
    wrong.version = "2".into();
    assert!(registry.instantiate(&wrong).is_err());
    assert!(Plugin::load(&wasm(&Response::Manifest(m), 2, "")).is_err());
    let imports = wat::parse_str(r#"(module (import "env" "run" (func)))"#).unwrap();
    assert!(Plugin::load(&imports).is_err());
}
#[test]
fn runaway_code_invalid_memory_and_oversized_messages_fail_boundedly() {
    let response = Response::Manifest(manifest());
    assert!(Plugin::load(&wasm(&response, ABI_VERSION, "(loop $forever br $forever)")).is_err());
    assert!(Plugin::load(&wasm(&response, ABI_VERSION, "unreachable")).is_err());
    let mut bytes = wasm(&response, ABI_VERSION, "");
    bytes[0] = 1;
    assert!(Plugin::load(&bytes).is_err());
    assert!(Plugin::load(&vec![0; MAX_MODULE + 1]).is_err());
    let invalid = wat::parse_str(
        r#"(module (memory (export "memory") 1)
        (func (export "slew_abi5") (result i32) i32.const 5)
        (func (export "slew_buffer") (param i32) (result i32) i32.const 65530)
        (func (export "slew_call") (param i32) (result i64) i64.const 0))"#,
    )
    .unwrap();
    assert!(Plugin::load(&invalid).is_err());
    let bad = Response::Manifest(Manifest {
        abi: 9,
        ..manifest()
    });
    assert!(Plugin::load(&wasm(&bad, ABI_VERSION, "")).is_err());
}
#[test]
fn protocol_rejects_unknown_fields_and_noncanonical_signals() {
    assert!(serde_json::from_str::<Request>(r#"{"type":"describe","unexpected":true}"#).is_err());
    for s in [
        Signal {
            width: 0,
            value: 0,
            unknown: 0,
            error: 0,
        },
        Signal {
            width: 1,
            value: 2,
            unknown: 0,
            error: 0,
        },
        Signal {
            width: 1,
            value: 1,
            unknown: 1,
            error: 0,
        },
    ] {
        assert!(s.validate().is_err());
    }
    let mut m = manifest();
    m.tools[0].ports = vec![
        Port {
            id: "in".into(),
            label: "Input".into(),
            at: [0, 0],
            width: 1,
            output: false
        };
        2
    ];
    assert!(m.validate().is_err());
}

#[test]
fn evaluation_validates_actions_outputs_graphics_state_and_fuel() {
    // Distinguish the Describe message from Evaluate in a minimal standalone VM.
    // No native handler is substituted for Wasm execution in this test.
    fn module(manifest: &Manifest, response: &Response, execution: &str) -> Vec<u8> {
        let data = |response: &Response| {
            let json = serde_json::to_vec(response).unwrap();
            (
                json.len(),
                json.iter()
                    .map(|b| format!("\\{b:02x}"))
                    .collect::<String>(),
            )
        };
        let (mlen, m) = data(&Response::Manifest(manifest.clone()));
        let (rlen, r) = data(response);
        let describe_len = serde_json::to_vec(&Request::Describe).unwrap().len();
        let mp = ((mlen as u64) << 32) | 4096;
        let rp = ((rlen as u64) << 32) | 32768;
        wat::parse_str(format!(
            r#"(module (memory (export "memory") 8)
          (data (i32.const 4096) "{m}") (data (i32.const 32768) "{r}")
          (func (export "slew_abi5") (result i32) i32.const 5)
          (func (export "slew_buffer") (param i32) (result i32) i32.const 0)
          (func (export "slew_call") (param $n i32) (result i64)
            local.get $n i32.const {describe_len} i32.eq
            if (result i64) i64.const {mp}
            else {execution} i64.const {rp} end))"#
        ))
        .unwrap()
    }
    let mut m = manifest();
    m.tools[0].ports.push(Port {
        id: "out".into(),
        label: "Output".into(),
        at: [0, 0],
        width: 1,
        output: true,
    });
    let c = m.components().remove(0);
    let request = Evaluation {
        tool: c.tool.id.clone(),
        properties: c.properties.clone(),
        inputs: vec![Signal {
            width: 1,
            value: 0,
            unknown: 1,
            error: 0,
        }],
        state: vec![],
        event: Event::Reset,
    };
    let good = Update {
        outputs: vec![Signal {
            width: 1,
            value: 1,
            unknown: 0,
            error: 0,
        }],
        state: vec![42],
        graphics: vec![],
    };
    let p = Plugin::load(&module(&m, &Response::Update(good.clone()), "")).unwrap();
    let mut vm = p.instantiate(&c).unwrap();
    assert_eq!(vm.evaluate(&c, request.clone()).unwrap(), good);
    let mut invalid_action = request.clone();
    invalid_action.event = Event::Action {
        id: "undeclared".into(),
        argument: String::new(),
    };
    assert!(vm.evaluate(&c, invalid_action).is_err());
    let mut bad_width = good.clone();
    bad_width.outputs[0].width = 2;
    let mut bad_signal = good.clone();
    bad_signal.outputs[0].error = 1;
    let mut bad_state = good.clone();
    bad_state.state.resize(MAX_STATE + 1, 0);
    let mut bad_graphic = good.clone();
    bad_graphic.graphics.push(Shape::Line {
        a: [0, 0],
        b: [5000, 0],
        color: [0; 4],
    });
    for update in [
        bad_width,
        bad_signal,
        bad_state,
        bad_graphic,
        Update {
            outputs: vec![],
            ..good.clone()
        },
    ] {
        let p = Plugin::load(&module(&m, &Response::Update(update), "")).unwrap();
        assert!(
            p.instantiate(&c)
                .unwrap()
                .evaluate(&c, request.clone())
                .is_err()
        );
    }
    for execution in ["unreachable", "(loop $forever br $forever)"] {
        let p = Plugin::load(&module(&m, &Response::Update(good.clone()), execution)).unwrap();
        assert!(
            p.instantiate(&c)
                .unwrap()
                .evaluate(&c, request.clone())
                .is_err()
        );
    }
}

#[test]
fn instance_enforces_memory_table_and_response_limits() {
    // A successful manifest proves rejection in the variants below is due to the
    // resource boundary rather than a missing export or bad handshake.
    let response = Response::Manifest(manifest());
    let json = serde_json::to_string(&response).unwrap();
    let data: String = json.bytes().map(|b| format!("\\{b:02x}")).collect();
    let module = |pages: u32, entries: u32, response_len: usize| {
        wat::parse_str(format!(
            r#"(module
            (memory (export "memory") {pages}) (table {entries} funcref)
            (data (i32.const 4096) "{data}")
            (func (export "slew_abi5") (result i32) i32.const 5)
            (func (export "slew_buffer") (param i32) (result i32) i32.const 0)
            (func (export "slew_call") (param i32) (result i64) i64.const {}))"#,
            ((response_len as u64) << 32) | 4096
        ))
        .unwrap()
    };
    let load = Plugin::load;
    assert!(load(&module(256, 10_000, json.len())).is_ok());
    assert!(load(&module(257, 10_000, json.len())).is_err());
    assert!(load(&module(256, 10_001, json.len())).is_err());
    assert_eq!(
        load(&module(1, 1, MAX_MESSAGE + 1)).err().as_deref(),
        Some("Plugin response exceeds message limit.")
    );
}

#[cfg(feature = "engine-study")]
mod engine_contract;
#[cfg(target_os = "linux")]
mod module_cache;
mod module_memory;

#[test]
fn manifest_rejects_retired_execution_metadata_and_old_versions() {
    let json = serde_json::to_value(manifest()).unwrap();
    assert!(json.get("execution").is_none());
    for (key, value) in [
        (
            "execution",
            serde_json::json!({"fuel":"engine-specific","engines":"wasmtime"}),
        ),
        ("engines", serde_json::json!("wasmtime")),
    ] {
        let mut bad = json.clone();
        bad[key] = value;
        assert!(serde_json::from_value::<Manifest>(bad).is_err());
    }
    for abi in 1..ABI_VERSION {
        let m = Manifest { abi, ..manifest() };
        assert!(Plugin::load(&wasm(&Response::Manifest(m), ABI_VERSION, "")).is_err());
    }
}
