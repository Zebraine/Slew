use super::*;
use crate::{native::IdentityAssignments, parse_native, serialize_native};
use slew_core::{FlipFlop, Parity, Point, Project, Pull};

fn part(kind: Kind) -> Component {
    Component::new(kind, Point::ZERO)
}

fn bounds(kind: Kind, first: u8, last: u8, set: impl Fn(&mut Component, u8)) {
    let mut c = part(kind);
    for value in [first - 1, first, last, last + 1] {
        set(&mut c, value);
        assert_eq!(
            common(&c).and_then(|_| electrical(&c)).is_ok(),
            (first..=last).contains(&value),
            "{kind:?} at {value}"
        );
    }
}

#[test]
fn gates_and_parity_have_distinct_input_limits() {
    for gate in [Gate::And, Gate::Not] {
        bounds(Kind::Gate(gate), 2, Gate::MAX_INPUTS, |c, n| {
            c.gate_options.inputs = n
        });
    }
    bounds(Kind::Parity(Parity::Odd), 2, 32, |c, n| c.parity.inputs = n);
}

#[test]
fn latches_and_flip_flops_check_their_own_controls() {
    let mut latch = part(Kind::Latch(Latch::Sr));
    latch.latch_enable = LatchEnable::None;
    electrical(&latch).unwrap();
    latch.kind = Kind::Latch(Latch::D);
    assert!(electrical(&latch).is_err());
    latch.latch_enable = LatchEnable::Low;
    electrical(&latch).unwrap();
    latch.facing = Facing::South;
    assert!(electrical(&latch).is_err());
    bounds(latch.kind, 1, 1, |c, n| c.bits = n);

    let mut flip = part(Kind::FlipFlop(FlipFlop::D));
    flip.sequential.new_layout = false;
    assert!(electrical(&flip).is_err());
    flip.sequential.controls = ControlPosition::Legacy;
    electrical(&flip).unwrap();
    flip.bits = 2;
    assert!(electrical(&flip).is_err());
}

#[test]
fn storage_edges_orientation_and_counter_mask() {
    for kind in [
        Kind::Random,
        Kind::ShiftRegister,
        Kind::Counter,
        Kind::Register,
    ] {
        let mut c = part(kind);
        c.sequential.trigger = Trigger::Low;
        assert_eq!(electrical(&c).is_ok(), kind == Kind::Register);
        c.sequential.trigger = Trigger::Falling;
        electrical(&c).unwrap();
        c.facing = Facing::North;
        assert!(electrical(&c).is_err());
    }
    bounds(Kind::ShiftRegister, 1, 32, |c, n| c.bits = n);
    let mut counter = part(Kind::Counter);
    counter.sequential.counter_max = 256;
    assert!(electrical(&counter).is_err());
    counter.bits = 32;
    counter.sequential.counter_max = u32::MAX;
    electrical(&counter).unwrap();
}

#[test]
fn clock_both_durations_are_bounded_and_rotation_is_allowed() {
    let mut c = part(Kind::Clock);
    c.facing = Facing::South;
    for (high, low, ok) in [(1, 65_535, true), (0, 1, false), (1, 65_536, false)] {
        c.sequential.high_ticks = high;
        c.sequential.low_ticks = low;
        assert_eq!(electrical(&c).is_ok(), ok);
    }
    bounds(Kind::Clock, 1, 1, |c, n| c.bits = n);
}

#[test]
fn arithmetic_and_plexers_check_only_applicable_widths() {
    bounds(Kind::Arithmetic(Arithmetic::BitAdder), 1, 32, |c, n| {
        c.arithmetic.bit_inputs = n
    });
    let mut adder = part(Kind::Arithmetic(Arithmetic::Adder));
    adder.arithmetic.bit_inputs = 0;
    electrical(&adder).unwrap();
    adder.facing = Facing::West;
    assert!(electrical(&adder).is_err());

    bounds(Kind::Plexer(Plexer::Multiplexer), 1, 5, |c, n| {
        c.plexing.select_bits = n
    });
    bounds(Kind::Plexer(Plexer::BitSelector), 1, 32, |c, n| {
        c.plexing.select_bits = 0;
        c.plexing.group_bits = n;
    });
    for kind in [
        Plexer::Decoder,
        Plexer::PriorityEncoder,
        Plexer::DisplayDecoder,
    ] {
        bounds(Kind::Plexer(kind), 1, 1, |c, n| c.bits = n);
    }
}

