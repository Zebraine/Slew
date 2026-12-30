use super::Value;
use super::*;
use slew_core::*;
use slew_editor::editor::supported_gate_size;
use slew_plugin_api::{
    PropertyKind,
    presentation::{Library, Presentation},
};

macro_rules! select {
    ($form:expr,$key:expr,$value:expr,$values:expr) => {
        $form.choice(tr($key), &mut $value, $values, |item| {
            tr(item.name()).into()
        })
    };
}
const SIZES: [GateSize; 3] = [GateSize::Narrow, GateSize::Medium, GateSize::Wide];

impl Form {
    pub(super) fn component(&mut self, c: &mut Component, placing: bool, libraries: &[Library]) {
        let k = c.kind;
        if let Kind::Subcircuit(id) = k {
            if !placing {
                self.button(tr("View instance"), Action::Instance(c.id), true)
            }
            self.button(tr("Open circuit"), Action::Open(id, false), true);
            self.button(tr("Edit appearance"), Action::Open(id, true), true);
            self.note(tf!(
                "{} interface pins · edit Pin components in the circuit definition",
                c.interface.ports.len()
            ));
        }
        if k.is_memory() && (!placing || k == Kind::Rom) {
            self.button(
                tr("Edit contents…"),
                Action::Dialog(Dialog::Memory { placing, id: c.id }),
                true,
            )
        }
        if k == Kind::PlaRom {
            self.button(
                tr("Edit programming table…"),
                Action::Dialog(Dialog::Pla { placing, id: c.id }),
                true,
            );
            self.note(tr(
                "Resizing preserves the upper-left connections; removed cells are discarded.",
            ))
        }
        let meta = self.plugin_source(c, libraries);
        if k.has_label() {
            if k == Kind::Text {
                self.text("Text", &mut c.label, 4096, true)
            } else {
                self.text("Label", &mut c.label, 128, false)
            }
        }
        if k.rotatable() {
            self.facing("Facing", &mut c.facing)
        }
        if k == Kind::Plugin {
            self.plugin(c, meta)
        } else if k == Kind::Callout {
            let previous = c.callout;
            let options = &mut c.callout;
            for (name, delta) in [("Delta X", &mut options.dx), ("Delta Y", &mut options.dy)] {
                self.number(
                    tr(name),
                    delta,
                    -FrameOptions::MAX..=FrameOptions::MAX,
                    false,
                    GRID.into(),
                );
            }
            if options.dx == 0 && options.dy == 0 {
                *options = previous;
            }
            self.choice(
                tr("Elbow"),
                &mut options.elbow,
                [CalloutElbow::Straight, CalloutElbow::Hv, CalloutElbow::Vh],
                |elbow| {
                    tr(match elbow {
                        CalloutElbow::Straight => "Straight",
                        CalloutElbow::Hv => "Horizontal then vertical",
                        CalloutElbow::Vh => "Vertical then horizontal",
                    })
                    .into()
                },
            );
            self.choice(
                tr("Arrow"),
                &mut options.arrow,
                [CalloutArrow::End, CalloutArrow::Both, CalloutArrow::None],
                |arrow| {
                    tr(match arrow {
                        CalloutArrow::End => "End",
                        CalloutArrow::Both => "Both",
                        CalloutArrow::None => "None",
                    })
                    .into()
                },
            );
        } else if k == Kind::Frame {
            for (key, length) in [
                ("Width", &mut c.frame.width),
                ("Height", &mut c.frame.height),
            ] {
                self.number(
                    tr(key),
                    length,
                    FrameOptions::MIN..=FrameOptions::MAX,
                    false,
                    GRID.into(),
                );
            }
            let opacity = Number {
                value: (i64::from(c.frame.fill_alpha) * 100 + 127) / 255,
                min: 0,
                max: 100,
                hex: false,
                step: 1,
                unit: Some("%"),
            };
            if let Some(Value::Number(percent)) =
                self.field(tr("Fill opacity"), Control::Number(opacity))
            {
                c.frame.fill_alpha = ((percent.clamp(0, 100) * 255 + 50) / 100) as u8;
            }
        } else {
            self.bits(c);
            self.wiring(c);
            self.logic(c);
            self.storage(c);
            self.io(c);
        }
        if k.has_label() || k == Kind::Plugin {
            self.rows
                .push(Row::Section(2, tr("Label & typography").into()));
            self.font(&mut c.font, 255);
            if k.is_annotation() {
                let mut rgba = [c.color[0], c.color[1], c.color[2], c.color_alpha];
                self.color("Color", &mut rgba);
                c.color.copy_from_slice(&rgba[..3]);
                c.color_alpha = rgba[3];
            } else if k != Kind::Tunnel {
                self.color("Color", &mut c.color)
            }
        }
        if !placing && k != Kind::Plugin {
            self.rows.push(Row::Section(3, tr("Geometry").into()));
            self.point(&mut c.position, k != Kind::Text);
            if k == Kind::Frame {
                c.position = c.frame.clamp_position(c.position);
            } else if k == Kind::Callout {
                c.position = c.callout.clamp_position(c.position);
            }
        }
    }
    fn bits(&mut self, c: &mut Component) {
        let k = c.kind;
        if matches!(
            k,
            Kind::Text
                | Kind::BitSlice
                | Kind::ResetPulse
                | Kind::Breakpoint
                | Kind::Button
                | Kind::DipSwitch
                | Kind::Led
                | Kind::SevenSegment
                | Kind::RgbLed
                | Kind::DotMatrix
                | Kind::HexDisplay
                | Kind::Keyboard
                | Kind::Tty
                | Kind::Rom
                | Kind::PlaRom
                | Kind::Ram
                | Kind::Probe
                | Kind::PullResistor
                | Kind::Subcircuit(_)
                | Kind::Clock
                | Kind::FlipFlop(_)
                | Kind::Latch(_)
                | Kind::Plexer(Plexer::Decoder | Plexer::PriorityEncoder | Plexer::DisplayDecoder)
        ) {
            return;
        }
        let key = match k {
            Kind::BitExtender => "Output bits",
            Kind::ShiftRegister => "Number of stages",
            _ => "Data bits",
        };
        if self.num(
            key,
            &mut c.bits,
            match k {
                Kind::Joystick => 2..=5,
                Kind::LedBar => 2..=32,
                _ => 1..=32,
            },
        ) {
            match k {
                Kind::Slider => c.io.slider_value = c.io.slider_value.min(c.slider_max()),
                Kind::Counter => c.sequential.counter_max = u32::MAX >> (32 - c.bits),
                Kind::Splitter => c.splitter.distribute(c.bits, c.splitter.descending),
                Kind::Constant => c.constant &= u32::MAX >> (32 - c.bits),
                _ => {}
            }
        }
    }
    fn wiring(&mut self, c: &mut Component) {
        match c.kind {
            Kind::Subcircuit(_)
            | Kind::Pin
            | Kind::Clock
            | Kind::Button
            | Kind::Switch
            | Kind::DipSwitch
            | Kind::Slider
            | Kind::Led
            | Kind::RgbLed => self.direction(
                "Label location",
                &mut c.label_facing,
                (c.kind == Kind::Button).then_some(&mut c.label_center),
            ),
            Kind::Constant => {
                self.number(
                    tr("Value (hex)"),
                    &mut c.constant,
                    0..=u32::MAX >> (32 - c.bits.clamp(1, 32)),
                    true,
                    1,
                );
            }
            Kind::Probe => {
                select!(self, "Radix", c.radix, Radix::ALL);
                self.facing("Label location", &mut c.label_facing)
            }
            Kind::BitSlice => {
                self.num("Input bits", &mut c.input_bits, 1..=32);
                c.bit_slice.lsb = c.bit_slice.lsb.min(c.input_bits - 1);
                self.num("LSB", &mut c.bit_slice.lsb, 0..=c.input_bits - 1);
                let available = c.input_bits - c.bit_slice.lsb;
                c.bits = c.bits.min(available);
                self.num("Output bits", &mut c.bits, 1..=available);
            }
            Kind::ReductionGate => {
                use ReductionOp::*;
                self.choice(
                    tr("Operation"),
                    &mut c.reduction.op,
                    [And, Or, Nand, Nor, Xor, Xnor],
                    |op| {
                        tr(match op {
                            And => "AND Gate",
                            Or => "OR Gate",
                            Nand => "NAND Gate",
                            Nor => "NOR Gate",
                            Xor => "XOR Gate",
                            Xnor => "XNOR Gate",
                        })
                        .into()
                    },
                );
            }
            Kind::ResetPulse => {
                self.num("Pulse ticks", &mut c.reset_pulse.ticks, 1..=65_535);
                self.toggle("Active high", &mut c.reset_pulse.active_high);
            }
            Kind::Breakpoint => {
                let bp = &mut c.breakpoint;
                self.choice(
                    tr("Mode"),
                    &mut bp.mode,
                    [BreakpointMode::Trigger, BreakpointMode::AssertEqual],
                    |mode| {
                        tr(match mode {
                            BreakpointMode::Trigger => "Breakpoint trigger",
                            BreakpointMode::AssertEqual => "Assert equal",
                        })
                        .into()
                    },
                );
                if bp.mode == BreakpointMode::AssertEqual {
                    self.num("Data bits", &mut c.bits, 1..=32);
                } else {
                    self.toggle("Active high", &mut bp.active_high);
                }
                self.toggle("Enabled", &mut bp.enabled);
                self.text("Message", &mut bp.message, 4096, false);
            }
            Kind::BitExtender => {
                self.num("Input bits", &mut c.input_bits, 1..=32);
                select!(self, "Extension", c.extension, Extension::ALL)
            }
            Kind::Splitter => {
                let s = &mut c.splitter;
                if self.num("Fan out", &mut s.fanout, 1..=32) {
                    s.distribute(c.bits, s.descending)
                }
                select!(self, "Appearance", s.appearance, SplitAppearance::ALL);
                let mut desc = s.descending;
                self.pair("Distribute", &mut desc, "Ascending", "Descending");
                if desc != s.descending {
                    s.distribute(c.bits, desc)
                }
                self.rows.push(Row::Mapping(c.bits.into()));
                for bit in 0..c.bits {
                    self.choice(
                        &tf!("Bit {}", bit),
                        &mut s.mapping[usize::from(bit)],
                        std::iter::once(None).chain((0..s.fanout).map(Some)),
                        |b| b.map_or_else(|| tr("None").into(), |n| tf!("Branch {}", n)),
                    )
                }
            }
            Kind::Text => {
                self.choice(
                    tr("Horizontal"),
                    &mut c.text_horizontal,
                    [
                        HorizontalAlign::Left,
                        HorizontalAlign::Center,
                        HorizontalAlign::Right,
                    ],
                    |a| tr(&format!("{a:?}")).into(),
                );
                self.choice(
                    tr("Vertical"),
                    &mut c.text_vertical,
                    [
                        VerticalAlign::Top,
                        VerticalAlign::Center,
                        VerticalAlign::Baseline,
                        VerticalAlign::Bottom,
                    ],
                    |a| tr(&format!("{a:?}")).into(),
                );
            }
            Kind::PullResistor => select!(self, "Pull direction", c.bus.pull, Pull::ALL),
            k if k.is_controlled() => {
                if k == Kind::ControlledInverter {
                    select!(
                        self,
                        "Gate size",
                        c.bus.size,
                        [GateSize::Narrow, GateSize::Wide]
                    )
                }
                self.pair(
                    "Control location",
                    &mut c.bus.control_left,
                    "Right-handed",
                    "Left-handed",
                );
                self.toggle("Negate control input", &mut c.bus.negate_control);
            }
            k if k.is_transistor() => {
                if k == Kind::Transistor {
                    select!(
                        self,
                        "Transistor type",
                        c.transistor.transistor_type,
                        TransistorType::ALL
                    )
                }
                self.pair(
                    "Gate location",
                    &mut c.transistor.gate_bottom_right,
                    "Top/Left",
                    "Bottom/Right",
                );
            }
            _ => {}
        }
        if c.kind == Kind::Pin {
            self.toggle("Output pin", &mut c.output);
            if !c.output {
                self.toggle("Three-state input", &mut c.pin.three_state);
                select!(self, "Pull behavior", c.pin.pull, PinPull::ALL)
            }
        }
    }
    fn inversions(&mut self, count: usize, mask: &mut u32) {
        self.note(tr("Invert inputs"));
        let n = Number {
            value: (*mask & (u32::MAX >> (32 - count))) as i64,
            min: 0,
            max: (1_i64 << count) - 1,
            step: 1,
            hex: true,
            unit: None,
        };
        let slot = self.slot;
        if let Some(Value::Number(v)) = self.field(tr("Hex"), Control::Number(n))
            && (0..=n.max).contains(&v)
        {
            *mask = (*mask & !(n.max as u32)) | v as u32
        }
        self.rows.push(Row::Bits(
            (0..count)
                .rev()
                .map(|i| {
                    (
                        ((n.value >> i) & 1).to_string(),
                        Action::Property(slot, Value::Number(n.value ^ (1 << i))),
                    )
                })
                .collect(),
        ))
    }
    fn logic(&mut self, c: &mut Component) {
        match c.kind {
            Kind::Gate(g) => {
                if !g.unary() {
                    self.num("Inputs", &mut c.gate_options.inputs, 2..=Gate::MAX_INPUTS);
                    if matches!(g, Gate::Xor | Gate::Xnor) {
                        self.pair(
                            "XOR mode",
                            &mut c.gate_options.xor_odd,
                            "Exactly one",
                            "Odd parity",
                        )
                    }
                    let mut mask = u32::from(c.gate_options.negated);
                    self.inversions(c.input_count() as usize, &mut mask);
                    c.gate_options.negated = mask as u8;
                }
                if g != Gate::Buffer {
                    let initial = supported_gate_size(g, c.gate_options.size);
                    let mut size = initial;
                    select!(
                        self,
                        "Gate size",
                        size,
                        SIZES
                            .into_iter()
                            .filter(|s| supported_gate_size(g, *s) == *s)
                    );
                    if size != initial {
                        c.gate_options.size = size
                    }
                }
            }
            Kind::Parity(_) => {
                self.num("Inputs", &mut c.parity.inputs, 2..=32);
                select!(self, "Gate size", c.parity.size, SIZES);
                select!(self, "Output value", c.parity.output, ParityOutput::ALL);
                self.inversions(c.input_count() as usize, &mut c.parity.negated);
            }
            Kind::Plexer(k) => {
                let p = &mut c.plexing;
                if k == Plexer::DisplayDecoder {
                    self.toggle("Bus input", &mut p.multibit);
                    return;
                }
                if k == Plexer::BitSelector {
                    self.num("Output bits", &mut p.group_bits, 1..=32);
                    let groups = c.bits.clamp(1, 32).div_ceil(p.group_bits.clamp(1, 32));
                    self.note(format!(
                        "{} · {}",
                        tr("Select bits"),
                        (8 - (groups - 1).leading_zeros() as u8).max(1)
                    ))
                } else {
                    self.num("Select bits", &mut p.select_bits, 1..=5);
                }
                if k != Plexer::PriorityEncoder {
                    self.pair(
                        "Select location",
                        &mut p.top_right,
                        "Bottom / left",
                        "Top / right",
                    );
                    if k == Plexer::BitSelector {
                        return;
                    }
                    self.toggle("Include enable", &mut p.enable);
                    if k != Plexer::Multiplexer {
                        self.toggle("Three-state outputs", &mut p.three_state);
                    }
                }
                self.pair(
                    "Disabled output",
                    &mut p.disabled_zero,
                    "Floating",
                    "Zero output",
                );
                if k == Plexer::PriorityEncoder {
                    self.pair(
                        "No input state",
                        &mut p.no_input_zero,
                        "Floating",
                        "Zero output",
                    )
                }
            }
            Kind::Arithmetic(Arithmetic::BitAdder) => {
                self.num("Inputs", &mut c.arithmetic.bit_inputs, 1..=32);
                self.note(format!(
                    "{} · {}",
                    tr("Output bits"),
                    c.arithmetic_output_bits()
                ))
            }
            Kind::Arithmetic(Arithmetic::BitFinder) => {
                select!(self, "Search type", c.arithmetic.search, BitSearch::ALL);
                self.note(format!(
                    "{} · {}",
                    tr("Index bits"),
                    c.arithmetic_output_bits()
                ))
            }
            Kind::Arithmetic(Arithmetic::Comparator) => self.pair(
                "Numeric type",
                &mut c.arithmetic.signed,
                "Unsigned",
                "Two's complement",
            ),
            Kind::Arithmetic(Arithmetic::Shifter) => {
                select!(self, "Shift type", c.arithmetic.shift, Shift::ALL);
                self.note(format!(
                    "{} · {}",
                    tr("Shift amount bits"),
                    c.shift_amount_bits()
                ))
            }
            _ => {}
        }
    }
    fn chip(&mut self, v: &mut bool) {
        self.pair("Chip select active on", v, "Low level", "High level")
    }
    fn storage(&mut self, c: &mut Component) {
        let s = &mut c.sequential;
        if c.kind.is_storage() && !matches!(c.kind, Kind::Latch(_)) {
            select!(
                self,
                "Trigger",
                s.trigger,
                Trigger::ALL
                    .into_iter()
                    .filter(|t| c.kind == Kind::Register
                        || matches!(t, Trigger::Rising | Trigger::Falling))
            )
        }
        match c.kind {
            Kind::Clock => {
                self.num("High duration (ticks)", &mut s.high_ticks, 1..=65535);
                self.num("Low duration (ticks)", &mut s.low_ticks, 1..=65535);
            }
            Kind::Latch(_) | Kind::FlipFlop(_) => {
                let latch = matches!(c.kind, Kind::Latch(_));
                if latch {
                    select!(self,"Trigger",c.latch_enable,LatchEnable::ALL.into_iter().filter(|v|*v!=LatchEnable::None||c.kind==Kind::Latch(Latch::Sr)))
                }
                if self.toggle("New layout", &mut s.new_layout) {
                    if !s.new_layout {
                        s.controls = ControlPosition::Legacy
                    } else if !latch {
                        s.controls = ControlPosition::AboveBelow
                    }
                }
                if latch || s.new_layout {
                    select!(
                        self,
                        "Preset / clear positions",
                        s.controls,
                        ControlPosition::ALL
                    )
                }
                self.toggle("Active-low preset / clear", &mut s.negate_controls);
            }
            Kind::Random => {
                self.num(
                    "Seed (0 = automatic)",
                    &mut s.random_seed,
                    i32::MIN..=i32::MAX,
                );
            }
            Kind::Counter => {
                self.number(
                    tr("Maximum value (hex)"),
                    &mut s.counter_max,
                    0..=u32::MAX >> (32 - c.bits.clamp(1, 32)),
                    true,
                    1,
                );
                select!(
                    self,
                    "Action on overflow",
                    s.counter_overflow,
                    CounterOverflow::ALL
                );
                self.pair(
                    "Behavior",
                    &mut s.counter_old,
                    "New behavior",
                    "Old behavior",
                )
            }
            Kind::Register => self.chip(&mut s.select_high),
            Kind::Rom | Kind::Ram => {
                let mem = &mut c.memory;
                if self.num("Address bits", &mut mem.address_bits, 2..=24)
                    | self.num("Data bits", &mut c.bits, 1..=32)
                {
                    mem.contents.resize(mem.address_bits, c.bits)
                }
                if c.kind == Kind::Ram {
                    select!(self, "Data interface", mem.interface, MemoryInterface::ALL)
                }
                self.toggle("Simplified mode", &mut mem.simple);
                if c.memory_port(MemoryRole::Select).is_some() {
                    self.chip(&mut c.memory.select_high)
                }
            }
            Kind::PlaRom => {
                let (mut a, mut b, mut d) = c.pla.dimensions();
                self.num("Input bits", &mut a, 1..=32);
                self.num("AND terms", &mut b, 1..=32);
                self.num("Output bits", &mut d, 1..=32);
                if (a, b, d) != c.pla.dimensions() {
                    c.pla.resize(a, b, d)
                }
                self.chip(&mut c.pla.select_high)
            }
            _ => {}
        }
    }
    fn io(&mut self, c: &mut Component) {
        let k = c.kind;
        if !k.is_io() {
            return;
        }
        let io = &mut c.io;
        if k.is_terminal() {
            self.choice(tr("Character encoding"), &mut c.bits, [7, 16], |b| {
                tr(if *b == 7 {
                    "ASCII (7-bit)"
                } else {
                    "UTF-16 (16-bit)"
                })
                .into()
            });
            let t = &mut c.terminal;
            if k == Kind::Keyboard {
                self.num("Buffer length", &mut t.buffer_len, 1..=256);
            } else {
                self.num("Display rows", &mut t.rows, 1..=48);
                self.num("Display columns", &mut t.columns, 1..=120);
                self.color("Text color", &mut io.on_color);
                self.color("Background", &mut io.background)
            }
            select!(
                self,
                "Trigger",
                t.trigger,
                [Trigger::Rising, Trigger::Falling]
            );
            return;
        }
        match k {
            Kind::HexDisplay => {
                let mut digits = io.hex_digits;
                if self.num("Digits", &mut digits, 1..=8) {
                    io.set_hex_digits(digits);
                }
                self.toggle("Decimal point", &mut io.hex_show_dp);
            }
            Kind::LedBar => {
                self.choice(
                    tr("Bit order"),
                    &mut c.led_bar.bit_order,
                    [LedBarOrder::MsbFirst, LedBarOrder::LsbFirst],
                    |order| {
                        tr(match order {
                            LedBarOrder::MsbFirst => "MSB first",
                            LedBarOrder::LsbFirst => "LSB first",
                        })
                        .into()
                    },
                );
                self.toggle("Active high", &mut io.active_high);
            }
            Kind::RgbLed => {
                self.toggle("8-bit color channels", &mut io.rgb_multibit);
                return;
            }
            Kind::DotMatrix => {
                select!(self, "Input format", io.matrix_input, MatrixInput::ALL);
                self.num("Matrix columns", &mut io.matrix_columns, 1..=32);
                self.num("Matrix rows", &mut io.matrix_rows, 1..=32);
                self.num(
                    "Light persistence (ticks)",
                    &mut io.matrix_persistence,
                    0..=i32::MAX as u32,
                );
                self.pair("Dot shape", &mut io.matrix_circular, "Square", "Circular")
            }
            Kind::DipSwitch => {
                self.num("Number of switches", &mut io.switch_count, 1..=32);
            }
            Kind::Slider => {
                self.number(
                    tr("Value (hex)"),
                    &mut io.slider_value,
                    0..=u32::MAX >> (32 - c.bits.clamp(1, 32)),
                    true,
                    1,
                );
                self.pair(
                    "Direction",
                    &mut io.slider_reverse,
                    "Left to right",
                    "Right to left",
                );
                select!(self, "Radix", c.radix, Radix::ALL);
            }
            Kind::Joystick => self.color("Label color", &mut c.color),
            _ => {}
        }
        self.color(
            match k {
                Kind::Joystick => "Stick color",
                Kind::Button => "Button color",
                Kind::Switch | Kind::DipSwitch | Kind::Slider => "Body color",
                _ => "On color",
            },
            &mut io.on_color,
        );
        if matches!(
            k,
            Kind::Led | Kind::LedBar | Kind::SevenSegment | Kind::HexDisplay | Kind::DotMatrix
        ) {
            self.color("Off color", &mut io.off_color)
        }
        if matches!(k, Kind::SevenSegment | Kind::HexDisplay) {
            self.color("Background", &mut io.background)
        }
        if matches!(k, Kind::Led | Kind::SevenSegment) {
            self.toggle("Active on high", &mut io.active_high);
        }
    }
    fn plugin_source<'a>(
        &mut self,
        c: &Component,
        libraries: &'a [Library],
    ) -> Option<&'a Presentation> {
        let p = c.plugin.as_ref()?;
        let lib = libraries
            .iter()
            .find(|l| l.manifest.id == p.plugin && l.manifest.version == p.version);
        let meta = lib.map(|l| &l.presentation);
        if let Some(l) = lib {
            self.note(format!(
                "{} {}",
                tr("Source"),
                plugins::text(meta, &l.manifest.name)
            ));
        } else {
            self.rows.push(Row::Error(format!(
                "{} · {} {}",
                tr("Missing plugin"),
                p.plugin,
                p.version
            )));
            self.button(
                tr("Load Wasm Plugin…"),
                Action::File(slew_editor::FileAction::ResolvePlugins),
                true,
            )
        }
        meta
    }
    fn plugin(&mut self, c: &mut Component, meta: Option<&Presentation>) {
        let Some(p) = &mut c.plugin else { return };
        for prop in &p.tool.properties {
            let Some(v) = p.properties.get_mut(&prop.id) else {
                continue;
            };
            let label = plugins::text(meta, &prop.label);
            match &prop.kind {
                PropertyKind::Boolean => {
                    let mut b = v == "true";
                    if self.check(label, &mut b) {
                        *v = b.to_string()
                    }
                }
                PropertyKind::Integer { min, max } => {
                    if let Ok(mut n) = v.parse::<i64>()
                        && self.number(label, &mut n, *min..=*max, false, 1)
                    {
                        *v = n.to_string()
                    }
                }
                PropertyKind::Choice { values } => {
                    self.choice(label, v, values.iter().cloned(), |s| {
                        plugins::text(meta, s).into()
                    })
                }
            }
        }
    }
}
