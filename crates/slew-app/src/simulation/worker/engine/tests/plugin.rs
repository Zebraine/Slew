use super::super::*;
use super::support::{automatic, keep_running, sleep};
use slew_core::{Component, Point, plugin::api};
use slew_plugin::Plugin;
use slew_sim::PluginAudioEvent;
use std::{cell::RefCell, rc::Rc};

fn module(fail: bool, output_code: &str, sample_code: &str) -> Plugin {
    module_with_exports(fail, output_code, sample_code, "")
}

fn module_with_exports(fail: bool, output_code: &str, sample_code: &str, exports: &str) -> Plugin {
    let manifest = api::Manifest {
        abi: 5,
        id: "test.worker".into(),
        version: "1".into(),
        name: "Worker test".into(),
        tools: vec![api::Tool {
            id: "test".into(),
            name: "Test".into(),
            bounds: [[-10, -10], [10, 10]],
            ports: vec![api::Port {
                id: "out".into(),
                label: "Output".into(),
                at: [10, 0],
                width: 1,
                output: true,
            }],
            graphics: vec![],
            properties: vec![],
            actions: vec![],
        }],
    };
    let responses = [
        api::Response::Manifest(manifest),
        api::Response::StableContract(api::StableContract {
            outputs: vec![api::OutputDependency {
                port: 0,
                inputs: vec![],
            }],
            no_graphics: false,
            graphics_inputs: vec![],
            state_inputs: Some(vec![]),
        }),
        api::Response::Update(api::Update {
            outputs: vec![slew_sim::Value::known(1, 0).into()],
            state: vec![],
            graphics: vec![],
        }),
        api::Response::StableOutputs(api::StableOutputs {
            outputs: vec![slew_sim::Value::known(1, 1).into()],
            graphics: vec![api::Shape::Line {
                a: [0, 0],
                b: [10, 0],
                color: [0, 0, 0, 255],
            }],
        }),
        if fail {
            api::Response::Error("sample failed".into())
        } else {
            api::Response::StableTransition(api::StateTransition {
                state: vec![1],
                outputs_changed: false,
                fixed_point: true,
            })
        },
    ];
    compile(responses, output_code, sample_code, exports)
}

fn response_offset(index: usize) -> usize {
    32768 + index * 16384
}

fn compile(
    responses: [api::Response; 5],
    output_code: &str,
    sample_code: &str,
    exports: &str,
) -> Plugin {
    let mut data = String::new();
    let mut packed = vec![];
    for (i, response) in responses.into_iter().enumerate() {
        let bytes = serde_json::to_vec(&response).unwrap();
        let at = response_offset(i);
        let escaped: String = bytes.iter().map(|b| format!("\\{b:02x}")).collect();
        data.push_str(&format!("(data (i32.const {at}) \"{escaped}\")"));
        packed.push(((bytes.len() as u64) << 32) | at as u64);
    }
    let [manifest, contract, event, outputs, sample] = packed.as_slice() else {
        unreachable!()
    };
    let wasm = wat::parse_str(format!(
        r#"(module (memory (export "memory") 2) {data} {exports}
        (func (export "slew_abi5") (result i32) i32.const 5)
        (func (export "slew_buffer") (param i32) (result i32) i32.const 0)
        (func (export "slew_call") (param i32) (result i64)
            i32.const 9 i32.load8_u i32.const 100 i32.eq
            if (result i64) i64.const {manifest}
            else i32.const 9 i32.load8_u i32.const 101 i32.eq
                if (result i64) i64.const {event}
                else i32.const 16 i32.load8_u i32.const 99 i32.eq
                    if (result i64) i64.const {contract}
                    else i32.const 16 i32.load8_u i32.const 111 i32.eq
                        if (result i64) {output_code} i64.const {outputs} else {sample_code} i64.const {sample} end
                    end
                end
            end))"#
    ))
    .unwrap();
    Plugin::load(&wasm).unwrap()
}

