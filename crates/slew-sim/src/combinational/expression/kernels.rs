//! Word operations on canonical planes. Keep uncommon operations and uncertain
//! arithmetic on the same bit kernels as the iterative evaluator.
use super::{Instruction, Operation, Packed};
use crate::{Bit, Value, packed::mask};
use slew_core::{
    Arithmetic, ArithmeticLogic, Extension, Gate, GateLogic, Plexer, PlexerLogic, Shift,
};

impl Instruction {
    // These shapes write only port zero. Reuse the compiled reads and
    // presence mask, including the ordinary fallback for uncertain gates.
    pub(super) fn direct(&self, values: &[Packed]) -> Option<Packed> {
        match (&self.operation, self.inputs.as_slice()) {
            (Operation::Gate(c, present), [(1, a)]) => gate(c, present, &[a.get(values)]),
            (Operation::Gate(c, present), [(1, a), (2, b)]) => {
                gate(c, present, &[a.get(values), b.get(values)])
            }
            (Operation::Plexer(c), [(1, select), (2, a), (3, b)])
                if c.kind == Plexer::Multiplexer && !c.enable =>
            {
                // A two-way mux only needs to read the selected data bus.
                match select.get(values).bit(0) {
                    Bit::Zero => Some(a.get(values)),
                    Bit::One => Some(b.get(values)),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

impl Operation {
    pub(super) fn execute(
        &self,
        ports: &[Packed],
        optional: &mut Vec<Option<Value>>,
        mut emit: impl FnMut(usize, Packed),
    ) {
        match self {
            Self::Gate(c, present) => {
                if let Some(result) = gate(c, present, &ports[1..]) {
                    emit(0, result);
                    return;
                }
            }
            Self::Arithmetic(c) if arithmetic(c, ports, &mut emit) => return,
            Self::Plexer(c) if plexer(c, ports, &mut emit) => return,
            Self::Rom(c, contents) => {
                let disabled = ports[2].bit(0) == if c.select_high { Bit::Zero } else { Bit::One };
                let address = ports[1];
                let value = if !disabled && address.defined() && address.val < c.capacity() {
                    Packed::known(c.bits, contents.get(address.val))
                } else {
                    Packed::filled(c.bits, Bit::Unknown)
                };
                return emit(0, value);
            }
            Self::Interface(pull) => {
                let value = ports[0];
                return emit(
                    0,
                    if *pull == slew_core::PinPull::None || value.defined() {
                        value
                    } else {
                        crate::pins::apply_pull(*pull, value.into()).into()
                    },
                );
            }
            Self::Constant(v) => return emit(0, (*v).into()),
            Self::Slice(lsb, width) => return emit(1, ports[0].slice(*lsb, *width)),
            Self::Reduction(op) => return emit(1, ports[0].reduce(*op)),
            Self::Extend(width, kind) => {
                let a = ports[1];
                let high = match kind {
                    Extension::Zero => Bit::Zero,
                    Extension::One => Bit::One,
                    Extension::Sign => a.bit(a.width - 1),
                    Extension::Input => ports[2].bit(0),
                };
                let fill = Packed::filled(*width, high);
                let extra = !mask(a.width);
                let mut out = a.slice(0, *width);
                out.val |= fill.val & extra;
                out.unk |= fill.unk & extra;
                out.err |= fill.err & extra;
                return emit(0, out);
            }
            _ => {}
        }
        let values: Vec<_> = ports.iter().copied().map(Value::from).collect();
        self.evaluate(&values, optional, |i, v| emit(i, v.into()));
    }
}

fn gate(c: &GateLogic, present: &[bool], inputs: &[Packed]) -> Option<Packed> {
    let mut any = false;
    let mut ones = 0;
    let mut all = u32::MAX;
    let mut parity = 0;
    let mut repeated = 0;
    for (i, (&present, &value)) in present.iter().zip(inputs).enumerate() {
        if !present {
            continue;
        }
        if !value.defined() {
            return None;
        }
        let v = if c.input_negated(i as u8) {
            !value.val
        } else {
            value.val
        };
        any = true;
        repeated |= ones & v;
        ones |= v;
        all &= v;
        parity ^= v;
    }
    if !any {
        return None;
    }
    let v = match c.gate {
        Gate::And | Gate::Buffer => all,
        Gate::Nand | Gate::Not => !all,
        Gate::Or => ones,
        Gate::Nor => !ones,
        Gate::Xor | Gate::Xnor => {
            let xor = if c.xor_odd { parity } else { ones & !repeated };
            if c.gate == Gate::Xnor { !xor } else { xor }
        }
    };
    Some(Packed::known(c.bits, v))
}

fn arithmetic(c: &ArithmeticLogic, p: &[Packed], emit: &mut impl FnMut(usize, Packed)) -> bool {
    use Arithmetic::*;
    if !matches!(
        c.kind,
        Comparator | Adder | Subtractor | Shifter | Multiplier | Divider
    ) {
        return false;
    }
    let (a, b) = (p[1], p[2]);
    if !a.defined() || !b.defined() {
        return false;
    }
    let (a, b, w) = (a.val, b.val, a.width);
    let flag = |bit| Packed::known(1, u32::from(bit));
    match c.kind {
        Comparator => {
            let sign = if c.options.signed { 1 << (w - 1) } else { 0 };
            emit(0, flag(a == b));
            emit(3, flag((a ^ sign) > (b ^ sign)));
            emit(4, flag((a ^ sign) < (b ^ sign)));
        }
        Adder | Subtractor => {
            // A floating carry-in counts as zero. E needs the full kernel.
            if p[3].err != 0 {
                return false;
            }
            let cin = u64::from(p[3].val);
            let a = u64::from(a);
            let rhs = u64::from(b) + cin;
            let (out, carry) = if c.kind == Adder {
                (a + rhs, (a + rhs) >> w != 0)
            } else {
                (a.wrapping_sub(rhs), a < rhs)
            };
            emit(0, Packed::known(w, out as u32));
            emit(4, flag(carry));
        }
        Shifter => {
            let right = |n| a.checked_shr(n).unwrap_or(0);
            let left = |n| a.checked_shl(n).unwrap_or(0);
            let width = u32::from(w);
            let n = b % width;
            let v = match c.options.shift {
                Shift::LogicalLeft => left(b),
                Shift::LogicalRight => right(b),
                Shift::ArithmeticRight => {
                    (((a << (32 - w)) as i32) >> (32 - w) >> b.min(31)) as u32
                }
                Shift::RotateLeft => left(n) | right(width - n),
                Shift::RotateRight => right(n) | left(width - n),
            };
            emit(0, Packed::known(w, v));
        }
        Multiplier | Divider => {
            if !p[3].defined() && p[3].unk != mask(w) {
                return false;
            }
            let extra = u64::from(p[3].val);
            let (low, high) = if c.kind == Multiplier {
                let product = u64::from(a) * u64::from(b) + extra;
                (product as u32, (product >> w) as u32)
            } else {
                let dividend = ((extra << w) | u64::from(a)) as i64;
                let divisor = i64::from(b.max(1));
                (
                    dividend.div_euclid(divisor) as u32,
                    dividend.rem_euclid(divisor) as u32,
                )
            };
            emit(0, Packed::known(w, low));
            emit(4, Packed::known(w, high));
        }
        _ => unreachable!(),
    }
    true
}

fn plexer(c: &PlexerLogic, p: &[Packed], emit: &mut impl FnMut(usize, Packed)) -> bool {
    use Plexer::*;
    if c.kind == BitSelector {
        let w = c.group_bits.clamp(1, 32);
        let start = p[2].val * u32::from(w);
        let result = if !p[2].defined() {
            Packed::filled(w, Bit::Unknown)
        } else if start >= 32 {
            Packed::known(w, 0)
        } else {
            p[1].slice(start as u8, w)
        };
        emit(0, result);
        return true;
    }
    if !matches!(c.kind, Multiplexer | Demultiplexer | Decoder) {
        return false;
    }
    let select = usize::from(c.kind != Decoder);
    let en = if c.enable {
        p[select + 1].bit(0)
    } else {
        Bit::One
    };
    let address = p[select];
    let start = select + 1 + usize::from(c.enable);
    let width = if c.kind == Decoder { 1 } else { c.bits };
    let disabled = if en == Bit::Zero {
        Some(if c.disabled_zero {
            Bit::Zero
        } else {
            Bit::Unknown
        })
    } else if en == Bit::Error || address.err != 0 {
        Some(Bit::Error)
    } else if address.unk != 0 {
        Some(Bit::Unknown)
    } else {
        None
    };
    if c.kind == Multiplexer {
        emit(
            0,
            disabled.map_or_else(
                || p[start + address.val as usize],
                |b| Packed::filled(width, b),
            ),
        );
    } else {
        let idle = Packed::filled(
            width,
            if c.three_state {
                Bit::Unknown
            } else {
                Bit::Zero
            },
        );
        let data = if c.kind == Decoder {
            Packed::known(1, 1)
        } else {
            p[0]
        };
        for i in start..p.len() {
            let value = if let Some(bit) = disabled {
                Packed::filled(width, bit)
            } else if i - start == address.val as usize {
                data
            } else {
                idle
            };
            emit(i, value);
        }
    }
    true
}
