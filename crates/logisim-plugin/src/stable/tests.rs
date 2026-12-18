use super::*;
use logisim_plugin_api::{ABI_VERSION, MAX_STATE, OutputDependency, Port, Tool};

fn manifest(abi: u32) -> Manifest {
    Manifest {
        execution: Default::default(),
        abi,
        id: "test.stable".into(),
        version: "1.0".into(),
        name: "Stable".into(),
        tools: vec![Tool {
            id: "test".into(),
            name: "Test".into(),
            bounds: [[0, 0], [20, 20]],
            ports: vec![Port {
                id: "out".into(),
                label: "Output".into(),
                at: [0, 0],
                width: 1,
                output: true,
            }],
            graphics: vec![],
            properties: vec![],
            actions: vec![],
        }],
    }
}
fn contract() -> StableContract {
    StableContract {
        outputs: vec![OutputDependency {
            port: 0,
            inputs: vec![],
        }],
        no_graphics: false,
        graphics_inputs: vec![],
        state_inputs: Some(vec![]),
    }
}
fn signal() -> Signal {
    Signal {
        width: 1,
        value: 1,
        unknown: 0,
        error: 0,
    }
}
fn outputs() -> StableOutputs {
    StableOutputs {
        outputs: vec![signal()],
        graphics: vec![],
    }
}

