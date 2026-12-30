use super::*;
use crate::{ProjectSimulator, stable::Failure};
use slew_core::{Component, FlipFlop, Gate, Point, Project};
use slew_plugin::Plugin;

/// A standalone Wasm test tool with a conservative input dependency, explicit
/// state and optional faults. No native callback stands in for plugin execution.
fn module(id: &str, contract: api::StableContract, fault: &str) -> Plugin {
    use api::*;
    let manifest = Manifest {
        abi: ABI_VERSION,
        id: id.into(),
        version: "1".into(),
        name: "Test plugin".into(),
        tools: vec![Tool {
            id: "test".into(),
            name: "Test".into(),
            bounds: [[-30, -10], [0, 10]],
            ports: vec![
                Port {
                    id: "out".into(),
                    label: "Output".into(),
                    at: [0, 0],
                    width: 1,
                    output: true,
                },
                Port {
                    id: "in".into(),
                    label: "Input".into(),
                    at: [-30, 0],
                    width: 1,
                    output: false,
                },
            ],
            graphics: vec![],
            properties: vec![],
            actions: vec![],
        }],
    };
    let outputs = vec![Value::known(1, 1).into(), Value::known(1, 0).into()];
    let sample = |state| {
        Response::StableTransition(StateTransition {
            state,
            outputs_changed: matches!(fault, "conservative" | "output" | "raster"),
            fixed_point: !matches!(fault, "conservative" | "resample" | "oscillate"),
        })
    };
    let responses = [
        Response::Manifest(manifest),
        if fault == "contract" {
            Response::Error("missing contract".into())
        } else {
            Response::StableContract(contract)
        },
        Response::Update(Update {
            outputs: outputs.clone(),
            state: vec![],
            graphics: vec![],
        }),
        Response::StableOutputs(StableOutputs {
            outputs,
            graphics: vec![],
        }),
        if fault == "sample" {
            Response::Error("sample failed".into())
        } else {
            sample(vec![1])
        },
        sample(vec![0]),
    ];
    let mut data = String::new();
    let mut offsets = vec![];
    let mut data_for_output = None;
    for (i, response) in responses.into_iter().enumerate() {
        let bytes = serde_json::to_vec(&response).unwrap();
        if matches!(response, Response::StableOutputs(_)) {
            let marker = r#""value":"#;
            data_for_output = std::str::from_utf8(&bytes)
                .unwrap()
                .find(marker)
                .map(|i| (i + marker.len()) as u32);
        }
        let offset = 262144 + i * 32768;
        data.push_str(&format!(
            "(data (i32.const {offset}) \"{}\")",
            bytes
                .iter()
                .map(|b| format!("\\{b:02x}"))
                .collect::<String>()
        ));
        offsets.push(((bytes.len() as u64) << 32) | offset as u64);
    }
    let [manifest, contract, reset, output, sample, zero] = offsets.as_slice() else {
        unreachable!()
    };
    // For the feedback fixture invert the input signal's value digit in
    // the JSON response. Both ports are one bit with single-digit masks.
    let invert;
    let output_code = if fault == "invert" {
        let request = Request::StableOutputs(StableEvaluation {
            tool: "test".into(),
            properties: Default::default(),
            inputs: vec![Value::known(1, 0).into(); 2],
            state: vec![],
        });
        let marker = r#""value":"#;
        let input = serde_json::to_string(&request)
            .unwrap()
            .rfind(marker)
            .unwrap()
            + marker.len();
        let output_at = *output as u32;
        let offset = data_for_output.expect("output value digit");
        invert = format!(
            "i32.const {} i32.const {input} i32.load8_u i32.const 1 i32.xor i32.store8",
            output_at + offset
        );
        &invert
    } else if fault == "second-output" {
        "global.get $outputs if unreachable end i32.const 1 global.set $outputs"
    } else if fault == "fuel-output" {
        "(loop $burn br $burn)"
    } else {
        ""
    };
    let sample_code = if fault == "oscillate" {
        format!(
            "local.get $n i32.const 4 i32.sub i32.load8_u i32.const 49 i32.eq if (result i64) i64.const {zero} else i64.const {sample} end"
        )
    } else if fault == "fuel-transition" {
        format!("(loop $burn br $burn) i64.const {sample}")
    } else {
        format!("i64.const {sample}")
    };
    let raster = if fault == "raster" {
        r#"(data (i32.const 200000) "LSR1")
        (global $raster (mut i32) (i32.const 0))
        (func (export "slew_raster_version") (result i32) i32.const 1)
        (func (export "slew_raster_config") (param i32) (result i32) i32.const 0)
        (func (export "slew_raster_call") (param i32) (result i64)
            global.get $raster if unreachable end
            i32.const 1 global.set $raster
            i64.const 171798891840)"#
    } else {
        ""
    };
    let audio = if matches!(fault, "tone" | "audio-trap") {
        let mut bytes = vec![];
        api::audio::write_output(
            &mut bytes,
            &api::audio::Output::Events {
                latest_seq: 1,
                commands: vec![api::audio::Command {
                    seq: 1,
                    kind: api::audio::CommandKind::Stop,
                }],
            },
        )
        .unwrap();
        let encoded = bytes
            .iter()
            .map(|b| format!("\\{b:02x}"))
            .collect::<String>();
        let trap = if fault == "audio-trap" {
            "unreachable"
        } else {
            ""
        };
        format!(
            r#"(data (i32.const 200000) "LSA1")
            (data (i32.const 200100) "{encoded}")
            (func (export "slew_audio_version") (result i32) i32.const 1)
            (func (export "slew_audio_config") (param i32) (result i32) i32.const 0)
            (func (export "slew_audio_call") (param $n i32) (result i64)
                {trap}
                local.get $n i32.const 12 i32.eq
                if (result i64) i64.const {} else i64.const {} end)"#,
            (24u64 << 32) | 200000,
            (40u64 << 32) | 200100
        )
    } else {
        String::new()
    };
    let bytes = wat::parse_str(format!(
        r#"(module (memory (export "memory") 8)
      (global $outputs (mut i32) (i32.const 0)) {data} {raster} {audio}
      (func (export "{ABI_ENTRY}") (result i32) i32.const {ABI_VERSION})
      (func (export "slew_buffer") (param i32) (result i32) i32.const 0)
      (func (export "slew_call") (param $n i32) (result i64)
        i32.const 9 i32.load8_u i32.const 100 i32.eq
        if (result i64) i64.const {manifest}
        else i32.const 9 i32.load8_u i32.const 101 i32.eq
          if (result i64) i64.const {reset}
          else i32.const 16 i32.load8_u i32.const 99 i32.eq
            if (result i64) i64.const {contract}
            else i32.const 16 i32.load8_u i32.const 111 i32.eq
              if (result i64) {output_code} i64.const {output}
              else {sample_code} end
            end
          end
        end))"#
    ))
    .unwrap();
    Plugin::load(&bytes).unwrap()
}
fn contract(combinational: bool, state: bool) -> api::StableContract {
    api::StableContract {
        outputs: vec![api::OutputDependency {
            port: 0,
            inputs: if combinational { vec![1] } else { vec![] },
        }],
        no_graphics: false,
        graphics_inputs: vec![],
        state_inputs: state.then_some(vec![1]),
    }
}
fn library(c: &mut Circuit, registry: &mut Registry, plugin: Plugin) -> Id {
    let definition = plugin.manifest().components().remove(0);
    registry.insert(plugin).unwrap();
    c.add_component(Component::from_plugin(
        definition,
        Point::new(100 + c.components.len() as i32 * 200, 100),
    ))
}
fn add(c: &mut Circuit, kind: Kind) -> Id {
    c.add_component(Component::new(
        kind,
        Point::new(100 + c.components.len() as i32 * 200, 300),
    ))
}
fn link(c: &mut Circuit, a: Port, b: Port) {
    for port in [a, b] {
        let mut t = Component::new(Kind::Tunnel, c.component(port.0).unwrap().ports()[port.1]);
        t.bits = c.component(port.0).unwrap().port_width(port.1).unwrap();
        t.label = format!("{}:{}", a.0, a.1);
        c.add_component(t);
    }
}
#[test]
fn declared_plugin_feedback_and_state_feedback_cache_at_the_fixed_point() {
    for combinational in [false, true] {
        let mut c = Circuit::default();
        let mut registry = Registry::default();
        let p = library(
            &mut c,
            &mut registry,
            module("test", contract(combinational, true), ""),
        );
        let gate = add(&mut c, Kind::Gate(Gate::Buffer));
        link(&mut c, (p, 0), (gate, 1));
        link(&mut c, (gate, 0), (p, 1));
        let mut sim = Simulator::default();
        sim.set_plugins(registry);
        sim.synchronize(&c);
        let report = sim.settle().unwrap();
        assert!(report.sampled_plugins > 0);
        assert_eq!(sim.port_value(gate, 0), Some(Value::known(1, 1)));
        assert_eq!(sim.plugin_states[&p].state, vec![1]);
        let report = sim.settle().unwrap();
        assert_eq!((report.evaluated_plugins, report.sampled_plugins), (0, 0));
    }
}
#[test]
fn unresolved_plugin_is_local_across_checkpoint_restore_and_relinking() {
    let mut project = Project::default();
    let circuit = &mut project.main_circuit_mut().circuit;
    let mut loaded = Registry::default();
    let missing = library(
        circuit,
        &mut loaded,
        module("missing", contract(true, true), ""),
    );
    let present = library(
        circuit,
        &mut loaded,
        module("present", contract(false, true), ""),
    );
    let input = add(circuit, Kind::Pin);
    let gate = add(circuit, Kind::Gate(Gate::Buffer));
    link(circuit, (input, 0), (gate, 1));
    let mut registry = loaded.clone();
    registry.unavailable("missing".into(), "1".into(), "relink required".into());
    let mut sim = ProjectSimulator::default();
    sim.set_headless(true);
    sim.set_plugins(registry.clone());
    sim.synchronize(&project, project.main);
    sim.prepare().unwrap();
    let report = sim.settle().unwrap();
    assert_eq!((report.evaluated_plugins, report.sampled_plugins), (1, 1));
    let saved = sim.checkpoint().unwrap();
    let resolved =
        crate::CompiledTemplate::new(Arc::new(project.clone()), project.main, &loaded).unwrap();
    assert_eq!(
        resolved.initial_runtime_bytes() - saved.template().initial_runtime_bytes(),
        STORE_BYTES
    );
    let mut fork = ProjectSimulator::from_checkpoint(&saved, registry).unwrap();
    for runtime in [&mut sim, &mut fork] {
        assert_eq!(runtime.runtime_plugin_failure(), None);
        assert_eq!(
            runtime.plugin_failures(),
            [(vec![], missing, "relink required".into())]
        );
        let graph = runtime.explain(&[], (missing, 0), &[0], 8, 16).unwrap();
        let driver = &graph.nodes[1];
        assert_eq!(driver.stop, Some(crate::explain::Stop::OpaquePlugin));
        assert_eq!(driver.finding, Some("plugin_fault"));
        assert_eq!(driver.fault.as_deref(), Some("relink required"));
        let view = runtime.view(&[]).unwrap();
        assert_eq!(
            view.plugin_frames()
                .map(|f| f.unwrap().id)
                .collect::<Vec<_>>(),
            [present]
        );
        assert!(view.plugin_graphics(missing).unwrap().is_empty());
        assert!(view.plugin_raster(missing).is_none());
        assert_eq!(view.plugin_states[&present].state, [1]);
        runtime.set_input(input, 1);
        runtime.settle().unwrap();
        let view = runtime.view(&[]).unwrap();
        assert_eq!(view.port_value(gate, 0), Some(Value::known(1, 1)));
        assert_eq!(
            view.port_value(missing, 0),
            Some(Value::filled(1, Bit::Error))
        );
        runtime.set_plugins(loaded.clone());
        runtime.settle().unwrap();
        assert!(runtime.plugin_failures().is_empty());
        assert_eq!(
            runtime.view(&[]).unwrap().port_value(missing, 0),
            Some(Value::known(1, 1))
        );
    }
}

