//! Value inspection at the pointer. Prefer the nearest terminal over a wire below it.
use super::{Editor, ProjectObserver};
use crate::{RectF, SignalView, Vec2F, bounds, i18n::tr, plugins, tf};
use slew_core::{
    Arithmetic, Component, FlipFlop, Id, Kind, LatchRole, MatrixInput, MemoryInterface, MemoryRole,
    Plexer, PlexerRole, Point, TransistorType, Wire, plugin::api::presentation::Library,
};

pub struct SignalHover<'a> {
    pub label: Option<String>,
    pub signal: Option<&'a SignalView>,
}
/// World geometry reused between uncaptured pointer samples. Preserve the
/// editor's ordering (nearest terminal, topmost body, then topmost wire).
#[derive(Default)]
pub struct HoverIndex {
    source: Option<(u64, Id, crate::BaseVisibility)>,
    last: Option<(Vec2F, f32, HoverHit)>,
    extent: RectF,
    ports: Vec<(Point, Id, usize)>,
    bodies: Vec<(RectF, Id)>,
    underlays: Vec<usize>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct HoverHit {
    pub port: Option<(Point, Id, usize)>,
    pub body: Option<Id>,
    pub wire: Option<Wire>,
}

impl HoverIndex {
    pub fn invalidate(&mut self) {
        self.source = None;
        self.last = None;
    }
    pub fn pick(
        &mut self,
        editor: &Editor<impl ProjectObserver>,
        world: Vec2F,
        tolerance: f32,
    ) -> HoverHit {
        let session = &editor.session;
        let key = (
            session.circuit_revision(),
            session.context.active,
            editor.base_visibility,
        );
        if self.source == Some(key)
            && let Some((point, t, hit)) = self.last
            && point == world
            && t == tolerance
        {
            return hit;
        }
        if self.source != Some(key) {
            self.last = None;
            self.ports.clear();
            self.bodies.clear();
            self.underlays.clear();
            for (i, c) in session.circuit.components.iter().enumerate() {
                if !editor.base_visibility.shows(c.kind) {
                    continue;
                }
                if matches!(c.kind, Kind::Frame | Kind::Callout) {
                    self.underlays.push(i);
                    continue;
                }
                self.bodies.push((bounds::bounds(c), c.id));
                self.ports
                    .extend(c.ports().into_iter().enumerate().map(|(i, p)| (p, c.id, i)));
            }
            let mut extent = RectF::EMPTY;
            for (r, _) in &self.bodies {
                extent.extend_with(r.min);
                extent.extend_with(r.max);
            }
            for &(p, _, _) in &self.ports {
                extent.extend_with(bounds::pos(p));
            }
            for w in &session.circuit.wires {
                extent.extend_with(bounds::pos(w.a));
                extent.extend_with(bounds::pos(w.b));
            }
            self.extent = extent;
            self.source = Some(key);
        }
        if self.underlays.is_empty() && !self.extent.expand(tolerance).contains(world.to_point()) {
            return HoverHit::default();
        }
        let distance = |p| (bounds::pos(p).to_vec() - world).length_sq();
        let port = self
            .ports
            .iter()
            .copied()
            .filter(|&(p, _, _)| distance(p) <= tolerance * tolerance)
            .min_by(|a, b| distance(a.0).total_cmp(&distance(b.0)));
        let body = self
            .bodies
            .iter()
            .rev()
            .find(|(r, _)| r.expand(tolerance * 0.3).contains(world.to_point()))
            .map(|&(_, id)| id);
        let wire = session
            .circuit
            .wires
            .iter()
            .rev()
            .find(|w| {
                let r = RectF::from_points(bounds::pos(w.a), bounds::pos(w.b));
                r.expand(tolerance).contains(world.to_point())
                    && bounds::wire_distance(**w, world) <= tolerance
            })
            .copied();
        let body = if body.is_none() && wire.is_none() && port.is_none() {
            self.underlays.iter().rev().find_map(|&i| {
                let c = &session.circuit.components[i];
                editor
                    .annotation_hit(c, world.to_point(), tolerance)
                    .then_some(c.id)
            })
        } else {
            body
        };
        let hit = HoverHit { port, body, wire };
        self.last = Some((world, tolerance, hit));
        hit
    }
}

impl<O: ProjectObserver> Editor<O> {
    pub fn signal_hover(
        &self,
        world: Vec2F,
        tolerance: f32,
        libraries: &[Library],
    ) -> Option<SignalHover<'_>> {
        self.hover_value(
            HoverIndex::default().pick(self, world, tolerance),
            libraries,
        )
    }

