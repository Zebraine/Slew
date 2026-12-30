use super::super::*;
use super::support::{example_context, finish};
use slew_core::{Component, Gate, Kind, Point};
use slew_editor::SimulationAction::*;

fn context(project: Project) -> Context {
    Context {
        revision: 1,
        root: project.main,
        circuit: project.main,
        project: Arc::new(project),
        path: vec![],
        language: Language::English,
        plugins: Registry::default(),
    }
}

fn action(engine: &mut Engine, action: SimulationAction) {
    engine.command(Command::Action(1, action));
}

fn automatic(context: Context) -> Engine {
    let mut engine = Engine::default();
    engine.command(Command::Configure(context));
    finish(&mut engine);
    action(&mut engine, SetTickRate(TickHz::UNLIMITED));
    action(&mut engine, ToggleTicks);
    engine
}

fn sleep(engine: &mut Engine) -> u64 {
    let start = engine.sim.ticks();
    for _ in 0..1024 {
        if engine.advance().is_none() || engine.sim.ticks() > start + 4096 {
            break;
        }
    }
    let ticks = engine.sim.ticks();
    assert!(
        engine.quiescence.is_sleeping(),
        "still active at {ticks} ticks"
    );
    let snapshot = engine.snapshot().unwrap();
    assert!(snapshot.view.enabled && snapshot.view.automatic_ticks);
    assert_eq!(snapshot.view.pending, 0);
    assert_eq!(snapshot.view.ticks, ticks);
    assert_eq!(engine.advance(), None);
    assert!(!engine.wanted());
    assert_eq!(engine.sim.ticks(), ticks);
    ticks
}

fn keep_running(engine: &mut Engine, ticks: u64) {
    let target = engine.sim.ticks() + ticks;
    while engine.sim.ticks() < target || engine.sim.pending_count() != 0 {
        assert_eq!(
            engine.advance_until(Some(Instant::now())),
            Some(Duration::ZERO)
        );
        assert!(!engine.quiescence.is_sleeping());
    }
}

#[test]
fn disabled_counter_and_holding_register_sleep_until_the_enable_changes() {
    let mut project = Project::default();
    let circuit = &mut project.main_circuit_mut().circuit;
    let mut counter = Component::new(Kind::Counter, Point::new(200, 200));
    counter.sequential.counter_old = false;
    let ports = counter.ports();
    let count = circuit.add_component(counter);
    let enable = circuit.add_component(Component::new(Kind::Pin, ports[8]));
    circuit.add_component(Component::new(Kind::Clock, ports[2]));
    let register = Component::new(Kind::Register, Point::new(600, 200));
    let pins = register.ports();
    circuit.add_component(register);
    circuit.add_component(Component::new(Kind::Clock, pins[2]));
    circuit.add_route(pins[0], pins[1], false);
    let mut e = automatic(context(project));
    assert_eq!(sleep(&mut e), 3);
    action(
        &mut e,
        SetInput {
            id: enable,
            value: 1,
        },
    );
    keep_running(&mut e, 16);
    assert_eq!(
        e.sim
            .view(&[])
            .unwrap()
            .stored_value(count)
            .unwrap()
            .number(),
        Some(8)
    );
    action(&mut e, ToggleInput { id: enable, bit: 0 });
    assert_eq!(sleep(&mut e), 22);
}

#[test]
fn observes_the_joint_period_and_counts_a_tick_settled_in_a_later_slice_once() {
    let mut project = Project::default();
    let circuit = &mut project.main_circuit_mut().circuit;
    circuit.add_component(Component::new(Kind::Clock, Point::ZERO));
    let mut slow = Component::new(Kind::Clock, Point::new(100, 100));
    slow.sequential.low_ticks = 2;
    circuit.add_component(slow);
    let mut e = automatic(context(project));
    assert_eq!(e.sim.quiescence_period(), Some(6));
    keep_running(&mut e, 6);
    assert_eq!(e.quiescence.quiet_ticks, 6);
    // Yield after starting the last edge, before the first propagation batch.
    assert!(e.sim.tick());
    assert!(e.sim.pending_count() > 0);
    e.quiescence.tick_in_flight = true;
    assert_eq!(sleep(&mut e), 7);
    assert_eq!(e.quiescence.quiet_ticks, 7);
}