#[test]
fn missing_contract_rejects_atomically_and_module_replacement_recovers() {
    let mut c = Circuit::default();
    let mut registry = Registry::default();
    let p = library(
        &mut c,
        &mut registry,
        module("test", contract(false, false), "contract"),
    );
    let mut sim = Simulator::default();
    sim.set_plugins(registry);
    sim.synchronize(&c);
    let before = (sim.steps(), sim.pending_count());
    assert_eq!(
        sim.settle().unwrap_err().reason,
        failure(p, "missing contract".into())
    );
    assert_eq!(before, (sim.steps(), sim.pending_count()));
    assert_eq!(sim.runtime_plugin_failure(), Some("missing contract"));
    assert_eq!(sim.port_value(p, 0), Some(Value::filled(1, Bit::Error)));
    let mut replacement = Registry::default();
    replacement
        .insert(module("test", contract(false, false), ""))
        .unwrap();
    sim.set_plugins(replacement);
    sim.settle().unwrap();
    sim.set_plugins(Registry::default());
    let report = sim.settle().unwrap();
    assert_eq!((report.evaluated_plugins, report.sampled_plugins), (0, 0));
    assert_eq!(sim.port_value(p, 0), Some(Value::filled(1, Bit::Error)));
    assert_eq!(sim.runtime_plugin_failure(), None);
    assert_eq!(sim.plugin_errors().next().unwrap().0, p);
}
fn child(p: &mut Project, registry: &mut Registry, plugin: Plugin) -> (Id, Id, Id, Id) {
    let definition = p.add(plugin.manifest().id.clone()).unwrap();
    let c = &mut p.circuit_mut(definition).unwrap().circuit;
    let id = library(c, registry, plugin);
    let input = add(c, Kind::Pin);
    let output = add(c, Kind::Pin);
    c.components
        .iter_mut()
        .find(|c| c.id == output)
        .unwrap()
        .output = true;
    link(c, (input, 0), (id, 1));
    link(c, (id, 0), (output, 0));
    (definition, id, input, output)
}
#[test]
fn missing_child_contract_rejects_before_any_instance_advances() {
    let mut p = Project::default();
    let mut registry = Registry::default();
    let (definition, unsupported, _, _) = child(
        &mut p,
        &mut registry,
        module("unsupported", contract(false, false), "contract"),
    );
    let c = p.instance(definition, Point::ZERO).unwrap();
    let instance = p.main_circuit_mut().circuit.add_component(c);
    let pin = add(&mut p.main_circuit_mut().circuit, Kind::Pin);
    let mut sim = ProjectSimulator::default();
    sim.set_plugins(registry);
    sim.synchronize(&p, p.main);
    sim.set_input(pin, 1);
    let before = (
        sim.steps(),
        sim.pending_count(),
        sim.view(&[]).unwrap().port_value(pin, 0),
    );
    assert_eq!(
        sim.settle().unwrap_err(),
        crate::stable::Error {
            path: vec![instance],
            reason: failure(unsupported, "missing contract".into())
        }
    );
    assert_eq!(
        (
            sim.steps(),
            sim.pending_count(),
            sim.view(&[]).unwrap().port_value(pin, 0)
        ),
        before
    );
}
#[test]
fn hierarchical_feedback_rebinds_when_only_module_capabilities_change() {
    let mut p = Project::default();
    let mut registry = Registry::default();
    let (child, _, input, output) = child(
        &mut p,
        &mut registry,
        module("test", contract(false, true), ""),
    );
    let c = p.instance(child, Point::new(100, 100)).unwrap();
    let i = c
        .interface
        .ports
        .iter()
        .position(|p| p.pin == input)
        .unwrap();
    let o = c
        .interface
        .ports
        .iter()
        .position(|p| p.pin == output)
        .unwrap();
    let id = p.main_circuit_mut().circuit.add_component(c);
    link(&mut p.main_circuit_mut().circuit, (id, o), (id, i));
    let mut sim = ProjectSimulator::default();
    sim.set_plugins(registry);
    sim.synchronize(&p, p.main);
    sim.settle().unwrap();
    let mut replacement = Registry::default();
    replacement
        .insert(module("test", contract(true, true), ""))
        .unwrap();
    sim.set_plugins(replacement);
    let report = sim.settle().unwrap();
    assert_eq!(report.inlined_instances, 0);
    assert!(report.evaluated_plugins > 0);
    assert_eq!(
        sim.view(&[id]).unwrap().port_value(input, 0),
        Some(Value::known(1, 1))
    );
    assert!(sim.is_settled());
}
#[test]
fn failed_sample_discards_all_staged_instances_before_builtin_sampling() {
    check_failed_sample(true);
    crate::budget::without_acceleration(|| check_failed_sample(false));
}