/// Real Wasm dispatch by JSON tag. Query mutates a private global; phase execution
/// traps if that query VM is reused. The execution VM also faults on a second output
/// call so the test can verify sticky faults and actual VM recreation on reset.
fn module(
    abi: u32,
    declared: Response,
    output: Response,
    sampled: Response,
    code: &str,
) -> Vec<u8> {
    module_with_exports(abi, declared, output, sampled, code, "")
}
fn module_with_exports(
    abi: u32,
    declared: Response,
    output: Response,
    sampled: Response,
    code: &str,
    exports: &str,
) -> Vec<u8> {
    let responses = [
        Response::Manifest(manifest(abi)),
        Response::Update(Update {
            outputs: vec![signal()],
            state: vec![],
            graphics: vec![],
        }),
        declared,
        output,
        sampled,
    ];
    let mut data = String::new();
    let mut packed = vec![];
    for (i, response) in responses.iter().enumerate() {
        let bytes = serde_json::to_vec(response).unwrap();
        let offset = 262144 + i * 300000;
        let text = bytes
            .iter()
            .map(|b| format!("\\{b:02x}"))
            .collect::<String>();
        data.push_str(&format!("(data (i32.const {offset}) \"{text}\")"));
        packed.push(((bytes.len() as u64) << 32) | offset as u64);
    }
    let entry = ABI_ENTRY;
    let sample_tag = b't';
    let [m, reset, c, o, s] = packed.as_slice() else {
        unreachable!()
    };
    wat::parse_str(format!(
        r#"(module (memory (export "memory") 32)
        (global $query (mut i32) (i32.const 0)) (global $calls (mut i32) (i32.const 0))
        {data}
        {exports}
        (func (export "{entry}") (result i32) i32.const {abi})
        (func (export "logisim_buffer") (param i32) (result i32) i32.const 0)
        (func (export "logisim_call") (param i32) (result i64)
            i32.const 9 i32.load8_u i32.const 100 i32.eq
            if (result i64) i64.const {m}
            else i32.const 9 i32.load8_u i32.const 101 i32.eq
                if (result i64) i64.const {reset}
                else i32.const 16 i32.load8_u i32.const 99 i32.eq
                    if (result i64) i32.const 1 global.set $query i64.const {c}
                    else global.get $query if unreachable end
                        i32.const 16 i32.load8_u i32.const 111 i32.eq
                        if (result i64) {code} i64.const {o}
                        else i32.const 16 i32.load8_u i32.const {sample_tag} i32.ne if unreachable end i64.const {s} end
                    end
                end
            end))"#
    ))
    .unwrap()
}
fn load(declared: Response, output: Response, sampled: Response, code: &str) -> Plugin {
    Plugin::load(&module(ABI_VERSION, declared, output, sampled, code)).unwrap()
}
#[test]
fn opt_out_and_bad_contracts_are_distinguished() {
    let good = Response::StableOutputs(outputs());
    let sample = Response::StableTransition(StateTransition::conservative(vec![]));
    let p = load(
        Response::StableContract(None),
        good.clone(),
        sample.clone(),
        "",
    );
    assert!(
        p.instantiate_stable(&p.manifest().components()[0])
            .unwrap()
            .is_none()
    );
    let mut invalid = contract();
    invalid.outputs[0].inputs.push(0);
    for response in [
        Response::StableContract(Some(invalid)),
        Response::StableTransition(StateTransition::conservative(vec![])),
        Response::Error("unsupported mode".into()),
    ] {
        let p = load(response, good.clone(), sample.clone(), "");
        assert!(p.instantiate_stable(&p.manifest().components()[0]).is_err());
    }
    // No capability can bypass exact component matching.
    let p = load(Response::StableContract(Some(contract())), good, sample, "");
    let mut wrong = p.manifest().components().remove(0);
    wrong.version = "2".into();
    assert!(p.instantiate_stable(&wrong).is_err());
}
#[test]
fn phase_vms_are_isolated_faults_stick_and_reset_creates_fresh_vm() {
    let p = load(
        Response::StableContract(Some(contract())),
        Response::StableOutputs(outputs()),
        Response::StableTransition(StateTransition::conservative(vec![42])),
        "global.get $calls if unreachable end i32.const 1 global.set $calls",
    );
    let mut vm = p
        .instantiate_stable(&p.manifest().components()[0])
        .unwrap()
        .unwrap();
    assert_eq!(vm.outputs(&[signal()], &[]).unwrap(), outputs());
    assert_eq!(vm.sample(&[signal()], &[]).unwrap(), vec![42]);
    assert!(vm.outputs(&[signal()], &[]).is_err());
    assert!(vm.sample(&[signal()], &[]).is_err());
    vm.reset(&[signal()]).unwrap();
    assert_eq!(vm.outputs(&[signal()], &[]).unwrap(), outputs());
}
#[test]
fn phase_outputs_samples_and_requests_are_bounded_and_validated() {
    let mut bad_width = outputs();
    bad_width.outputs[0].width = 2;
    let mut bad_mask = outputs();
    bad_mask.outputs[0].unknown = 1;
    let mut bad_graphics = outputs();
    bad_graphics.graphics.push(logisim_plugin_api::Shape::Line {
        a: [0, 0],
        b: [5000, 0],
        color: [0; 4],
    });
    for response in [
        Response::StableOutputs(bad_width),
        Response::StableOutputs(bad_mask),
        Response::StableOutputs(bad_graphics),
        Response::StableOutputs(StableOutputs {
            outputs: vec![],
            graphics: vec![],
        }),
        Response::StableTransition(StateTransition::conservative(vec![])),
    ] {
        let p = load(
            Response::StableContract(Some(contract())),
            response,
            Response::StableTransition(StateTransition::conservative(vec![])),
            "",
        );
        assert!(
            p.instantiate_stable(&p.manifest().components()[0])
                .unwrap()
                .unwrap()
                .outputs(&[signal()], &[])
                .is_err()
        );
    }
    for response in [
        Response::StableTransition(StateTransition::conservative(vec![0; MAX_STATE + 1])),
        Response::StableOutputs(outputs()),
    ] {
        let p = load(
            Response::StableContract(Some(contract())),
            Response::StableOutputs(outputs()),
            response,
            "",
        );
        assert!(
            p.instantiate_stable(&p.manifest().components()[0])
                .unwrap()
                .unwrap()
                .sample(&[signal()], &[])
                .is_err()
        );
    }
    for code in ["unreachable", "(loop $forever br $forever)"] {
        let p = load(
            Response::StableContract(Some(contract())),
            Response::StableOutputs(outputs()),
            Response::StableTransition(StateTransition::conservative(vec![])),
            code,
        );
        assert!(
            p.instantiate_stable(&p.manifest().components()[0])
                .unwrap()
                .unwrap()
                .outputs(&[signal()], &[])
                .is_err()
        );
    }
    let p = load(
        Response::StableContract(Some(contract())),
        Response::StableOutputs(outputs()),
        Response::StableTransition(StateTransition::conservative(vec![])),
        "",
    );
    let c = &p.manifest().components()[0];
    assert!(
        p.instantiate_stable(c)
            .unwrap()
            .unwrap()
            .outputs(&[], &[])
            .is_err()
    );
    assert!(
        p.instantiate_stable(c)
            .unwrap()
            .unwrap()
            .sample(&[signal()], &vec![0; MAX_STATE + 1])
            .is_err()
    );
}