    pub fn hover_value(&self, hit: HoverHit, libraries: &[Library]) -> Option<SignalHover<'_>> {
        if let Some((_, id, index)) = hit.port {
            let c = self.session.circuit.component(id)?;
            let name = port_name(c, index, libraries);
            let signal = self
                .simulation
                .view
                .ports
                .get(&(c.id, index))
                .map(AsRef::as_ref);
            let label = if signal.is_none()
                && let Some(bits) = c.port_width(index)
            {
                tf!("{} · {} bit(s)", name, bits)
            } else {
                name
            };
            Some(SignalHover {
                label: Some(label),
                signal,
            })
        } else {
            let id = hit.body.or_else(|| hit.wire.map(|w| w.id))?;
            let signal = self
                .simulation
                .view
                .wires
                .get(&id)
                .or_else(|| self.simulation.view.ports.get(&(id, 0)))?;
            Some(SignalHover {
                label: None,
                signal: Some(signal),
            })
        }
    }
}
fn port_name(c: &Component, index: usize, libraries: &[Library]) -> String {
    match c.kind {
        Kind::Plugin => {
            let p = c.plugin.as_ref().expect("component with plugin ports");
            plugins::text(plugins::metadata(libraries, c), &p.tool.ports[index].label).to_owned()
        }
        Kind::Subcircuit(_) => {
            let p = &c.interface.ports[index];
            let name = if p.label.is_empty() {
                tf!("Pin #{}", p.pin)
            } else {
                p.label.clone()
            };
            format!(
                "{} · {}",
                name,
                tr(if p.output { "Output" } else { "Input" })
            )
        }
        Kind::Plexer(_) => plexers_label(c, c.plexer_terminals()[index].role),
        Kind::Arithmetic(_) => arithmetic_label(c, index),
        Kind::Parity(_) => parity_label(c, index),
        Kind::Transistor | Kind::TransmissionGate => tr(transistors_label(c, index)).to_owned(),
        Kind::PullResistor | Kind::ControlledBuffer | Kind::ControlledInverter => {
            tr(bus_label(c, index)).to_owned()
        }
        Kind::Latch(_) => tr(latches_label(c, index)).to_owned(),
        Kind::PlaRom => tr(pla_label(index)).to_owned(),
        Kind::Rom | Kind::Ram => tr(memory_label(c, index)).to_owned(),
        Kind::Clock
        | Kind::Register
        | Kind::Counter
        | Kind::ShiftRegister
        | Kind::FlipFlop(_)
        | Kind::Random => tr(sequential_label(c, index)).to_owned(),
        Kind::Button
        | Kind::Switch
        | Kind::DipSwitch
        | Kind::Slider
        | Kind::Joystick
        | Kind::Keyboard
        | Kind::Tty
        | Kind::Led
        | Kind::SevenSegment
        | Kind::HexDisplay
        | Kind::RgbLed
        | Kind::BitSlice
        | Kind::ReductionGate
        | Kind::ResetPulse
        | Kind::LedBar
        | Kind::Breakpoint
        | Kind::DotMatrix => tr(io_label(c, index)).to_owned(),
        Kind::Gate(_)
        | Kind::Pin
        | Kind::Tunnel
        | Kind::Text
        | Kind::Frame
        | Kind::Constant
        | Kind::Power
        | Kind::Ground
        | Kind::Probe
        | Kind::Splitter
        | Kind::Callout
        | Kind::BitExtender => tr(c.kind.name()).to_owned(),
    }
}