fn check_failed_sample(accelerated: bool) {
    let mut p = Project::default();
    let mut registry = Registry::default();
    let (good, g, _, _) = child(
        &mut p,
        &mut registry,
        module("good", contract(false, true), "tone"),
    );
    let (bad, b, _, _) = child(
        &mut p,
        &mut registry,
        module("bad", contract(false, true), "sample"),
    );
    let good = p.instance(good, Point::new(100, 100)).unwrap();
    let bad = p.instance(bad, Point::new(600, 100)).unwrap();
    let c = &mut p.main_circuit_mut().circuit;
    let good = c.add_component(good);
    let bad = c.add_component(bad);
    let ff = add(c, Kind::FlipFlop(FlipFlop::D));
    let clock = add(c, Kind::Pin);
    link(c, (clock, 0), (ff, 2));
    let data = add(c, Kind::Pin);
    link(c, (data, 0), (ff, 3));
    let ram = add(c, Kind::Ram);
    let memory = c.components.iter_mut().find(|c| c.id == ram).unwrap();
    memory.bits = 1;
    memory.memory.interface = slew_core::MemoryInterface::Separate;
    memory.memory.address_bits = 2;
    let data_port = memory.memory_port(slew_core::MemoryRole::Input).unwrap();
    let clock_port = memory.memory_port(slew_core::MemoryRole::Clock).unwrap();
    link(c, (data, 0), (ram, data_port));
    link(c, (clock, 0), (ram, clock_port));
    let address = add(c, Kind::Constant);
    let constant = c.components.iter_mut().find(|c| c.id == address).unwrap();
    constant.bits = 2;
    constant.constant = 0;
    link(c, (address, 0), (ram, 1));
    let mut sim = ProjectSimulator::default();
    // Establish low clock history before installing the stateful guests.
    let mut initial = Registry::default();
    for id in ["good", "bad"] {
        initial
            .insert(module(id, contract(false, false), ""))
            .unwrap();
    }
    sim.set_plugins(initial);
    sim.synchronize(&p, p.main);
    sim.settle().unwrap();
    sim.set_plugins(registry);
    sim.set_input(data, 1);
    sim.set_input(clock, 1);
    let error = sim.settle().unwrap_err();
    assert_eq!(error.path, vec![bad]);
    assert!(!sim.take_state_mutated());
    assert!(!sim.take_plugin_history_mutated());
    assert!(sim.drain_audio().is_empty());
    let first = sim.view(&[good]).unwrap();
    assert_eq!(first.dense.is_some(), accelerated);
    let phase = &first
        .stable_plan
        .as_ref()
        .unwrap()
        .as_ref()
        .unwrap()
        .plugins[&g];
    assert!(phase.next_state.is_none());
    assert!(!phase.sample_inputs.valid);
    assert_eq!(
        sim.view(&[]).unwrap().memory_contents(ram).unwrap().get(0),
        0
    );
    assert!(matches!(error.reason,Failure::Plugin {component,..} if component==b));
    assert!(
        sim.view(&[good]).unwrap().plugin_states[&g]
            .state
            .is_empty()
    );
    assert_eq!(
        sim.view(&[]).unwrap().stored_value(ff),
        Some(Value::known(1, 0))
    );
    assert_eq!(
        sim.view(&[bad]).unwrap().port_value(b, 0),
        Some(Value::filled(1, Bit::Error))
    );
    assert!(
        sim.view(&[bad])
            .unwrap()
            .plugin_graphics(b)
            .unwrap()
            .is_empty()
    );
    assert!(sim.settle().is_err());
}
#[test]
fn output_fault_is_visible_and_reset_recreates_the_phase_vm() {
    let mut c = Circuit::default();
    let mut registry = Registry::default();
    let id = library(
        &mut c,
        &mut registry,
        module("test", contract(true, false), "second-output"),
    );
    let pin = add(&mut c, Kind::Pin);
    link(&mut c, (pin, 0), (id, 1));
    let mut sim = Simulator::default();
    sim.set_plugins(registry);
    sim.synchronize(&c);
    sim.settle().unwrap();
    sim.set_input(pin, 1);
    assert!(
        matches!(sim.settle().unwrap_err().reason,Failure::Plugin {component,..} if component==id)
    );
    assert_eq!(sim.port_value(id, 0), Some(Value::filled(1, Bit::Error)));
    sim.reset();
    sim.settle().unwrap();
    assert_eq!(sim.port_value(id, 0), Some(Value::known(1, 1)));
}
#[test]
fn changing_state_without_changing_drives_is_bounded() {
    let mut c = Circuit::default();
    let mut registry = Registry::default();
    library(
        &mut c,
        &mut registry,
        module("test", contract(false, true), "oscillate"),
    );
    let mut sim = Simulator::default();
    sim.set_plugins(registry);
    sim.synchronize(&c);
    assert_eq!(sim.settle().unwrap_err().reason, Failure::PropagationLimit);
    assert!(sim.limited());
    assert!(!sim.enabled());
}

