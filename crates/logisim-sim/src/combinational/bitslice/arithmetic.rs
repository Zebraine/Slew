use super::{Plane, Word};
use logisim_core::{Arithmetic, ArithmeticLogic, Shift};

pub(super) fn evaluate(c: &ArithmeticLogic, p: &mut [Word]) {
    use Arithmetic::*;
    match c.kind {
        Adder | Subtractor => add(p, c.kind == Subtractor),
        Comparator => compare(p, c.options.signed),
        Negator => negate(p),
        Shifter => shift(p, c.options.shift),
        _ => unreachable!("scalar operation"),
    }
}

fn add(p: &mut [Word], sub: bool) {
    // Floating carry-in means zero. Once a carry is uncertain it freezes
    // that lane, even when a higher operand bit contains an error.
    let mut carry = Plane { unk: 0, ..p[3][0] };
    for i in 0..p[0].len() {
        let (a, b) = (p[1][i], p[2][i]);
        let err = carry.err | (!carry.unk & (a.err | b.err | if sub { b.unk } else { 0 }));
        let unk = (carry.unk | a.unk | b.unk) & !err;
        let known = !(unk | err);
        p[0][i] = Plane {
            val: (a.val ^ b.val ^ carry.val) & known,
            unk,
            err,
        };
        let left = if sub { !a.val } else { a.val };
        let majority = (left & b.val) | ((left | b.val) & carry.val);
        carry = Plane {
            val: majority & known,
            unk,
            err,
        };
    }
    p[4][0] = if sub {
        Plane::logic(carry.val, carry.uncertain())
    } else {
        carry
    };
}

fn compare(p: &mut [Word], signed: bool) {
    let (mut equal, mut greater, mut less, mut unk, mut err) = (!0, 0, 0, 0, 0);
    let width = p[1].len();
    for i in (0..width).rev() {
        let (a, b) = (p[1][i], p[2][i]);
        err |= equal & (a.err | b.err);
        unk |= equal & (a.unk | b.unk) & !err;
        equal &= !(err | unk);
        let (a, b) = if signed && i == width - 1 {
            (b, a)
        } else {
            (a, b)
        };
        greater |= equal & a.val & !b.val;
        less |= equal & b.val & !a.val;
        equal &= !(a.val ^ b.val);
    }
    for (index, val) in [(0, equal), (3, greater), (4, less)] {
        p[index][0] = Plane { val, unk, err };
    }
}

fn negate(p: &mut [Word]) {
    // Up to the first one, carry any uncertainty forward. From the next
    // column on, invert known bits independently and preserve X and E.
    let (mut seen, mut unk, mut err) = (0, 0, 0);
    for i in 0..p[0].len() {
        let b = p[1][i];
        err |= b.err;
        unk = (unk | b.unk) & !err;
        let prefix = Plane {
            val: b.val & !(unk | err),
            unk,
            err,
        };
        p[0][i] = Plane::choose(seen, Plane { val: b.zero(), ..b }, prefix);
        seen |= b.val;
    }
}

fn shift(p: &mut [Word], kind: Shift) {
    use Shift::*;
    let width = p[1].len();
    let mut stage = [Plane::ZERO; 32];
    stage[..width].copy_from_slice(&p[1]);
    let mut invalid = 0;
    for (power, control) in p[2].iter().enumerate() {
        invalid |= control.uncertain();
        let distance = 1 << power;
        let previous = stage;
        for i in 0..width {
            let shifted = match kind {
                LogicalLeft => {
                    if i >= distance {
                        previous[i - distance]
                    } else {
                        Plane::ZERO
                    }
                }
                LogicalRight => {
                    if i + distance < width {
                        previous[i + distance]
                    } else {
                        Plane::ZERO
                    }
                }
                ArithmeticRight => previous[(i + distance).min(width - 1)],
                RotateLeft => previous[(i + width - distance % width) % width],
                RotateRight => previous[(i + distance) % width],
            };
            stage[i] = Plane::choose(control.val, shifted, previous[i]);
        }
    }
    for (out, x) in p[0].iter_mut().zip(stage) {
        *out = Plane::choose(invalid, Plane::E, x);
    }
}