fn input_manifest() -> api::Manifest {
    use api::*;
    Manifest {
        abi: ABI_VERSION,
        id: "test.clocked".into(),
        version: "1".into(),
        name: "Clocked input".into(),
        tools: vec![Tool {
            id: "test".into(),
            name: "Test".into(),
            bounds: [[-10, -10], [10, 10]],
            ports: vec![Port {
                id: "in".into(),
                label: "Input".into(),
                at: [-10, 0],
                width: 1,
                output: false,
            }],
            graphics: vec![],
            properties: vec![],
            actions: vec![],
        }],
    }
}

fn clocked_context(plugin: Plugin) -> (Context, Id) {
    let (mut context, id) = context(plugin);
    let c = &mut Arc::make_mut(&mut context.project)
        .main_circuit_mut()
        .circuit;
    c.add_component(slew_core::Component::new(
        slew_core::Kind::Clock,
        c.component(id).unwrap().ports()[0],
    ));
    (context, id)
}

#[test]
fn deferred_graphics_only_clock_input_keeps_the_worker_awake() {
    use api::*;
    let signals = vec![slew_sim::Value::known(1, 0).into()];
    let request = Request::StableOutputs(StableEvaluation {
        tool: "test".into(),
        properties: Default::default(),
        inputs: signals.clone(),
        state: vec![],
    });
    let output = Response::StableOutputs(StableOutputs {
        outputs: signals.clone(),
        graphics: vec![Shape::Text {
            at: [0, 0],
            size: 10,
            text: "0".into(),
            color: [0, 0, 0, 255],
        }],
    });
    // Copy the single input digit to the displayed text in the response.
    let value = serde_json::to_string(&request)
        .unwrap()
        .find(r#""value":0"#)
        .unwrap()
        + 8;
    let digit = serde_json::to_string(&output)
        .unwrap()
        .find(r#""text":"0""#)
        .unwrap()
        + 8;
    let code = format!(
        "i32.const {} i32.const {value} i32.load8_u i32.store8",
        response_offset(3) + digit
    );
    let plugin = compile(
        [
            Response::Manifest(input_manifest()),
            Response::StableContract(StableContract {
                outputs: vec![],
                graphics_inputs: vec![0],
                state_inputs: None,
                no_graphics: false,
            }),
            Response::Update(Update {
                outputs: signals,
                state: vec![],
                graphics: vec![],
            }),
            output,
            Response::Error("Stateless lamp cannot sample".into()),
        ],
        &code,
        "",
        "",
    );
    let (context, id) = clocked_context(plugin);
    let mut engine = automatic(context);
    for tick in 1..=16 {
        assert_eq!(
            engine.advance_until(Some(Instant::now())),
            Some(Duration::ZERO)
        );
        let view = engine.snapshot().unwrap().view;
        assert_eq!(view.ticks, tick);
        let [Shape::Text { text, .. }] = view.plugin_graphics[&id].as_ref() else {
            panic!("Missing lamp");
        };
        assert_eq!(text, &(tick % 2).to_string());
    }
}

// One decimal state digit holds the last clock level in bit 0 and a small
// counter above it. A repeated sample at the same level is a fixed point.
fn history_context(on_edge: impl Fn(u8, bool) -> u8, exports: &str) -> Context {
    use api::*;
    let signals = vec![slew_sim::Value::known(1, 0).into()];
    let request = Request::StableTransition(StableEvaluation {
        tool: "test".into(),
        properties: Default::default(),
        inputs: signals.clone(),
        state: vec![0],
    });
    let transition = Response::StableTransition(StateTransition {
        state: vec![0],
        outputs_changed: false,
        fixed_point: true,
    });
    let request = serde_json::to_string(&request).unwrap();
    let clock = request.find(r#""value":0"#).unwrap() + 8;
    let state = request.find("[0]").unwrap() + 1;
    let dest = response_offset(4)
        + serde_json::to_string(&transition)
            .unwrap()
            .find("[0]")
            .unwrap()
        + 1;
    let mut table = String::new();
    for old in 0..10 {
        for level in [0, 1] {
            let next = if old & 1 == level {
                old
            } else {
                on_edge(old >> 1, level == 1) * 2 + level
            };
            table.push(char::from_digit(u32::from(next), 10).unwrap());
        }
    }
    // Index the table by (old state, clock), decoding both ASCII digits.
    let sample = format!(
        "i32.const {dest}
         i32.const {state} i32.load8_u i32.const 48 i32.sub i32.const 2 i32.mul
         i32.const {clock} i32.load8_u i32.const 48 i32.sub i32.add
         i32.load8_u offset=112000 i32.store8"
    );
    let plugin = compile(
        [
            Response::Manifest(input_manifest()),
            Response::StableContract(StableContract {
                outputs: vec![],
                graphics_inputs: vec![],
                state_inputs: Some(vec![0]),
                no_graphics: false,
            }),
            Response::Update(Update {
                outputs: signals.clone(),
                state: vec![0],
                graphics: vec![],
            }),
            Response::StableOutputs(StableOutputs {
                outputs: signals,
                graphics: vec![],
            }),
            transition,
        ],
        "",
        &sample,
        &format!(r#"(data (i32.const 112000) "{table}") {exports}"#),
    );
    clocked_context(plugin).0
}

#[test]
fn periodic_plugin_history_sleeps_on_the_first_return_to_the_joint_phase() {
    for period in [2, 6] {
        let mut context = history_context(|_, _| 0, "");
        if period == 6 {
            let mut slow = Component::new(slew_core::Kind::Clock, Point::new(200, 100));
            slow.sequential.low_ticks = 2;
            Arc::make_mut(&mut context.project)
                .main_circuit_mut()
                .circuit
                .add_component(slow);
        }
        let mut engine = automatic(context);
        assert_eq!(engine.sim.quiescence_period(), Some(period));
        keep_running(&mut engine, 1);
        assert!(!engine.quiescence.saw_plugin_history_mutation);
        let first = engine.sim.capture_plugin_states(1).unwrap();
        keep_running(&mut engine, 1);
        assert!(!engine.sim.plugin_states_match(&first));
        assert!(engine.quiescence.saw_plugin_history_mutation);
        assert_eq!(sleep(&mut engine), period + 1);
        assert!(engine.sim.plugin_states_match(&first));
    }
}

#[test]
fn hidden_counter_and_rising_edge_divider_cannot_sleep_after_one_clock_period() {
    for context in [
        history_context(|count, _| (count + 1) % 5, ""),
        history_context(|bit, rising| (bit + u8::from(rising)) % 2, ""),
    ] {
        let mut engine = automatic(context);
        let fingerprint = engine.sim.visible_output_fingerprint();
        keep_running(&mut engine, 1);
        for _ in 0..8 {
            let first = engine.sim.capture_plugin_states(1).unwrap();
            keep_running(&mut engine, 2);
            assert_eq!(engine.sim.visible_output_fingerprint(), fingerprint);
            assert!(!engine.sim.plugin_states_match(&first));
            assert_eq!(engine.quiescence.quiet_ticks, 1);
            assert!(!engine.quiescence.saw_plugin_history_mutation);
        }
    }
}

#[test]
fn drifting_plugin_can_sleep_once_its_counter_saturates() {
    let mut engine = automatic(history_context(|count, _| (count + 1).min(3), ""));
    // The first comparison fails at tick 3, which starts the next period.
    assert_eq!(sleep(&mut engine), 5);
}

#[test]
fn history_drift_is_remembered_when_the_last_tick_has_no_edge() {
    let mut context = history_context(|count, _| (count + 1) % 5, "");
    let circuit = &mut Arc::make_mut(&mut context.project)
        .main_circuit_mut()
        .circuit;
    let clock = circuit
        .components
        .iter_mut()
        .find(|c| c.kind == slew_core::Kind::Clock)
        .unwrap();
    clock.sequential.low_ticks = 2;
    let mut engine = automatic(context);
    // The clock stays low at ticks 1 and 4, with edges at ticks 2 and 3.
    keep_running(&mut engine, 3);
    assert!(engine.quiescence.saw_plugin_history_mutation);
    let before = engine.sim.capture_plugin_states(1).unwrap();
    // Unlimited may batch a drive-free tick with the following edge.
    assert!(engine.sim.tick());
    assert_eq!(engine.sim.pending_count(), 0);
    assert!(!engine.quiescence.observe_settled_tick(&mut engine.sim));
    assert!(engine.sim.plugin_states_match(&before));
    assert_eq!(engine.quiescence.quiet_ticks, 1);
}

#[test]
fn missing_snapshot_only_prevents_sleep_when_history_changes_after_the_baseline() {
    let mut periodic = automatic(history_context(|_, _| 0, ""));
    let (mut constant, _) = context(module(false, "", ""));
    Arc::make_mut(&mut constant.project)
        .main_circuit_mut()
        .circuit
        .add_component(Component::new(slew_core::Kind::Clock, Point::new(200, 100)));
    let mut constant = automatic(constant);
    for engine in [&mut periodic, &mut constant] {
        keep_running(engine, 1);
        // Exercise the cap with a one-byte guest and a zero-byte budget.
        engine.quiescence.plugin_baseline = engine.sim.capture_plugin_states(0);
        assert!(engine.quiescence.plugin_baseline.is_none());
    }
    assert_eq!(sleep(&mut constant), 3);
    keep_running(&mut periodic, 2);
    assert_eq!(periodic.quiescence.quiet_ticks, 1);
    assert!(periodic.quiescence.plugin_baseline.is_some());
    assert_eq!(sleep(&mut periodic), 5);
}

#[derive(Clone, Default)]
struct Recorder(Rc<RefCell<Vec<Option<PluginAudioEvent>>>>);

impl AudioSink for Recorder {
    fn push(&mut self, event: PluginAudioEvent) {
        self.0.borrow_mut().push(Some(event));
    }
    fn clear(&mut self) {
        self.0.borrow_mut().push(None);
    }
}

fn audio_exports(commands: Vec<api::audio::Command>, prepare: &str) -> String {
    use api::audio;
    let mut bytes = vec![];
    audio::write_output(
        &mut bytes,
        &audio::Output::Events {
            latest_seq: commands.last().unwrap().seq,
            commands,
        },
    )
    .unwrap();
    let encoded: String = bytes.iter().map(|b| format!("\\{b:02x}")).collect();
    format!(
        r#"
        (data (i32.const 110000) "LSA1")
        (data (i32.const 111000) "{encoded}")
        (func (export "slew_audio_version") (result i32) i32.const 1)
        (func (export "slew_audio_config") (param i32) (result i32) i32.const 0)
        (func $silent (result i64) i64.const {})
        (func (export "slew_audio_call") (param $n i32) (result i64)
            {prepare} i64.const {})"#,
        (24u64 << 32) | 110000,
        ((bytes.len() as u64) << 32) | 111000
    )
}

#[test]
fn audio_commands_from_otherwise_silent_commits_prevent_quiescence() {
    use api::audio::{self, CommandKind};
    // Publish one Stop per edge. The counter in the opaque state supplies
    // both the LSA1 latest sequence and the command sequence.
    let exports = audio_exports(
        vec![audio::Command {
            seq: 1,
            kind: CommandKind::Stop,
        }],
        "(local $seq i32)
         i32.const 12 i32.load8_u i32.const 1 i32.shr_u local.tee $seq
         i32.const 4 i32.load8_u i32.le_u if call $silent return end
         i32.const 111008 local.get $seq i32.store8
         i32.const 111024 local.get $seq i32.store8",
    );
    let mut engine = automatic(history_context(|count, _| (count + 1).min(4), &exports));
    let sink = Recorder::default();
    engine.audio = Box::new(sink.clone());
    for seq in 1..=4 {
        keep_running(&mut engine, 1);
        let events = sink.0.take();
        let [Some(event)] = events.as_slice() else {
            panic!("expected one audio command")
        };
        assert_eq!(
            event.command,
            audio::Command {
                seq,
                kind: CommandKind::Stop
            }
        );
        assert_eq!(engine.quiescence.quiet_ticks, 0);
        assert!(engine.quiescence.plugin_baseline.is_none());
    }
    assert_eq!(sleep(&mut engine), 7);
    assert!(sink.0.take().is_empty());
}

// Echo the Unix seconds from the action into a text shape, so the test
// observes the guest response through the same snapshot as the canvas.
fn clock_plugin() -> Plugin {
    let manifest = serde_json::json!({
        "type": "manifest", "data": {
            "abi": api::ABI_VERSION,
            "id": "test.clock", "version": "1", "name": "Clock",
            "tools": [{
                "id": "display", "name": "Display", "bounds": [[0,0],[100,20]],
                "ports": [], "properties": [], "graphics": [],
                "actions": [{"id": "sync", "label": "Sync", "argument": "UTC"}]
            }]
        }
    });
    let metadata = r#"{"clocks":[{"tool":"display","action":"sync"}]}"#;
    // Encode each decimal digit as a single byte in explicit state, so a fresh
    // Stable VM can render it without access to the action VM's memory.
    let graphics = vec![api::Shape::Text {
        at: [0, 0],
        size: 10,
        color: [0, 0, 0, 255],
        text: "0000000000".into(),
    }];
    let update = serde_json::to_string(&api::Response::Update(api::Update {
        state: vec![0; 10],
        outputs: vec![],
        graphics: graphics.clone(),
    }))
    .unwrap();
    let outputs = serde_json::to_string(&api::Response::StableOutputs(api::StableOutputs {
        outputs: vec![],
        graphics,
    }))
    .unwrap();
    let transition =
        serde_json::to_string(&api::Response::StableTransition(api::StateTransition {
            state: vec![0; 10],
            outputs_changed: false,
            fixed_point: true,
        }))
        .unwrap();
    let zeros = "0,0,0,0,0,0,0,0,0,0";
    let stored = 16384 + update.find(zeros).unwrap();
    let rendered = 24576 + outputs.find("0000000000").unwrap();
    let sampled = 28672 + transition.find(zeros).unwrap();
    let digits = 16384 + update.find("0000000000").unwrap();
    let mut data = String::new();
    let mut add = |at: usize, json: &str| {
        let bytes: String = json.bytes().map(|b| format!("\\{b:02x}")).collect();
        data.push_str(&format!("(data (i32.const {at}) \"{bytes}\")"));
        ((json.len() as u64) << 32) | at as u64
    };
    let manifest = add(8192, &manifest.to_string());
    let metadata = add(12288, metadata);
    let update = add(16384, &update);
    let contract = add(
        20480,
        r#"{"type":"stable_contract","data":{"outputs":[],"graphics_inputs":[],"state_inputs":[]}}"#,
    );
    let outputs = add(24576, &outputs);
    let transition = add(28672, &transition);
    // Stable requests end in the 19 bytes of decimal digits and commas, then ]}}.
    let tail = zeros.len() + 3;
    // Locate "unix" within the escaped {"unix_seconds":...} argument.
    let marker = u32::from_le_bytes(*b"unix");
    let skip = r#"unix_seconds\":"#.len();
    let wasm = wat::parse_str(format!(r#"(module (memory (export "memory") 1) {data}
        (func (export "slew_abi5") (result i32) i32.const 5)
        (func (export "slew_wall_clock_version") (result i32) i32.const 1)
        (func (export "slew_wall_clock") (result i64) i64.const {metadata})
        (func (export "slew_buffer") (param i32) (result i32) i32.const 0)
        (func (export "slew_call") (param $n i32) (result i64) (local $p i32)
            i32.const 9 i32.load8_u i32.const 100 i32.eq if i64.const {manifest} return end
            i32.const 9 i32.load8_u i32.const 101 i32.ne if
                i32.const 16 i32.load8_u i32.const 99 i32.eq if i64.const {contract} return end
                i32.const {sampled} local.get $n i32.const {tail} i32.sub i32.const 19 memory.copy
                i32.const 16 i32.load8_u i32.const 116 i32.eq if i64.const {transition} return end
                loop $render
                    i32.const {rendered} local.get $p i32.add
                    i32.const {sampled} local.get $p i32.const 2 i32.mul i32.add i32.load8_u i32.store8
                    local.get $p i32.const 1 i32.add local.tee $p i32.const 10 i32.lt_u br_if $render
                end
                i64.const {outputs} return
            end
            loop $scan
                local.get $p i32.load i32.const {marker} i32.eq if
                    i32.const {digits} local.get $p i32.const {skip} i32.add i32.const 10 memory.copy
                    i32.const 0 local.set $p
                    loop $save
                        i32.const {stored} local.get $p i32.const 2 i32.mul i32.add
                        i32.const {digits} local.get $p i32.add i32.load8_u i32.store8
                        local.get $p i32.const 1 i32.add local.tee $p i32.const 10 i32.lt_u br_if $save
                    end
                    i64.const {update} return
                end
                local.get $p i32.const 1 i32.add local.tee $p local.get $n i32.lt_u br_if $scan
            end
            i64.const {update}))"#)).unwrap();
    Plugin::load(&wasm).unwrap()
}

fn seconds(snapshot: &Snapshot, id: Id) -> u64 {
    let [api::Shape::Text { text, .. }] = snapshot.view.plugin_graphics[&id].as_ref() else {
        panic!("Missing clock display");
    };
    text.parse().unwrap()
}

#[test]
fn clock_arrives_on_open_and_wakes_idle_worker_on_the_next_second() {
    let (context, id) = context(clock_plugin());
    let (sender, receiver) = std::sync::mpsc::channel();
    let worker = Worker::new(move || {
        let _ = sender.send(());
    });
    let before = unix_time().as_secs();
    worker.shared.send(Command::Configure(context));
    let mut first = None;
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        receiver
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        if let Some(snapshot) = worker.shared.latest.lock().unwrap().take() {
            let now = seconds(&snapshot, id);
            assert!((before..=unix_time().as_secs()).contains(&now));
            if now > *first.get_or_insert(now) {
                break;
            }
        }
    }
}

#[test]
fn clock_deadlines_require_a_visible_running_opted_in_hierarchy() {
    let mut engine = super::support::pending_engine();
    super::support::finish(&mut engine);
    assert_eq!(engine.wall_clock_wait(), None);
    assert_eq!(engine.last_wall_clock, None);
    let (context, id) = context(clock_plugin());
    engine.command(Command::Configure(context));
    // This clock is a pure display. It samples state but needs no output
    // calls until a snapshot is requested.
    let report = engine.sim.settle().unwrap();
    assert_eq!(engine.sim.quiescence_period(), None);
    assert_eq!(report.evaluated_plugins, 0);
    assert!(report.sampled_plugins > 0);
    assert!(engine.wall_clock_wait().unwrap() <= Duration::from_millis(1002));
    engine.policy.visible = false;
    assert_eq!(engine.wall_clock_wait(), None);
    engine.policy.visible = true;
    engine.command(Command::Suspend(true));
    assert_eq!(engine.wall_clock_wait(), None);
    engine.command(Command::Suspend(false));
    engine.command(Command::Action(1, SimulationAction::ToggleEnabled));
    engine.command(Command::Action(1, SimulationAction::Reset));
    assert_eq!(engine.wall_clock_wait(), None);
    assert_eq!(engine.last_wall_clock, None);
    engine.command(Command::Action(1, SimulationAction::ToggleEnabled));
    for _ in 0..2 {
        assert_eq!(
            seconds(&engine.snapshot().unwrap(), id),
            engine.last_wall_clock.unwrap()
        );
        engine.command(Command::Action(1, SimulationAction::Reset));
    }
    engine.command(Command::NewDocument);
    assert_eq!(engine.wall_clock_wait(), None);
    assert_eq!(engine.last_wall_clock, None);
}

fn context(plugin: Plugin) -> (Context, Id) {
    let mut project = Project::default();
    let id = project
        .main_circuit_mut()
        .circuit
        .add_component(Component::from_plugin(
            plugin.manifest().components().remove(0),
            Point::ZERO,
        ));
    let mut plugins = Registry::default();
    plugins.insert(plugin).unwrap();
    (
        Context {
            revision: 1,
            root: project.main,
            circuit: project.main,
            project: Arc::new(project),
            path: vec![],
            language: Language::English,
            plugins,
        },
        id,
    )
}

#[test]
fn committed_audio_is_forwarded_in_order_and_lifecycle_changes_silence_it() {
    use api::audio::{self, CommandKind, Waveform};

    let commands = vec![
        audio::Command {
            seq: 1,
            kind: CommandKind::Play {
                freq_hz: 440,
                duration_ms: 250,
                waveform: Waveform::Sine,
            },
        },
        audio::Command {
            seq: 2,
            kind: CommandKind::Stop,
        },
    ];
    // Empty reset state has no audio. The first Stable transition commits both commands.
    let exports = audio_exports(
        commands.clone(),
        "local.get $n i32.const 12 i32.eq if call $silent return end",
    );
    let (context, component) = context(module_with_exports(false, "", "", &exports));
    let sink = Recorder::default();
    let mut engine = Engine {
        audio: Box::new(sink.clone()),
        ..Default::default()
    };
    engine.command(Command::Configure(context.clone()));
    assert_eq!(sink.0.take(), [None]);
    super::support::finish(&mut engine);
    let expected: Vec<_> = commands
        .into_iter()
        .map(|command| {
            Some(PluginAudioEvent {
                path: vec![],
                component,
                command,
            })
        })
        .collect();
    assert_eq!(sink.0.take(), expected);
    assert!(engine.sim.drain_audio().is_empty());

    engine.command(Command::Configure(context));
    assert!(sink.0.take().is_empty());
    engine.command(Command::Action(1, SimulationAction::Reset));
    assert_eq!(sink.0.take(), [None]);
    engine.command(Command::Action(1, SimulationAction::ToggleEnabled));
    assert_eq!(sink.0.take(), [None]);
    engine.command(Command::Action(1, SimulationAction::ToggleEnabled));
    engine.command(Command::Suspend(true));
    assert_eq!(sink.0.take(), [None]);
    engine.command(Command::NewDocument);
    assert_eq!(sink.0.take(), [None]);
}

#[test]
fn replacing_projection_releases_unread_signals_graphics_and_document() {
    let (context, id) = context(module(false, "", ""));
    let document = Arc::downgrade(&context.project);
    let mut engine = Engine::default();
    let shared = Shared::default();
    engine.dispatch(Command::Configure(context.clone()), &shared);
    for command in [
        Command::Configure(Context {
            revision: 2,
            ..context
        }),
        Command::Action(2, SimulationAction::Reset),
        Command::NewDocument,
    ] {
        super::support::finish(&mut engine);
        let snapshot = engine.snapshot().unwrap();
        let signal = Arc::downgrade(&snapshot.view.ports[&(id, 0)]);
        let graphics = Arc::downgrade(&snapshot.view.plugin_graphics[&id]);
        *shared.latest.lock().unwrap() = Some(snapshot);
        engine.dispatch(command, &shared);
        assert!(shared.latest.lock().unwrap().is_none());
        assert!(signal.upgrade().is_none());
        assert!(graphics.upgrade().is_none());
    }
    assert!(document.upgrade().is_none());
    assert!(engine.sim.view(&[]).is_none());
    assert!(engine.snapshot().is_none());
}

#[test]
fn unavailable_plugin_drives_error_and_keeps_the_worker_running() {
    let (mut context, id) = context(module(false, "", ""));
    context.plugins = Registry::default();
    let mut engine = Engine::default();
    engine.command(Command::Configure(context));
    super::support::finish(&mut engine);
    let view = engine.snapshot().unwrap().view;
    assert!(view.enabled);
    assert!(view.plugin_errors.contains_key(&id));
    assert_eq!(view.ports[&(id, 0)].binary, "E");
}

#[test]
fn runtime_fault_stays_visible_and_module_replacement_recovers() {
    assert_worker_recovery("", "", "sample failed");
}

#[test]
fn exhausted_transition_pauses_the_worker_without_publishing_state() {
    assert_worker_recovery("", "(loop $work br $work)", "fuel");
}

#[test]
fn exhausted_outputs_pause_the_worker_before_sampling() {
    assert_worker_recovery("(loop $work br $work)", "", "fuel");
}

fn assert_worker_recovery(output_code: &str, sample_code: &str, expected_error: &str) {
    let (mut context, id) = context(module(true, output_code, sample_code));
    let mut engine = Engine::default();
    engine.command(Command::Configure(context.clone()));
    for _ in 0..128 {
        engine.advance();
        if !engine.sim.enabled() {
            break;
        }
    }
    assert!(!engine.sim.enabled());
    assert!(engine.dirty);
    let view = engine.snapshot().unwrap().view;
    assert!(view.plugin_errors[&id].contains(expected_error));
    assert_eq!(view.ports[&(id, 0)].binary, "E");
    engine.command(Command::Action(1, SimulationAction::ToggleEnabled));
    engine.advance();
    assert!(!engine.sim.enabled());
    let mut plugins = Registry::default();
    plugins.insert(module(false, "", "")).unwrap();
    context.plugins = plugins;
    engine.command(Command::Configure(context));
    engine.command(Command::Action(1, SimulationAction::ToggleEnabled));
    super::support::finish(&mut engine);
    assert!(engine.snapshot().unwrap().view.plugin_errors.is_empty());
    assert_eq!(
        engine
            .sim
            .view(&[])
            .unwrap()
            .port_value(id, 0)
            .unwrap()
            .number(),
        Some(1)
    );
    engine.command(Command::Action(1, SimulationAction::Reset));
    super::support::finish(&mut engine);
    assert_eq!(
        engine
            .sim
            .view(&[])
            .unwrap()
            .port_value(id, 0)
            .unwrap()
            .number(),
        Some(1)
    );
}

#[test]
fn deferred_raster_fault_pauses_at_snapshot_and_publishes_error_drives() {
    let exports = r#"
        (func (export "slew_raster_version") (result i32) i32.const 1)
        (func (export "slew_raster_config") (param i32) (result i32) i32.const 0)
        (func (export "slew_raster_call") (param i32) (result i64) unreachable)"#;
    let (context, id) = context(module_with_exports(false, "", "", exports));
    let mut engine = Engine::default();
    engine.command(Command::Configure(context));
    super::support::finish(&mut engine);
    assert!(engine.sim.runtime_plugin_failure().is_none());
    let view = engine.snapshot().unwrap().view;
    assert!(!view.enabled);
    assert_eq!(view.ports[&(id, 0)].binary, "E");
    assert!(view.plugin_graphics[&id].is_empty());
    assert!(view.plugin_rasters.is_empty());
    assert_eq!(
        view.plugin_errors[&id],
        engine.sim.runtime_plugin_failure().unwrap()
    );
    assert_eq!(view.plugin_error_count, 1);
    engine.command(Command::Action(1, SimulationAction::ToggleEnabled));
    assert!(!engine.sim.enabled());
}