#[test]
fn transition_promises_are_bounded_and_fail_closed() {
    for outputs_changed in [false, true] {
        for fixed_point in [false, true] {
            let next = StateTransition {
                state: vec![42],
                outputs_changed,
                fixed_point,
            };
            let response = Response::StableTransition(next.clone());
            let p = Plugin::load(&module(
                ABI_VERSION,
                Response::StableContract(Some(contract())),
                Response::StableOutputs(outputs()),
                response,
                "",
            ))
            .unwrap();
            let mut vm = p
                .instantiate_stable(&p.manifest().components()[0])
                .unwrap()
                .unwrap();
            assert_eq!(vm.transition(&[signal()], &[]).unwrap(), next);
            assert_eq!(vm.sample(&[signal()], &[]).unwrap(), next.state);
        }
    }
    for response in [
        Response::StableOutputs(outputs()),
        Response::StableTransition(StateTransition::conservative(vec![0; MAX_STATE + 1])),
        Response::Error("bad transition".into()),
    ] {
        let p = Plugin::load(&module(
            ABI_VERSION,
            Response::StableContract(Some(contract())),
            Response::StableOutputs(outputs()),
            response,
            "",
        ))
        .unwrap();
        let mut vm = p
            .instantiate_stable(&p.manifest().components()[0])
            .unwrap()
            .unwrap();
        assert!(vm.transition(&[signal()], &[]).is_err());
        assert!(vm.outputs(&[signal()], &[]).is_err());
        vm.reset(&[signal()]).unwrap();
        assert_eq!(vm.outputs(&[signal()], &[]).unwrap(), outputs());
    }
}