#[test]
fn only_controlled_inverters_reject_medium_size() {
    let mut c = part(Kind::ControlledInverter);
    c.bus.size = GateSize::Wide;
    electrical(&c).unwrap();
    c.bus.size = GateSize::Medium;
    assert!(electrical(&c).is_err());
    c.kind = Kind::ControlledBuffer;
    electrical(&c).unwrap();
    c.kind = Kind::PullResistor;
    for pull in Pull::ALL {
        c.bus.pull = pull;
        electrical(&c).unwrap();
    }
}

#[test]
fn memory_widths_orientation_interfaces_and_volatile_ram() {
    for kind in [Kind::Rom, Kind::Ram] {
        bounds(kind, 1, 32, |c, n| c.bits = n);
        bounds(kind, 2, 24, |c, n| c.memory.address_bits = n);
        let mut c = part(kind);
        c.facing = Facing::West;
        assert!(electrical(&c).is_err());
        c.facing = Facing::East;
        for interface in MemoryInterface::ALL {
            c.memory.interface = interface;
            assert_eq!(
                electrical(&c).is_ok(),
                kind == Kind::Ram || interface == MemoryInterface::SharedSync
            );
        }
    }
    let mut ram = part(Kind::Ram);
    ram.memory.contents.set(0, 1);
    assert_eq!(
        electrical(&ram),
        Err(Invalid("RAM runtime contents cannot be saved in a circuit"))
    );
}

#[test]
fn rom_runs_check_the_end_address_word_mask_and_final_zero() {
    let mut rom = part(Kind::Rom);
    rom.memory.address_bits = 2;
    rom.bits = 3;
    rom.memory.contents.fill(1, 4, 7);
    electrical(&rom).unwrap();
    rom.memory.contents.set(3, 8);
    assert!(electrical(&rom).is_err());
    rom.memory.contents.fill(3, 5, 7);
    assert!(electrical(&rom).is_err());
    rom.memory.address_bits = 24;
    rom.bits = 32;
    rom.memory.contents.fill(0, 1 << 24, u32::MAX);
    electrical(&rom).unwrap();

    // MemoryContents always closes its runs, so feed the malformed stream directly.
    assert_eq!(
        rom_contents([(1, 7), (4, 1)].into_iter(), 4, 7),
        Err(Invalid("ROM contents exceed memory capacity"))
    );
}

#[test]
fn io_widths_and_values_follow_the_component_kind() {
    for (kind, first, last) in [
        (Kind::Switch, 1, 32),
        (Kind::Joystick, 2, 5),
        (Kind::Button, 1, 1),
        (Kind::RgbLed, 1, 1),
        (Kind::HexDisplay, 4, 4),
        (Kind::LedBar, 2, 32),
    ] {
        bounds(kind, first, last, |c, n| c.bits = n);
    }
    bounds(Kind::DipSwitch, 1, 32, |c, n| c.io.switch_count = n);
    let mut slider = part(Kind::Slider);
    slider.io.slider_value = slider.slider_max();
    electrical(&slider).unwrap();
    slider.io.slider_value += 1;
    assert!(electrical(&slider).is_err());

    bounds(Kind::DotMatrix, 1, 32, |c, n| c.io.matrix_rows = n);
    bounds(Kind::DotMatrix, 1, 32, |c, n| c.io.matrix_columns = n);
    let mut matrix = part(Kind::DotMatrix);
    matrix.io.matrix_persistence = i32::MAX as u32;
    electrical(&matrix).unwrap();
    matrix.io.matrix_persistence += 1;
    assert!(electrical(&matrix).is_err());
    matrix.io.matrix_persistence = 0;
    matrix.facing = Facing::West;
    assert!(electrical(&matrix).is_err());
}