#[test]
fn only_explicit_transition_promises_skip_output_and_sample_rechecks() {
    for (mode, samples, outputs) in [
        ("conservative", 2, 2),
        ("", 1, 1),
        ("output", 1, 2),
        ("resample", 2, 1),
    ] {
        let mut c = Circuit::default();
        let mut registry = Registry::default();
        let id = library(
            &mut c,
            &mut registry,
            module("test", contract(false, true), mode),
        );
        let input = add(&mut c, Kind::Pin);
        link(&mut c, (input, 0), (id, 1));
        let mut sim = Simulator::default();
        sim.set_plugins(registry);
        sim.synchronize(&c);
        let report = sim.settle().unwrap();
        assert_eq!(report.sampled_plugins, samples);
        assert_eq!(report.evaluated_plugins, outputs);
        assert_eq!(sim.plugin_states[&id].state, [1]);
        let report = sim.settle().unwrap();
        assert_eq!(report.sampled_plugins, 0);
        assert_eq!(report.evaluated_plugins, 0);
        sim.set_input(input, 1);
        let report = sim.settle().unwrap();
        assert_eq!(report.sampled_plugins, 1);
        assert_eq!(report.evaluated_plugins, 0);
        sim.reset();
        let report = sim.settle().unwrap();
        assert_eq!(report.sampled_plugins, samples);
        assert_eq!(report.evaluated_plugins, outputs);
    }
}