fn frame_exports(output: &[u8], sample: &[u8], before: &str) -> String {
    let data = |bytes: &[u8]| {
        bytes
            .iter()
            .map(|b| format!("\\{b:02x}"))
            .collect::<String>()
    };
    let o = ((output.len() as u64) << 32) | 1_900_000;
    let s = ((sample.len() as u64) << 32) | 1_950_000;
    format!(
        r#"
        (global $bound (mut i32) (i32.const 0))
        (func (export "logisim_frame_version") (result i32) i32.const 1)
        (func (export "logisim_frame_config") (param i32) (result i32)
            i32.const 1 global.set $bound i32.const 0)
        (data (i32.const 1900000) "{}")
        (data (i32.const 1950000) "{}")
        (func (export "logisim_frame_call") (param i32) (result i64)
            global.get $bound i32.eqz if unreachable end
            global.get $query if unreachable end
            {before}
            i32.const 8 i32.load i32.const 1 i32.eq
            if (result i64) i64.const {o} else i64.const {s} end)
    "#,
        data(output),
        data(sample)
    )
}
fn frame_module(exports: &str) -> Plugin {
    Plugin::load(&frame_module_bytes(ABI_VERSION, exports)).unwrap()
}
fn frame_module_bytes(abi: u32, exports: &str) -> Vec<u8> {
    module_with_exports(
        abi,
        Response::StableContract(Some(contract())),
        Response::StableOutputs(outputs()),
        Response::StableTransition(StateTransition::conservative(vec![])),
        "unreachable", // Hot calls MUST NOT take the JSON path when negotiated.
        exports,
    )
}
#[test]
fn headless_outputs_negotiate_flags_and_validate_graphics_before_discard() {
    let mut visual = outputs();
    visual.graphics.push(logisim_plugin_api::Shape::Line {
        a: [0, 0],
        b: [1, 1],
        color: [0; 4],
    });
    let mut out = vec![];
    frame::write_output(&mut out, &frame::Output::Outputs(visual.clone())).unwrap();
    let instantiate = |no_graphics, exports: &str| {
        let mut declared = contract();
        declared.no_graphics = no_graphics;
        let plugin = Plugin::load(&module_with_exports(
            ABI_VERSION,
            Response::StableContract(Some(declared)),
            Response::StableOutputs(visual.clone()),
            Response::StableTransition(StateTransition::conservative(vec![])),
            "",
            exports,
        ))
        .unwrap();
        plugin
            .instantiate_stable(&plugin.manifest().components()[0])
            .unwrap()
            .unwrap()
    };
    let legacy = frame_exports(&out, &[], "i32.const 12 i32.load if unreachable end");
    for mut instance in [instantiate(false, &legacy), instantiate(true, "")] {
        assert_eq!(instance.outputs(&[signal()], &[]).unwrap(), visual);
        assert_eq!(
            instance.outputs_headless(&[signal()], &[]).unwrap(),
            outputs()
        );
    }
    let flagged = frame_exports(
        &out,
        &[],
        "i32.const 12 i32.load i32.const 1 i32.ne if unreachable end",
    );
    let mut instance = instantiate(true, &flagged);
    let fault = instance.outputs_headless(&[signal()], &[]).unwrap_err();
    assert!(fault.contains("no_graphics"), "{fault}");
    assert_eq!(instance.outputs(&[signal()], &[]).unwrap_err(), fault);
}