#[test]
fn terminals_use_character_widths_and_edge_triggers() {
    bounds(Kind::Tty, 1, 48, |c, n| c.terminal.rows = n);
    bounds(Kind::Tty, 1, 120, |c, n| c.terminal.columns = n);
    let mut c = part(Kind::Keyboard);
    c.terminal.buffer_len = 256;
    for bits in [7, 8, 16] {
        c.bits = bits;
        assert_eq!(electrical(&c).is_ok(), bits != 8);
    }
    c.terminal.buffer_len = 257;
    assert!(electrical(&c).is_err());
    c.terminal.buffer_len = 1;
    c.terminal.trigger = Trigger::High;
    assert!(electrical(&c).is_err());
}

#[test]
fn wiring_checks_only_active_branches_and_preserves_distinct_diagnostics() {
    bounds(Kind::BitExtender, 1, 32, |c, n| c.input_bits = n);
    let mut constant = part(Kind::Constant);
    constant.bits = 32;
    constant.constant = u32::MAX;
    electrical(&constant).unwrap();
    constant.bits = 31;
    assert!(electrical(&constant).is_err());
    let mut splitter = part(Kind::Splitter);
    splitter.splitter.mapping[4] = Some(splitter.splitter.fanout);
    electrical(&splitter).unwrap();
    splitter.bits = 5;
    assert_eq!(
        electrical(&splitter),
        Err(Invalid("Invalid constant, extender or splitter properties"))
    );
    assert_eq!(wiring(&splitter), Err(Invalid("Invalid splitter mapping")));
    splitter.splitter.fanout = 0;
    assert_eq!(wiring(&splitter), Err(Invalid("Invalid splitter fanout")));
}

#[test]
fn native_extensions_keep_project_level_validation_and_legacy_rejection() {
    for kind in [
        Kind::HexDisplay,
        Kind::LedBar,
        Kind::BitSlice,
        Kind::ReductionGate,
        Kind::ResetPulse,
        Kind::Breakpoint,
        Kind::Callout,
        Kind::Frame,
    ] {
        let mut c = part(kind);
        match kind {
            Kind::HexDisplay => c.io.set_hex_digits(8),
            Kind::BitSlice => c.bit_slice.lsb = 24,
            Kind::LedBar | Kind::ReductionGate | Kind::Breakpoint => c.bits = 32,
            Kind::ResetPulse => c.reset_pulse.ticks = 65_535,
            Kind::Callout => c.callout.dx = 10_000,
            Kind::Frame => c.frame.width = 10_000,
            _ => unreachable!(),
        }
        let mut project = Project::default();
        project.main_circuit_mut().circuit.add_component(c);
        IdentityAssignments::default()
            .complete(&mut project)
            .unwrap();
        let bytes = serialize_native(&project).unwrap();
        assert_eq!(bytes[5], if kind == Kind::Frame { 3 } else { 4 });
        assert_eq!(parse_native(&bytes).unwrap(), project);
        assert!(crate::serialize(&project).is_err());
        let c = &mut project.main_circuit_mut().circuit.components[0];
        match kind {
            Kind::HexDisplay => c.io.hex_digits += 1,
            Kind::BitSlice => c.bit_slice.lsb += 1,
            Kind::LedBar | Kind::ReductionGate | Kind::Breakpoint => c.bits += 1,
            Kind::ResetPulse => c.reset_pulse.ticks += 1,
            Kind::Callout => c.callout.dx += 1,
            Kind::Frame => c.frame.width += 1,
            _ => unreachable!(),
        }
        assert!(serialize_native(&project).is_err(), "{kind:?}");
    }
}
