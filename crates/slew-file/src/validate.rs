//! Component checks shared by the native codec and the legacy attribute writers.
//! Keep diagnostics static until a codec needs to return an owned file error.
use slew_core::{
    Arithmetic, Component, ControlPosition, Facing, Gate, GateSize, Kind, Latch, LatchEnable,
    MemoryInterface, Plexer, Trigger,
};

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Invalid(pub &'static str);
type Check = Result<(), Invalid>;

/// Check the common native fields before validating any attached plugin definition.
pub(crate) fn common(c: &Component) -> Check {
    if !crate::valid_point(c.position)
        || !(1..=32).contains(&c.bits)
        || c.label.len() > 65_536
        || c.font.size == 0
        || c.font.family.is_empty()
        || c.font.family.len() > 256
    {
        return Err(Invalid("Invalid position, width, label or font"));
    }
    Ok(())
}

/// Both codecs check the common bit width before the family checks below.
/// The project validates native primitives and Frames. File schema, plugin
/// definitions and format-specific export restrictions stay in their codecs.
pub(crate) fn electrical(c: &Component) -> Check {
    match c.kind {
        Kind::Gate(_) => gates(c),
        Kind::Parity(_) => parity(c),
        Kind::Latch(_) => latches(c),
        kind if kind.is_sequential() => sequential(c),
        Kind::Arithmetic(kind) => arithmetic(c, kind),
        Kind::Plexer(kind) => plexers(c, kind),
        Kind::ControlledInverter | Kind::ControlledBuffer | Kind::PullResistor => bus(c),
        Kind::Rom | Kind::Ram => memory(c),
        kind if kind.is_io() => io(c),
        Kind::Constant | Kind::BitExtender | Kind::Splitter => {
            wiring(c).map_err(|_| Invalid("Invalid constant, extender or splitter properties"))
        }
        _ => Ok(()),
    }
}

pub(crate) fn wiring(c: &Component) -> Check {
    match c.kind {
        Kind::Constant if c.bits < 32 && c.constant >= 1 << c.bits => {
            Err(Invalid("Constant value exceeds width"))
        }
        Kind::BitExtender if !(1..=32).contains(&c.input_bits) => {
            Err(Invalid("Invalid extender input width"))
        }
        Kind::Splitter if !(1..=32).contains(&c.splitter.fanout) => {
            Err(Invalid("Invalid splitter fanout"))
        }
        Kind::Splitter
            if c.splitter.mapping[..usize::from(c.bits)]
                .iter()
                .flatten()
                .any(|&branch| branch >= c.splitter.fanout) =>
        {
            Err(Invalid("Invalid splitter mapping"))
        }
        _ => Ok(()),
    }
}

pub(crate) fn gates(c: &Component) -> Check {
    if !(2..=Gate::MAX_INPUTS).contains(&c.gate_options.inputs) {
        return Err(Invalid("Invalid gate input count"));
    }
    Ok(())
}

pub(crate) fn parity(c: &Component) -> Check {
    if !(2..=32).contains(&c.parity.inputs) {
        return Err(Invalid("Invalid parity input count"));
    }
    Ok(())
}

pub(crate) fn latches(c: &Component) -> Check {
    if c.bits != 1
        || c.facing != Facing::East
        || (c.kind == Kind::Latch(Latch::D) && c.latch_enable == LatchEnable::None)
    {
        return Err(Invalid(
            "Unsupported latch width, orientation or enable mode",
        ));
    }
    Ok(())
}

pub(crate) fn sequential(c: &Component) -> Check {
    let s = c.sequential;
    if c.kind.is_storage() && !matches!(c.kind, Kind::Latch(_)) {
        if c.facing != Facing::East || (matches!(c.kind, Kind::FlipFlop(_)) && c.bits != 1) {
            return Err(Invalid("Unsupported sequential orientation or bit width"));
        }
        if c.kind != Kind::Register && !matches!(s.trigger, Trigger::Rising | Trigger::Falling) {
            return Err(Invalid("This component requires an edge trigger"));
        }
    }
    match c.kind {
        Kind::Counter if s.counter_max > u32::MAX >> (32 - c.bits) => {
            Err(Invalid("Counter maximum exceeds its bit width"))
        }
        Kind::Clock
            if c.bits != 1
                || !(1..=65_535).contains(&s.high_ticks)
                || !(1..=65_535).contains(&s.low_ticks) =>
        {
            Err(Invalid("Invalid clock duration or width"))
        }
        Kind::FlipFlop(_) if !s.new_layout && s.controls != ControlPosition::Legacy => Err(
            Invalid("Legacy flip-flops require the legacy control layout"),
        ),
        _ => Ok(()),
    }
}

pub(crate) fn arithmetic(c: &Component, kind: Arithmetic) -> Check {
    if c.facing != Facing::East {
        return Err(Invalid("Arithmetic components have a fixed orientation"));
    }
    if kind == Arithmetic::BitAdder && !(1..=32).contains(&c.arithmetic.bit_inputs) {
        return Err(Invalid("Bit Adder input count must be 1–32"));
    }
    Ok(())
}

pub(crate) fn plexers(c: &Component, kind: Plexer) -> Check {
    let p = c.plexing;
    match kind {
        Plexer::DisplayDecoder => {
            if c.bits != 1 {
                return Err(Invalid("Display Decoder has fixed terminal widths"));
            }
        }
        Plexer::BitSelector => {
            if !(1..=32).contains(&p.group_bits) {
                return Err(Invalid("Bit Selector output bits must be 1–32"));
            }
        }
        _ if !(1..=5).contains(&p.select_bits) || (!kind.has_data_bits() && c.bits != 1) => {
            return Err(Invalid("Invalid plexer bit widths"));
        }
        _ => {}
    }
    Ok(())
}

pub(crate) fn bus(c: &Component) -> Check {
    if c.kind == Kind::ControlledInverter && c.bus.size == GateSize::Medium {
        return Err(Invalid("Unsupported controlled gate size"));
    }
    Ok(())
}

pub(crate) fn memory(c: &Component) -> Check {
    if c.facing != Facing::East || !(2..=24).contains(&c.memory.address_bits) {
        return Err(Invalid("Unsupported memory orientation or address width"));
    }
    let mut boundaries = c.memory.contents.boundaries();
    if c.kind == Kind::Ram {
        if boundaries.next().is_some() {
            return Err(Invalid("RAM runtime contents cannot be saved in a circuit"));
        }
        return Ok(());
    }
    if c.memory.interface != MemoryInterface::SharedSync {
        return Err(Invalid("ROM cannot have a RAM data interface"));
    }
    rom_contents(boundaries, c.memory_capacity(), u32::MAX >> (32 - c.bits))
}

fn rom_contents(boundaries: impl Iterator<Item = (u32, u32)>, capacity: u32, mask: u32) -> Check {
    let mut last = 0;
    for (address, value) in boundaries {
        if address > capacity || value > mask {
            return Err(Invalid("ROM contents exceed memory dimensions"));
        }
        last = value;
    }
    // A run can end exactly at capacity, but must return to implicit zero.
    if last != 0 {
        return Err(Invalid("ROM contents exceed memory capacity"));
    }
    Ok(())
}

pub(crate) fn io(c: &Component) -> Check {
    if c.kind.is_terminal() {
        return terminal(c);
    }
    let width = match c.kind {
        Kind::Switch | Kind::Slider => (1..=32).contains(&c.bits),
        Kind::Joystick => (2..=5).contains(&c.bits),
        Kind::HexDisplay => c.bits == 4,
        Kind::LedBar => (2..=32).contains(&c.bits),
        _ => c.bits == 1,
    };
    if !width || (!c.kind.rotatable() && c.facing != Facing::East) {
        return Err(Invalid("Invalid I/O width or orientation"));
    }
    match c.kind {
        Kind::DipSwitch if !(1..=32).contains(&c.io.switch_count) => {
            Err(Invalid("Invalid switch count"))
        }
        Kind::Slider if c.io.slider_value > c.slider_max() => Err(Invalid("Invalid slider value")),
        Kind::DotMatrix
            if !(1..=32).contains(&c.io.matrix_columns)
                || !(1..=32).contains(&c.io.matrix_rows)
                || c.io.matrix_persistence > i32::MAX as u32 =>
        {
            Err(Invalid("Invalid matrix dimensions or persistence"))
        }
        _ => Ok(()),
    }
}

pub(crate) fn terminal(c: &Component) -> Check {
    if !matches!(c.bits, 7 | 16)
        || c.facing != Facing::East
        || !matches!(c.terminal.trigger, Trigger::Rising | Trigger::Falling)
        || (c.kind == Kind::Keyboard && !(1..=256).contains(&c.terminal.buffer_len))
        || (c.kind == Kind::Tty
            && (!(1..=48).contains(&c.terminal.rows) || !(1..=120).contains(&c.terminal.columns)))
    {
        return Err(Invalid("Invalid character terminal attributes"));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