#[test]
fn linear_memory_negotiation_binding_state_and_reset_are_independent_of_json() {
    let mut out = vec![];
    let mut next = vec![];
    frame::write_output(&mut out, &frame::Output::Outputs(outputs())).unwrap();
    let transition = StateTransition {
        state: vec![42, 255],
        outputs_changed: false,
        fixed_point: true,
    };
    frame::write_output(&mut next, &frame::Output::Transition(transition.clone())).unwrap();
    // Exercise memory growth during calls; the host must acquire a fresh memory borrow.
    let p = frame_module(&frame_exports(&out, &next, "i32.const 1 memory.grow drop"));
    let c = p.manifest().components().remove(0);
    let mut a = p.instantiate_stable(&c).unwrap().unwrap();
    let mut b = p.instantiate_stable(&c).unwrap().unwrap();
    assert!(a.uses_linear_memory());
    assert_eq!(a.outputs(&[signal()], &[]).unwrap(), outputs());
    assert_eq!(a.transition(&[signal()], &[]).unwrap(), transition);
    assert_eq!(b.outputs(&[signal()], &[]).unwrap(), outputs());
    a.reset(&[signal()]).unwrap();
    assert!(a.uses_linear_memory());
    assert_eq!(
        a.outputs(&[signal()], &transition.state).unwrap(),
        outputs()
    );
    let unknown = frame_exports(&out, &next, "")
        .replace("(result i32) i32.const 1)", "(result i32) i32.const 99)");
    let p = frame_module(&unknown);
    assert!(
        !p.instantiate_stable(&p.manifest().components()[0])
            .unwrap()
            .unwrap()
            .uses_linear_memory()
    );
    let partial = r#"(func (export "logisim_frame_version") (result i32) i32.const 1)"#;
    assert!(
        Plugin::load(&module_with_exports(
            ABI_VERSION,
            Response::StableContract(Some(contract())),
            Response::StableOutputs(outputs()),
            Response::StableTransition(StateTransition::conservative(vec![])),
            "",
            partial
        ))
        .is_err()
    );
}
#[test]
fn linear_memory_faults_are_sticky_and_bad_ranges_flags_and_responses_fail() {
    let mut out = vec![];
    let mut sample = vec![];
    frame::write_output(&mut out, &frame::Output::Outputs(outputs())).unwrap();
    frame::write_output(
        &mut sample,
        &frame::Output::Transition(StateTransition::conservative(vec![])),
    )
    .unwrap();
    let p = frame_module(&frame_exports(
        &out,
        &sample,
        "global.get $calls if unreachable end i32.const 1 global.set $calls",
    ));
    let mut a = p
        .instantiate_stable(&p.manifest().components()[0])
        .unwrap()
        .unwrap();
    a.outputs(&[signal()], &[]).unwrap();
    let fault = a.outputs(&[signal()], &[]).unwrap_err();
    assert_eq!(a.transition(&[signal()], &[]).unwrap_err(), fault);
    a.reset(&[signal()]).unwrap();
    a.outputs(&[signal()], &[]).unwrap();
    let huge = ((MAX_MESSAGE as u64 + 1) << 32) | 1_900_000;
    for code in [
        "i64.const 4294967295 return".to_owned(),
        format!("i64.const {huge} return"),
        "(loop $forever br $forever)".into(),
    ] {
        let p = frame_module(&frame_exports(&out, &sample, &code));
        let mut a = p
            .instantiate_stable(&p.manifest().components()[0])
            .unwrap()
            .unwrap();
        assert!(a.outputs(&[signal()], &[]).is_err());
    }
    let mut bad_flags = out.clone();
    bad_flags[12] = 4;
    let mut bad_signals = out.clone();
    bad_signals[32] = 2; // valid frame, wrong tool port width
    for bad in [sample.clone(), out[..31].to_vec(), bad_flags, bad_signals] {
        let p = frame_module(&frame_exports(&bad, &sample, ""));
        let mut a = p
            .instantiate_stable(&p.manifest().components()[0])
            .unwrap()
            .unwrap();
        assert!(a.outputs(&[signal()], &[]).is_err());
    }
    let exports = frame_exports(&out, &sample, "").replace(
        "global.set $bound i32.const 0",
        "global.set $bound i32.const 1",
    );
    let p = frame_module(&exports);
    assert!(p.instantiate_stable(&p.manifest().components()[0]).is_err());
}

#[test]
#[cfg(feature = "plugin-metrics")]
fn json_transport_accounts_for_messages_and_reset() {
    let p = load(
        Response::StableContract(Some(contract())),
        Response::StableOutputs(outputs()),
        Response::StableTransition(StateTransition::conservative(vec![42])),
        "",
    );
    let mut vm = p
        .instantiate_stable(&p.manifest().components()[0])
        .unwrap()
        .unwrap();
    assert!(metrics::replace(Some(metrics::Recording::default())).is_none());
    vm.reset(&[signal()]).unwrap();
    assert_eq!(vm.outputs(&[signal()], &[]).unwrap(), outputs());
    assert_eq!(vm.sample(&[signal()], &[]).unwrap(), vec![42]);
    let r = metrics::replace(None).unwrap();
    assert_eq!(r.spans["stable_reset_vm"].count, 1);
    for call in [&r.outputs, &r.transition] {
        assert_eq!(
            (call.json_calls, call.frame_calls, call.input_signals),
            (1, 0, 1)
        );
        assert!(call.request_bytes > 0 && call.response_bytes > 0);
        assert_eq!(call.spans["guest_dispatch"].count, 1);
    }
    assert_eq!(
        (r.outputs.output_signals, r.transition.returned_state_bytes),
        (1, 1)
    );
}

#[cfg(feature = "engine-study")]
mod metering;
