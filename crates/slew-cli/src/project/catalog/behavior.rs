//! Binary operating notes for the built-ins. Port order and widths always
//! come from the same component model as component_geometry.
use serde_json::{Value, json};
use slew_core::{
    Arithmetic, Component, FlipFlop, Kind, Latch, LatchEnable, MemoryInterface, Plexer,
};

pub(super) fn summary(kind: Kind) -> Option<&'static str> {
    Some(match kind {
        Kind::BitSlice => "Copy bits starting at lsb, preserving X and E.",
        Kind::ReductionGate => "Reduce all input bits to one bit. XOR uses odd parity.",
        Kind::ResetPulse => {
            "Assert out for the configured number of ticks on initialization, reset or trigger."
        }
        Kind::LedBar => "Display the input bits in bit_order, applying active_high to each light.",
        Kind::HexDisplay => {
            "Display four bits per digit, most significant digit first. Optional dp has one bit per digit."
        }
        Kind::Breakpoint => {
            "Stop on a new settled trigger level or unequal buses. A connected low enable disables comparison."
        }
        Kind::Callout => "Non-electrical leader from the label to the relative endpoint (dx, dy).",
        Kind::Arithmetic(Arithmetic::Adder) => {
            "Unsigned a + b + cin. out holds the low word and cout the one-bit carry_out. Unknown carry_in (cin) defaults to zero."
        }
        Kind::Arithmetic(Arithmetic::Subtractor) => {
            "Unsigned a - b - bin. out wraps to the word width and bout signals a borrow. Unknown bin defaults to zero."
        }
        Kind::Arithmetic(Arithmetic::Multiplier) => {
            "Unsigned a × b + cin. The full-width carry_in (cin) is added to the low end. out is the low half and high is the full-width carry_out (upper half). An entirely unknown cin defaults to zero."
        }
        Kind::Arithmetic(Arithmetic::Divider) => {
            "Concatenate upper (high dividend word) and a (low word), then divide by unsigned b. An entirely unknown upper defaults to zero. The dividend is unsigned below width 32. At width 32 the combined dividend is signed 64-bit. out holds the low quotient word and rem the nonnegative Euclidean remainder. Division by zero treats b as 1, returning a and remainder 0."
        }
        Kind::Arithmetic(Arithmetic::Comparator) => {
            "Compare a and b as signed two’s-complement words by default or unsigned with signed=false. eq, gt and lt indicate equal, greater and less respectively."
        }
        Kind::Arithmetic(Arithmetic::Shifter) => {
            "Shift a by the unsigned shift input. Logical shifts fill with zeros. Arithmetic right copies the sign bit. Rotations wrap modulo the word width. An unknown or erroneous distance produces E."
        }
        Kind::Ram => {
            "Read data asynchronously at addr while selected. sel is active-low by default, active-high with select_high=true. With interface=separate, simple=true exposes only data, addr, in, clk and stores on every rising edge (no store enable). simple=false adds sel, str (1 stores, 0 holds) and asynchronous clr (1 clears all words). Combined data modes use ld=1 to read, ld=0 to release and write on a rising edge (shared_sync) or immediately (shared_async)."
        }
        Kind::Rom => {
            "Read contents at addr asynchronously. sel is active-low by default, active-high with select_high=true. Deselect to release data."
        }
        Kind::PlaRom => {
            "Combinational AND terms feed OR outputs, with plane columns ordered MSB first. sel is active-low by default, active-high with select_high=true. Deselect to release out."
        }
        Kind::Register => {
            "sel is active-low by default, active-high with select_high=true. Deselect to release q and hold state. While selected, asynchronous clr=1 clears before pre=1 sets all bits. en=1 captures known d on the rising or falling clk edge or during the high or low trigger level. en=0 holds."
        }
        Kind::Counter => {
            "Asynchronous clr=1 clears before pre=1 sets all bits. On the rising or falling clk edge, load=1 loads d, else en=1 counts up (up_down=0) or down (1). carry marks the limit. With counter_old=true, load/count 00 holds, 01 counts up, 10 loads and 11 counts down."
        }
        Kind::ShiftRegister => {
            "clr=1 clears asynchronously. On the rising or falling clk edge, mode 0 holds, 1 shifts right inserting the parallel_in MSB, 2 shifts left inserting its LSB and 3 loads parallel_in."
        }
        Kind::FlipFlop(ff) => match ff {
            FlipFlop::D => {
                "Capture d on the rising or falling clk edge. Asynchronous clr overrides pre. Both are active-high unless negate_controls=true."
            }
            FlipFlop::T => {
                "Toggle for t=1 on the rising or falling clk edge, else hold. Asynchronous clr overrides pre. Both are active-high unless negate_controls=true."
            }
            FlipFlop::Jk => {
                "On the rising or falling clk edge, j/k 00 holds, 01 resets, 10 sets and 11 toggles. Asynchronous clr overrides pre. Both are active-high unless negate_controls=true."
            }
            FlipFlop::Sr => {
                "On the rising or falling clk edge, s/r 10 sets, 01 resets and equal inputs hold. Asynchronous clr overrides pre. Both are active-high unless negate_controls=true."
            }
        },
        Kind::Latch(Latch::D) => {
            "Follow d while en matches the high or low trigger level, else hold. Asynchronous clr overrides pre. Both are active-high unless negate_controls=true."
        }
        Kind::Latch(Latch::Sr) => {
            "While en matches the high or low trigger level, s/r 10 sets, 01 resets and equal inputs hold. trigger=latch omits en and is always enabled. Asynchronous clr overrides pre. Both are active-high unless negate_controls=true."
        }
        Kind::Plexer(Plexer::Multiplexer) => {
            "sel chooses the zero-based input inN for out. enable=true adds active-high en. When disabled, drive zero if disabled_zero, otherwise release."
        }
        Kind::Plexer(Plexer::Demultiplexer) => {
            "sel routes data to outN. Other outputs drive zero or release if three_state. enable=true adds active-high en. When disabled, drive zero if disabled_zero, otherwise release."
        }
        Kind::Plexer(Plexer::Decoder) => {
            "sel asserts outN high. Other outputs drive zero or release if three_state. enable=true adds active-high en. When disabled, drive zero if disabled_zero, otherwise release."
        }
        Kind::Plexer(Plexer::PriorityEncoder) => {
            "en=1 selects the highest asserted input index, raises valid on a match and en_out on no match. en=0 clears both flags. out releases on disable or no match unless disabled_zero or no_input_zero respectively requests zero."
        }
        Kind::Plexer(Plexer::BitSelector) => {
            "group selects a group_bits slice of data, starting at group 0 in the least significant bits. Out-of-range bits read as zero."
        }
        Kind::Splitter => {
            "Bidirectional. LSB-first mapping assigns each combined bit to splitN (null disconnects). Each branch packs bits in increasing bit order. Branches start at split0, top to bottom facing east/west and right to left facing north/south."
        }
        Kind::PullResistor => {
            "Width-adapting weak pull on io. Sets undriven bits to 0, 1 or error (X setting). Opposing pulls resolve to error."
        }
        Kind::Pin => {
            "output=false drives io into the sheet. output=true reads io out of it. three_state permits floating inputs. Pulls apply to external transfers, not direct root pokes."
        }
        Kind::Clock => {
            "Starts low. With automatic ticks, stays low for low_ticks then high for high_ticks and repeats."
        }
        Kind::ControlledBuffer => {
            "Drive in onto out while en is active, otherwise release. en is active-high unless negate_control=true."
        }
        Kind::ControlledInverter => {
            "Drive inverted in onto out while en is active, otherwise release. en is active-high unless negate_control=true."
        }
        _ => return None,
    })
}