#[test]
fn cooperative_batches_keep_state_only_work_pending_and_bound_convergence() {
    for mode in ["conservative", "output", "oscillate"] {
        let mut p = Project::default();
        let mut registry = Registry::default();
        library(
            &mut p.main_circuit_mut().circuit,
            &mut registry,
            module("test", contract(false, true), mode),
        );
        p.main_circuit_mut()
            .circuit
            .add_component(Component::new(Kind::Clock, Point::ZERO));
        let mut sim = ProjectSimulator::default();
        sim.set_plugins(registry);
        sim.synchronize(&p, p.main);
        let before = (sim.steps(), sim.pending_count());
        sim.prepare().unwrap();
        assert_eq!(before, (sim.steps(), sim.pending_count()));
        // Reset already supplied the outputs: sampling changes state without a new drive.
        sim.step_batch().unwrap();
        assert!(sim.take_state_mutated());
        assert!(!sim.take_plugin_history_mutated());
        assert_eq!(sim.view(&[]).unwrap().pending_count(), 0);
        assert!(sim.pending_count() > 0);
        assert!(!sim.tick());
        if mode == "oscillate" {
            for _ in 1..crate::PROPAGATION_LIMIT - 1 {
                sim.step_batch().unwrap();
                assert!(sim.pending_count() > 0);
            }
            assert_eq!(
                sim.step_batch().unwrap_err().reason,
                Failure::PropagationLimit
            );
            assert!(sim.limited());
            assert_eq!(sim.steps(), crate::PROPAGATION_LIMIT as u64);
        } else {
            let other = p.add("other".into()).unwrap();
            sim.synchronize(&p, other);
            sim.synchronize(&p, p.main);
            sim.prepare().unwrap();
            assert!(sim.checkpoint().is_err());
            let pending = sim.savepoint().unwrap();
            sim.settle().unwrap();
            assert!(sim.is_settled());
            pending.rollback(&mut sim).unwrap();
            assert!(sim.pending_count() > 0);
            assert!(!sim.tick());
            let before = sim.steps();
            sim.set_enabled(false);
            sim.step_batch().unwrap();
            assert_eq!(sim.steps(), before + 1);
            assert_eq!(sim.pending_count(), 0);
            sim.settle().unwrap();
            assert_eq!(sim.pending_count(), 0);
        }
        sim.reset();
        assert!(!sim.limited());
        assert!(sim.prepare().is_ok());
    }
}