#[test]
fn clocked_indicators_and_long_phases_remain_live_in_unlimited_mode() {
    for (kind, port, phase) in [
        (Kind::Led, 0, 1),
        (Kind::Led, 0, 4),
        (Kind::Probe, 0, 1),
        (Kind::Pin, 0, 1),
        (Kind::HexDisplay, 0, 1),
        (Kind::HexDisplay, 1, 1),
        (Kind::SevenSegment, 3, 1),
        (Kind::RgbLed, 2, 1),
        (Kind::DotMatrix, 0, 1),
        (Kind::LedBar, 0, 1),
    ] {
        let mut project = Project::default();
        let circuit = &mut project.main_circuit_mut().circuit;
        let mut indicator = Component::new(kind, Point::new(300, 300));
        indicator.output = kind == Kind::Pin;
        if kind == Kind::DotMatrix {
            indicator.io.matrix_persistence = 0;
            indicator.io.matrix_rows = 1;
            indicator.io.matrix_columns = 1;
        }
        let mut at = indicator.ports()[port];
        let bits = indicator.port_width(port).unwrap_or(1);
        let id = circuit.add_component(indicator);
        if bits > 1 {
            let mut extend = Component::new(Kind::BitExtender, at);
            extend.bits = bits;
            extend.input_bits = 1;
            at = extend.ports()[1];
            circuit.add_component(extend);
        }
        let mut clock = Component::new(Kind::Clock, at);
        clock.sequential.low_ticks = phase;
        clock.sequential.high_ticks = phase;
        circuit.add_component(clock);
        let mut e = automatic(context(project));
        for _ in 0..8 {
            keep_running(&mut e, 1);
            let read = e.sim.view(&[]).unwrap().port_value(id, port).unwrap();
            let high = e.sim.ticks() / u64::from(phase) % 2;
            assert_eq!(read.number(), Some(high as u32), "{kind:?}");
        }
        keep_running(&mut e, 64);
    }
}

#[test]
fn random_state_keeps_ticking_even_with_a_single_hidden_output_bit() {
    let mut project = Project::default();
    let c = &mut project.main_circuit_mut().circuit;
    let mut random = Component::new(Kind::Random, Point::new(300, 100));
    random.bits = 1;
    random.sequential.random_seed = 1;
    c.add_component(Component::new(Kind::Clock, random.ports()[2]));
    c.add_component(random);
    let mut engine = automatic(context(project));
    keep_running(&mut engine, 128);
    assert!(engine.quiescence.quiet_ticks <= 1);
}

#[test]
fn active_pulses_and_persistent_pixels_delay_sleep_until_they_expire() {
    let mut project = Project::default();
    let c = &mut project.main_circuit_mut().circuit;
    let mut pulse = Component::new(Kind::ResetPulse, Point::ZERO);
    pulse.reset_pulse.ticks = 9;
    let pulse = c.add_component(pulse);
    let mut matrix = Component::new(Kind::DotMatrix, Point::ZERO);
    matrix.io.matrix_columns = 1;
    matrix.io.matrix_rows = 1;
    matrix.io.matrix_persistence = 5;
    let display = c.add_component(matrix);
    let mut e = automatic(context(project));
    for start in [0, 15] {
        if start > 0 {
            action(&mut e, TriggerResetPulse { id: pulse });
            finish(&mut e);
        }
        assert_eq!(e.sim.quiescence_period(), None);
        assert_eq!(
            e.sim.view(&[]).unwrap().reset_pulse_remaining(pulse),
            Some(9)
        );
        // Tick 9 releases the pulse. The last pixel fades at tick 14.
        assert_eq!(sleep(&mut e), start + 15);
        assert_eq!(e.sim.quiescence_period(), Some(1));
        assert_eq!(
            e.sim.view(&[]).unwrap().matrix_cells(display),
            Some(vec![slew_sim::Bit::Zero])
        );
    }
}