fn arithmetic_label(c: &Component, index: usize) -> String {
    if c.kind == Kind::Arithmetic(Arithmetic::BitAdder) && index > 0 {
        return tf!("Input {}", index - 1);
    }
    tr(match (c.kind, index) {
        (Kind::Arithmetic(Arithmetic::BitAdder), 0) => "Bit count",
        (Kind::Arithmetic(Arithmetic::BitFinder), 0) => "Bit index",
        (Kind::Arithmetic(Arithmetic::BitFinder), 1) => "Data input",
        (Kind::Arithmetic(Arithmetic::BitFinder), 2) => "Found",
        (Kind::Arithmetic(Arithmetic::Comparator), 0) => "Equal",
        (Kind::Arithmetic(Arithmetic::Comparator), 3) => "Greater than",
        (Kind::Arithmetic(Arithmetic::Comparator), 4) => "Less than",
        (Kind::Arithmetic(Arithmetic::Adder), 3) => "Carry in",
        (Kind::Arithmetic(Arithmetic::Adder), 4) => "Carry out",
        (Kind::Arithmetic(Arithmetic::Subtractor), 3) => "Borrow in",
        (Kind::Arithmetic(Arithmetic::Subtractor), 4) => "Borrow out",
        (Kind::Arithmetic(Arithmetic::Multiplier), 0) => "Product low",
        (Kind::Arithmetic(Arithmetic::Multiplier), 3) => "Addend",
        (Kind::Arithmetic(Arithmetic::Multiplier), 4) => "Product high",
        (Kind::Arithmetic(Arithmetic::Divider), 0) => "Quotient",
        (Kind::Arithmetic(Arithmetic::Divider), 1) => "Dividend low",
        (Kind::Arithmetic(Arithmetic::Divider), 2) => "Divisor",
        (Kind::Arithmetic(Arithmetic::Divider), 3) => "Dividend high",
        (Kind::Arithmetic(Arithmetic::Divider), 4) => "Remainder",
        (Kind::Arithmetic(Arithmetic::Negator), 1) => "Data input",
        (Kind::Arithmetic(Arithmetic::Shifter), 1) => "Data input",
        (Kind::Arithmetic(Arithmetic::Shifter), 2) => "Shift amount",
        (_, 0) => "Result",
        (_, 1) => "Operand A",
        (_, 2) => "Operand B",
        _ => "Port",
    })
    .to_owned()
}

fn plexers_label(c: &Component, role: PlexerRole) -> String {
    match (c.kind, role) {
        (Kind::Plexer(Plexer::DisplayDecoder), PlexerRole::Output(i)) => {
            return tf!("Segment {}", i);
        }
        (Kind::Plexer(Plexer::DisplayDecoder), PlexerRole::Enable) => {
            return tr("Enable (0 holds outputs)").into();
        }
        (Kind::Plexer(Plexer::BitSelector), PlexerRole::Input(0)) => {
            return tr("Data input").into();
        }
        (Kind::Plexer(Plexer::BitSelector), PlexerRole::Select) => return tr("Group index").into(),
        _ => {}
    }
    match role {
        PlexerRole::Input(i) => tf!("Input {}", i),
        PlexerRole::Output(i) => tf!("Output {}", i),
        PlexerRole::Select => tr("Select").into(),
        PlexerRole::Enable => tr("Enable").into(),
        PlexerRole::Group => tr("Group signal").into(),
        PlexerRole::EnableOut => tr("Enable output").into(),
        PlexerRole::LampTest => tr("Lamp test (LT, active low)").into(),
        PlexerRole::Blanking => tr("Blanking (BI, active low)").into(),
        PlexerRole::ZeroBlanking => tr("Zero blanking (RBI, active low)").into(),
    }
}

fn parity_label(c: &Component, index: usize) -> String {
    if index == 0 {
        tr("Output").into()
    } else if c.parity_negated((index - 1) as u8) {
        tf!("Input {} (inverted)", index)
    } else {
        tf!("Input {}", index)
    }
}

fn transistors_label(c: &Component, index: usize) -> &'static str {
    match index {
        0 => "Output",
        1 => "Data input",
        3 => "N control (active high)",
        _ if c.kind == Kind::TransmissionGate
            || c.transistor.transistor_type == TransistorType::P =>
        {
            "P control (active low)"
        }
        _ => "N control (active high)",
    }
}

fn bus_label(c: &Component, index: usize) -> &'static str {
    if c.kind == Kind::PullResistor {
        "Pull"
    } else {
        match index {
            0 => "Output",
            1 => "Data input",
            _ if c.bus.negate_control => "Enable (active low)",
            _ => "Enable (active high)",
        }
    }
}

fn latches_label(c: &Component, index: usize) -> &'static str {
    match c.latch_terminals()[index].0 {
        LatchRole::Q => "Q",
        LatchRole::NotQ => "/Q",
        LatchRole::Enable => "Enable",
        LatchRole::D => "D",
        LatchRole::S => "S",
        LatchRole::R => "R",
        LatchRole::Preset => "Preset: set all bits",
        LatchRole::Clear => "Clear: reset to zero",
    }
}

fn pla_label(index: usize) -> &'static str {
    match index {
        0 => "Output",
        1 => "Input",
        _ => "Chip select",
    }
}