#[test]
fn cached_dependencies_do_not_hide_other_ports_on_the_next_guest_call() {
    let mut circuit = Circuit::default();
    let mut registry = Registry::default();
    let id = library(
        &mut circuit,
        &mut registry,
        module("cache", contract(true, true), ""),
    );
    let mut sim = Simulator::default();
    sim.set_plugins(registry);
    sim.synchronize(&circuit);
    let entry = &sim.plan.plugins[0];
    let mut inputs = Inputs::default();
    let mut values = sim.values.clone();
    let output = sim.network.ports[&(id, 0)];
    let input = sim.network.ports[&(id, 1)];
    values[output] = Value::known(1, 0);
    values[input] = Value::filled(1, Bit::Unknown);
    inputs.refresh(entry, &values);
    inputs.valid = true;
    values[output] = Value::known(1, 1);
    assert!(inputs.unchanged(&[1], entry, &values));
    values[input] = Value::filled(1, Bit::Error);
    assert!(!inputs.unchanged(&[1], entry, &values));
    assert_eq!(
        inputs.refresh(entry, &values),
        &[
            api::Signal::from(values[output]),
            api::Signal::from(values[input])
        ]
    );
}

#[test]
fn headless_cache_ignores_only_graphics_inputs_and_restores_visual_dependencies() {
    let mut circuit = Circuit::default();
    let mut registry = Registry::default();
    let mut visual = contract(false, false);
    visual.graphics_inputs.push(1);
    let display = library(&mut circuit, &mut registry, module("visual", visual, ""));
    let logic = library(
        &mut circuit,
        &mut registry,
        module("logic", contract(true, false), ""),
    );
    let input = add(&mut circuit, Kind::Pin);
    link(&mut circuit, (input, 0), (display, 1));
    link(&mut circuit, (input, 0), (logic, 1));
    let mut sim = Simulator::default();
    sim.set_headless(true);
    sim.set_plugins(registry);
    sim.synchronize(&circuit);
    assert_eq!(sim.settle().unwrap().evaluated_plugins, 2);
    sim.set_input(input, 1);
    assert_eq!(sim.settle().unwrap().evaluated_plugins, 1);
    sim.set_headless(false);
    assert_eq!(sim.settle().unwrap().evaluated_plugins, 2);
    sim.set_input(input, 0);
    assert_eq!(sim.settle().unwrap().evaluated_plugins, 2);
}

#[test]
fn headless_hierarchy_preserves_sampling_and_mode_through_forks_and_root_changes() {
    let mut project = Project::default();
    let mut registry = Registry::default();
    // This module traps on a second raster call in each VM. A visual settle
    // from reset would fault after its first state transition.
    let (root, plugin, _, _) = child(
        &mut project,
        &mut registry,
        module("raster.test", contract(false, true), "raster"),
    );
    let part = project.instance(root, Point::new(100, 100)).unwrap();
    let instance = project.main_circuit_mut().circuit.add_component(part);
    let main = project.main;
    let template =
        crate::CompiledTemplate::new(Arc::new(project.clone()), main, &registry).unwrap();
    let mut sim =
        ProjectSimulator::from_template_with_headless(template, registry.clone(), true).unwrap();
    sim.settle().unwrap();
    let saved = sim.checkpoint().unwrap();
    let mut fork = ProjectSimulator::from_checkpoint(&saved, registry).unwrap();
    sim.set_headless(false);
    sim.restore(&saved).unwrap();
    for runtime in [&mut sim, &mut fork] {
        let frame = runtime
            .view(&[instance])
            .unwrap()
            .plugin_frames()
            .next()
            .unwrap()
            .unwrap();
        assert_eq!(frame.id, plugin);
        assert!(runtime.is_settled());
        runtime.settle().unwrap();
        let child = runtime.view(&[instance]).unwrap();
        assert!(child.headless);
        assert_eq!(child.plugin_states[&plugin].state, [1]);
        assert_eq!(child.port_value(plugin, 0), Some(Value::known(1, 1)));
        runtime.synchronize(&project, root);
        assert!(runtime.view(&[]).unwrap().headless);
        runtime.set_headless(false);
        runtime.synchronize(&project, main);
        assert!(!runtime.view(&[instance]).unwrap().headless);
        assert_eq!(runtime.settle().unwrap().evaluated_plugins, 1);
        assert_eq!(
            runtime.view(&[instance]).unwrap().plugin_states[&plugin].state,
            [1]
        );
    }
}