#[test]
fn stimuli_and_controls_wake_but_rate_and_language_changes_do_not() {
    let mut project = Project::default();
    let circuit = &mut project.main_circuit_mut().circuit;
    let clock = circuit.add_component(Component::new(Kind::Clock, Point::ZERO));
    let button = circuit.add_component(Component::new(Kind::Button, Point::new(300, 100)));
    let ram = circuit.add_component(Component::new(Kind::Ram, Point::new(500, 100)));
    let mut e = automatic(context(project));
    assert_eq!(sleep(&mut e), 3);
    let mut localized = e.context.clone().unwrap();
    localized.language = Language::SimplifiedChinese;
    e.command(Command::Configure(localized));
    e.command(Command::Action(0, Reset));
    for hz in [TickHz::default(), TickHz::UNLIMITED] {
        action(&mut e, SetTickRate(hz));
        assert!(e.quiescence.is_sleeping());
        assert_eq!(sleep(&mut e), 3);
    }
    let mut image = MemoryContents::default();
    image.set(0, 42);
    e.command(Command::Memory(1, vec![], ram, image));
    assert!(!e.quiescence.is_sleeping());
    assert_eq!(sleep(&mut e), 6);
    assert_eq!(
        e.sim
            .view(&[])
            .unwrap()
            .memory_contents(ram)
            .unwrap()
            .get(0),
        42
    );
    for stimulus in [
        PressButton { id: button },
        ReleaseButtons,
        PokeClock { id: clock },
        FillMemory {
            id: ram,
            start: 0,
            end: 1,
            value: 7,
        },
        Tick,
        Reset,
    ] {
        let before = e.total_ticks;
        action(&mut e, stimulus);
        assert!(!e.quiescence.is_sleeping());
        let after = e.total_ticks;
        sleep(&mut e);
        assert_eq!(e.total_ticks, after + 3);
        assert!(e.total_ticks > before);
    }
    assert_eq!(e.sim.ticks(), 3);
    for toggle in [ToggleTicks, ToggleEnabled] {
        let before = e.sim.ticks();
        action(&mut e, toggle.clone());
        assert!(!e.quiescence.is_sleeping());
        assert_eq!(e.advance(), None);
        assert_eq!(e.sim.ticks(), before);
        action(&mut e, toggle);
        assert_eq!(sleep(&mut e), before + 3);
    }
    let mut edited = e.context.clone().unwrap();
    Arc::make_mut(&mut edited.project)
        .main_circuit_mut()
        .circuit
        .add_component(Component::new(Kind::Probe, Point::ZERO));
    e.command(Command::Configure(edited));
    keep_running(&mut e, 32);
}

#[test]
fn single_cycle_halt_sleeps_only_when_clock_history_also_stops() {
    let mut board = example_context("single-cycle.lrs");
    let circuit = &board.project.main_circuit().circuit;
    let pin = |name| {
        circuit
            .components
            .iter()
            .find(|c| c.kind == Kind::Pin && c.label == name)
            .unwrap()
            .id
    };
    let (pc, ir) = (pin("PC"), pin("IR"));
    let halted = |engine: &Engine| {
        let sim = engine.sim.view(&[]).unwrap();
        assert_eq!(sim.port_value(pc, 0).unwrap().number(), Some(0x2dc));
        assert_eq!(sim.port_value(ir, 0).unwrap().number(), Some(0x73));
        assert!(engine.sim.plugin_failures().is_empty());
    };
    // On the stock board ECALL holds the PC, but the register file still
    // commits history on every raw clock edge.
    let mut stock = automatic(board.clone());
    keep_running(&mut stock, 3200);
    halted(&stock);
    let fingerprint = stock.sim.visible_output_fingerprint();
    for _ in 0..4 {
        keep_running(&mut stock, 1);
        assert_eq!(stock.sim.visible_output_fingerprint(), fingerprint);
        assert_eq!(stock.quiescence.quiet_ticks, 0);
    }

    // Gate CLK by the board's Run signal in memory, leaving its program,
    // library snapshots, plugins and the example on disk unchanged.
    let circuit = &mut Arc::make_mut(&mut board.project).main_circuit_mut().circuit;
    let clock = circuit
        .components
        .iter_mut()
        .find(|c| c.kind == Kind::Clock)
        .unwrap();
    let mut gate = Component::new(Kind::Gate(Gate::And), clock.position);
    gate.gate_options.inputs = 2;
    clock.position = gate.ports()[1];
    let mut run = Component::new(Kind::Tunnel, gate.ports()[2]);
    run.label = "Run".into();
    circuit.add_component(run);
    circuit.add_component(gate);
    let mut gated = automatic(board);
    sleep(&mut gated);
    halted(&gated);
}