pub(super) fn alternatives(mut c: Component) -> Value {
    let mut cases = Vec::new();
    let mut add = |c: &Component, when: Value| {
        let ports: Vec<_> = (0..c.local_ports().len()).map(|i| c.port_name(i)).collect();
        cases.push(json!({"when":when, "ports":ports}));
    };
    match c.kind {
        Kind::Breakpoint => {
            c.breakpoint.mode = slew_core::BreakpointMode::AssertEqual;
            add(&c, json!({"mode":"assert_equal"}));
        }
        Kind::HexDisplay => {
            for digits in 1..=8 {
                for show_dp in [false, true] {
                    c.io.set_hex_digits(digits);
                    c.io.hex_show_dp = show_dp;
                    add(&c, json!({"digits":digits,"show_dp":show_dp}));
                }
            }
        }
        Kind::Ram => {
            for interface in MemoryInterface::ALL {
                c.memory.interface = interface;
                for simple in [true, false] {
                    c.memory.simple = simple;
                    add(&c, json!({"interface":interface,"simple":simple}));
                }
            }
        }
        Kind::Counter => {
            c.sequential.counter_old = true;
            add(&c, json!({"counter_old":true}));
        }
        Kind::Latch(Latch::Sr) => {
            c.latch_enable = LatchEnable::None;
            add(&c, json!({"trigger":"latch"}));
        }
        Kind::Plexer(Plexer::Multiplexer | Plexer::Demultiplexer | Plexer::Decoder) => {
            for enable in [false, true] {
                c.plexing.enable = enable;
                add(&c, json!({"enable":enable}));
            }
        }
        _ => {}
    }
    cases.into()
}