#[test]
fn raster_fault_after_state_commit_publishes_error_and_stops_stable_execution() {
    let mut c = Circuit::default();
    let mut registry = Registry::default();
    let p = library(
        &mut c,
        &mut registry,
        module("raster.test", contract(false, true), "raster"),
    );
    let mut sim = Simulator::default();
    sim.set_plugins(registry);
    sim.synchronize(&c);
    assert_eq!(sim.plugin_errors().count(), 0);
    sim.set_enabled(true);
    assert!(
        matches!(sim.settle().unwrap_err().reason, Failure::Plugin { component, .. } if component == p)
    );
    assert_eq!(sim.port_value(p, 0), Some(Value::filled(1, Bit::Error)));
    assert!(!sim.enabled());
    assert!(sim.plugin_raster(p).is_none());
    assert_eq!(sim.plugin_errors().count(), 1);
    assert!(matches!(
        sim.settle().unwrap_err().reason,
        Failure::Plugin { .. }
    ));
}

#[test]
fn exhausted_phase_returns_before_state_commit_and_retries_the_same_fault() {
    for phase in ["fuel-output", "fuel-transition"] {
        let mut p = Project::default();
        let mut registry = Registry::default();
        let circuit = &mut p.main_circuit_mut().circuit;
        let good = library(
            circuit,
            &mut registry,
            module("good", contract(false, true), ""),
        );
        let bad = library(
            circuit,
            &mut registry,
            module("limited", contract(false, true), phase),
        );
        let mut sim = ProjectSimulator::default();
        sim.set_plugins(registry);
        sim.synchronize(&p, p.main);
        for attempt in 0..3 {
            if attempt == 2 {
                sim.reset();
            }
            sim.set_enabled(true);
            let failure = sim.settle().unwrap_err();
            assert!(
                matches!(failure.reason, Failure::Plugin{component, ref message} if component == bad && message.contains("fuel")),
                "{failure:?}"
            );
            assert!(!sim.enabled());
            assert_eq!(sim.ticks(), 0);
            let view = sim.view(&[]).unwrap();
            assert_eq!(view.port_value(bad, 0), Some(Value::filled(1, Bit::Error)));
            for id in [good, bad] {
                assert!(view.plugin_states[&id].state.is_empty());
            }
        }
    }
}

#[test]
fn headless_skips_audio_even_on_reset_and_history_only_commit() {
    let mut c = Circuit::default();
    let mut registry = Registry::default();
    let id = library(
        &mut c,
        &mut registry,
        module("sound", contract(false, true), "audio-trap"),
    );
    let mut sim = Simulator::default();
    sim.set_headless(true);
    sim.set_plugins(registry);
    sim.synchronize(&c);
    sim.settle().unwrap();
    assert_eq!(sim.plugin_states[&id].state, [1]);
    assert!(sim.drain_audio().is_empty());
    sim.set_headless(false);
    sim.reset();
    assert!(sim.runtime_plugin_failure().is_some());
}

#[test]
fn silent_history_is_bounded_across_instances_and_cleared_on_lifecycle_changes() {
    let mut project = Project::default();
    let mut registry = Registry::default();
    let (def, _, _, _) = child(
        &mut project,
        &mut registry,
        module("history", contract(false, true), ""),
    );
    for x in [100, 600] {
        let part = project.instance(def, Point::new(x, 100)).unwrap();
        project.main_circuit_mut().circuit.add_component(part);
    }
    let mut sim = ProjectSimulator::default();
    sim.set_plugins(registry);
    sim.synchronize(&project, project.main);
    let initial = sim.capture_plugin_states(0).unwrap();
    sim.settle().unwrap();
    assert!(!sim.take_state_mutated());
    assert!(sim.take_plugin_history_mutated());
    assert!(!sim.take_plugin_history_mutated());
    assert!(!sim.plugin_states_match(&initial));
    assert!(sim.capture_plugin_states(1).is_none());
    let settled = sim.capture_plugin_states(2).unwrap();
    assert!(sim.plugin_states_match(&settled));
    let checkpoint = sim.checkpoint().unwrap();
    sim.reset();
    assert!(sim.plugin_states_match(&initial));
    sim.settle().unwrap();
    sim.restore(&checkpoint).unwrap();
    assert!(!sim.take_plugin_history_mutated());
    assert!(sim.plugin_states_match(&settled));
    sim.reset();
    sim.settle().unwrap();
    sim.reset();
    assert!(!sim.take_plugin_history_mutated());
    sim.settle().unwrap();
    sim.synchronize(&project, def);
    assert!(!sim.take_plugin_history_mutated());
    sim.settle().unwrap();
    assert!(sim.capture_plugin_states(1).is_some());
}