fn memory_label(c: &Component, index: usize) -> &'static str {
    match c.memory_terminals()[index].role {
        MemoryRole::Data
            if c.kind == Kind::Ram && c.memory.interface != MemoryInterface::Separate =>
        {
            "Bidirectional data"
        }
        MemoryRole::Data => "Q",
        MemoryRole::Address => "Address",
        MemoryRole::Input => "D",
        MemoryRole::Select => "Chip select",
        MemoryRole::Clock => "Clock",
        MemoryRole::Load => "Load: 0 writes; otherwise reads",
        MemoryRole::Store => "Store: 0 holds data",
        MemoryRole::Clear => "Clear: reset to zero",
    }
}

fn sequential_label(c: &Component, index: usize) -> &'static str {
    match c.kind {
        Kind::Clock => "Clock",
        Kind::Random => [
            "Q",
            "Enable: 0 holds data",
            "Clock",
            "Clear: restart from seed",
        ][index],
        Kind::Counter => match index {
            0 => "Q",
            1 => "D",
            2 => "Clock",
            3 if c.sequential.counter_old => "Load: 1 loads when Count=0, otherwise decrements",
            3 => "Load: 1 loads data",
            4 if c.sequential.counter_old => "Count: 0 holds or loads; otherwise counts",
            4 => "Reverse: 1 counts down",
            5 => "Carry: count is at the directional limit",
            6 => "Preset: set all bits",
            7 => "Clear: reset to zero",
            _ => "Enable: 0 stops counting",
        },
        Kind::ShiftRegister => [
            "Q",
            "D",
            "Clock",
            "Mode: 0 holds; 1 shifts toward bit 0; 2 shifts toward the high bit; 3 loads data",
            "Clear: reset to zero",
        ][index],
        Kind::Register => [
            "Q",
            "D",
            "Clock",
            "Enable: 0 holds data",
            "Chip select",
            "Preset: set all bits",
            "Clear: reset to zero",
        ][index],
        Kind::FlipFlop(ff) => {
            let count = if ff.paired() { 7 } else { 6 };
            if index == count - 1 {
                "Clear: reset to zero"
            } else if index == count - 2 {
                "Preset: set all bits"
            } else {
                match index {
                    0 => "Q",
                    1 => "/Q",
                    2 => "Clock",
                    3 => match ff {
                        FlipFlop::D => "D",
                        FlipFlop::T => "T",
                        FlipFlop::Jk => "J",
                        FlipFlop::Sr => "S",
                    },
                    _ => {
                        if ff == FlipFlop::Jk {
                            "K"
                        } else {
                            "R"
                        }
                    }
                }
            }
        }
        _ => "",
    }
}

fn io_label(c: &Component, index: usize) -> &'static str {
    match c.kind {
        Kind::Keyboard => [
            "Character",
            "Character available",
            "Clock",
            "Read enable",
            "Clear",
        ][index],
        Kind::Tty => ["Character", "Clock", "Write enable", "Clear"][index],
        Kind::Joystick => {
            if index == 0 {
                "X"
            } else {
                "Y"
            }
        }
        Kind::Button | Kind::DipSwitch | Kind::Slider => "Output",
        Kind::Switch => {
            if index == 0 {
                "Output"
            } else {
                "Input"
            }
        }
        Kind::Led | Kind::LedBar => "Input",
        Kind::ResetPulse => "Output",
        Kind::BitSlice | Kind::ReductionGate => ["Input", "Output"][index],
        Kind::Breakpoint => match c.breakpoint.mode {
            slew_core::BreakpointMode::Trigger => "Breakpoint trigger",
            slew_core::BreakpointMode::AssertEqual => ["Actual", "Expected", "Enable"][index],
        },
        Kind::RgbLed => ["Red", "Green", "Blue"][index],
        Kind::DotMatrix => match c.io.matrix_input {
            MatrixInput::Columns => "Column data",
            MatrixInput::Rows => "Row data",
            MatrixInput::Select => {
                if index == 0 {
                    "Column data"
                } else {
                    "Row selection"
                }
            }
        },
        Kind::HexDisplay => {
            if index == 0 {
                "Hexadecimal input"
            } else {
                "Decimal point"
            }
        }
        Kind::SevenSegment => [
            "Middle segment (g)",
            "Upper-left segment (f)",
            "Top segment (a)",
            "Upper-right segment (b)",
            "Lower-left segment (e)",
            "Bottom segment (d)",
            "Lower-right segment (c)",
            "Decimal point",
        ][index],
        _ => "",
    }
}
