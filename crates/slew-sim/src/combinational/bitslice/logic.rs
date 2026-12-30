use super::{Plane, Word};
use slew_core::{Gate, GateLogic, Parity, ParityLogic, ParityOutput, Plexer, PlexerLogic};

// Preserve a single connected input for the families that pass X through.
// Negation itself turns X into E, even before the gate combines its inputs.
fn reduce(gate: Gate, odd: bool, inputs: impl Iterator<Item = Plane>) -> Plane {
    let mut first = Plane::E;
    let (mut zeros, mut ones, mut repeated, mut parity, mut invalid) = (0, 0, 0, 0, 0);
    let mut count = 0;
    for x in inputs {
        first = x;
        count += 1;
        zeros |= x.zero();
        repeated |= ones & x.val;
        ones |= x.val;
        parity ^= x.val;
        invalid |= x.uncertain();
    }
    if count == 0 {
        return Plane::E;
    }
    if count == 1
        && (matches!(gate, Gate::And | Gate::Or | Gate::Buffer) || (gate == Gate::Xor && odd))
    {
        return first;
    }
    let result = match gate {
        Gate::And | Gate::Nand | Gate::Not | Gate::Buffer => Plane::logic(!zeros, invalid & !zeros),
        Gate::Or | Gate::Nor => Plane::logic(ones, invalid & !ones),
        Gate::Xor | Gate::Xnor => {
            Plane::logic(if odd { parity } else { ones & !repeated }, invalid)
        }
    };
    if matches!(gate, Gate::Nand | Gate::Nor | Gate::Xnor | Gate::Not) {
        result.invert()
    } else {
        result
    }
}

pub(super) fn reduction(op: slew_core::ReductionOp, bus: &Word) -> Plane {
    use slew_core::ReductionOp::*;
    let gate = match op {
        And => Gate::And,
        Nand => Gate::Nand,
        Or => Gate::Or,
        Nor => Gate::Nor,
        Xor => Gate::Xor,
        Xnor => Gate::Xnor,
    };
    // A single-bit reduction still converts X to E. Include the identity
    // so the ordinary gate's single-connected-terminal bypass never applies.
    let identity = if matches!(op, And | Nand) {
        Plane::ONE
    } else {
        Plane::ZERO
    };
    reduce(gate, true, bus.iter().copied().chain([identity]))
}

fn inputs<'a>(
    p: &'a [Word],
    present: &'a [bool],
    bit: usize,
    negated: impl Fn(u8) -> bool + 'a,
) -> impl Iterator<Item = Plane> + 'a {
    present
        .iter()
        .enumerate()
        .filter(|(_, on)| **on)
        .map(move |(i, _)| {
            let x = p[i + 1][bit];
            if negated(i as u8) { x.invert() } else { x }
        })
}

pub(super) fn gate(c: &GateLogic, present: &[bool], p: &mut [Word]) {
    for i in 0..p[0].len() {
        let value = reduce(
            c.gate,
            c.xor_odd,
            inputs(p, present, i, |n| c.input_negated(n)),
        );
        p[0][i] = value;
    }
}

pub(super) fn parity(c: &ParityLogic, present: &[bool], p: &mut [Word]) {
    for i in 0..p[0].len() {
        let mut x = reduce(
            Gate::Xor,
            true,
            inputs(p, present, i, |n| c.input_negated(n)),
        );
        if c.parity == Parity::Even {
            x = x.invert();
        }
        let release = match c.output {
            ParityOutput::ZeroFloating => x.val,
            ParityOutput::FloatingOne => x.zero(),
            _ => 0,
        };
        p[0][i] = Plane::choose(release, Plane::X, x);
    }
}

fn selected(address: &[Plane], index: usize) -> u64 {
    address.iter().enumerate().fold(!0, |mask, (i, b)| {
        mask & if index & (1 << i) == 0 {
            b.zero()
        } else {
            b.val
        }
    })
}

pub(super) fn plexer(c: &PlexerLogic, p: &mut [Word]) {
    use Plexer::*;
    let disabled = if c.disabled_zero {
        Plane::ZERO
    } else {
        Plane::X
    };
    if c.kind == PriorityEncoder {
        let enabled = !p[3][0].zero();
        let mut found = 0;
        p[0].fill(if c.no_input_zero {
            Plane::ZERO
        } else {
            Plane::X
        });
        for index in (0..p.len() - 4).rev() {
            let win = p[4 + index][0].val & !found;
            found |= win;
            for (bit, out) in p[0].iter_mut().enumerate() {
                *out = Plane::choose(
                    win,
                    if index & (1 << bit) != 0 {
                        Plane::ONE
                    } else {
                        Plane::ZERO
                    },
                    *out,
                );
            }
        }
        for out in &mut p[0] {
            *out = Plane::choose(enabled, *out, disabled);
        }
        p[1][0] = Plane::logic(found & enabled, 0);
        p[2][0] = Plane::logic(!found & enabled, 0);
        return;
    }
    if c.kind == BitSelector {
        let width = p[0].len();
        p[0].fill(Plane::X);
        for index in 0..1 << p[2].len() {
            let mask = selected(&p[2], index);
            for i in 0..width {
                let data = p[1].get(index * width + i).copied().unwrap_or(Plane::ZERO);
                p[0][i] = Plane::choose(mask, data, p[0][i]);
            }
        }
        return;
    }
    let sel = usize::from(c.kind != Decoder);
    let en = if c.enable { p[sel + 1][0] } else { Plane::ONE };
    let start = sel + 1 + usize::from(c.enable);
    let errors = p[sel].iter().fold(en.err, |m, b| m | b.err);
    let unknown = p[sel].iter().fold(0, |m, b| m | b.unk);
    // A low enable wins over a bad select. A floating enable is active.
    let control = |data| {
        Plane::choose(
            en.zero(),
            disabled,
            Plane::choose(errors, Plane::E, Plane::choose(unknown, Plane::X, data)),
        )
    };
    let idle = if c.three_state { Plane::X } else { Plane::ZERO };
    if c.kind == Multiplexer {
        p[0].fill(Plane::X);
    }
    for index in start..p.len() {
        let mask = selected(&p[sel], index - start);
        for i in 0..p[index].len() {
            if c.kind == Multiplexer {
                p[0][i] = Plane::choose(mask, p[index][i], p[0][i]);
            } else {
                let data = if c.kind == Decoder {
                    Plane::ONE
                } else {
                    p[0][i]
                };
                p[index][i] = control(Plane::choose(mask, data, idle));
            }
        }
    }
    if c.kind == Multiplexer {
        for out in &mut p[0] {
            *out = control(*out);
        }
    }
}