#[test]
fn history_only_audio_is_path_scoped_and_cleared_on_restore_and_root_switch() {
    let mut project = Project::default();
    let mut registry = Registry::default();
    let (def, component, _, _) = child(
        &mut project,
        &mut registry,
        module("sound", contract(false, true), "tone"),
    );
    let part = project.instance(def, Point::new(100, 100)).unwrap();
    let path = project.main_circuit_mut().circuit.add_component(part);
    let mut sim = ProjectSimulator::default();
    sim.set_plugins(registry);
    sim.synchronize(&project, project.main);
    sim.settle().unwrap();
    assert!(sim.take_state_mutated());
    assert!(!sim.take_plugin_history_mutated());
    assert!(!sim.take_state_mutated());
    let events = sim.drain_audio();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].path, vec![path]);
    assert_eq!(events[0].component, component);
    assert_eq!(events[0].command.seq, 1);
    let checkpoint = sim.checkpoint().unwrap();
    sim.reset();
    sim.settle().unwrap();
    sim.restore(&checkpoint).unwrap();
    assert!(!sim.take_state_mutated());
    assert!(sim.drain_audio().is_empty());
    sim.reset();
    sim.settle().unwrap();
    sim.synchronize(&project, def);
    assert!(sim.drain_audio().is_empty());
    sim.synchronize(&project, project.main);
    assert!(sim.drain_audio().is_empty());
}

#[test]
fn combinational_guest_feedback_consumes_the_shared_pass_budget() {
    let mut c = Circuit::default();
    let mut registry = Registry::default();
    let plugin = library(
        &mut c,
        &mut registry,
        module("invert", contract(true, false), "invert"),
    );
    link(&mut c, (plugin, 0), (plugin, 1));
    let mut sim = Simulator::default();
    sim.set_plugins(registry);
    sim.synchronize(&c);
    assert_eq!(sim.settle().unwrap_err().reason, Failure::PropagationLimit);
    assert!(sim.limited());
    assert_eq!(sim.pending_count(), 1);
}

#[test]
fn deferred_graphics_track_final_declared_inputs_and_publish_visual_faults() {
    let mut circuit = Circuit::default();
    let mut registry = Registry::default();
    let mut contract = contract(false, false);
    contract.graphics_inputs.push(1);
    // The second visual call traps. The electrical VM should never see a
    // change to its own (empty) dependency set.
    let id = library(
        &mut circuit,
        &mut registry,
        module("display", contract, "second-output"),
    );
    let pin = add(&mut circuit, Kind::Pin);
    link(&mut circuit, (pin, 0), (id, 1));
    let mut sim = Simulator::default();
    sim.set_defer_visuals(true);
    sim.set_plugins(registry);
    sim.synchronize(&circuit);
    sim.settle().unwrap();
    sim.sync_visuals().unwrap();
    for value in [1, 0] {
        sim.set_input(pin, value);
        assert_eq!(sim.settle().unwrap().evaluated_plugins, 0);
    }
    sim.sync_visuals().unwrap();
    sim.set_input(pin, 1);
    sim.settle().unwrap();
    assert!(
        matches!(sim.sync_visuals().unwrap_err().reason, Failure::Plugin { component, .. } if component == id)
    );
    assert!(!sim.enabled());
    assert_eq!(sim.port_value(id, 0), Some(Value::filled(1, Bit::Error)));
    assert!(sim.plugin_raster(id).is_none());
}

#[test]
fn deferred_frames_are_instance_local_across_root_changes_and_restore() {
    let mut project = Project::default();
    let mut registry = Registry::default();
    let (root, id, _, _) = child(
        &mut project,
        &mut registry,
        module("tone", contract(false, true), "tone"),
    );
    let mut place = |x| {
        let part = project.instance(root, Point::new(x, 100)).unwrap();
        project.main_circuit_mut().circuit.add_component(part)
    };
    let (a, b) = (place(100), place(400));
    let mut sim = ProjectSimulator::default();
    sim.set_defer_visuals(true);
    sim.set_plugins(registry);
    sim.synchronize(&project, project.main);
    sim.settle().unwrap();
    let events = sim.drain_audio();
    assert_eq!(
        events.iter().map(|e| e.path.clone()).collect::<Vec<_>>(),
        [vec![a], vec![b]]
    );
    let rendered = |sim: &ProjectSimulator, instance| {
        sim.view(&[instance]).unwrap().plugin_states[&id]
            .visual_inputs
            .is_some()
    };
    assert!(!rendered(&sim, a));
    sim.sync_visuals(&[a]).unwrap();
    assert!(rendered(&sim, a));
    assert!(!rendered(&sim, b));
    let saved = sim.checkpoint().unwrap();
    sim.synchronize(&project, root);
    sim.synchronize(&project, project.main);
    sim.restore(&saved).unwrap();
    assert!(!rendered(&sim, a));
    sim.sync_visuals(&[b]).unwrap();
    assert!(rendered(&sim, b));
    assert!(!rendered(&sim, a));
    assert!(sim.drain_audio().is_empty());
    assert!(sim.is_settled());
}
