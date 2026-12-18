use crate::{Bit, Value};
use logisim_core::{Component, Kind, TransistorType};

pub(crate) fn evaluate(c: &Component, input: Value, gate: Bit, n_gate: Bit) -> Value {
    evaluate_switch(
        c.bits,
        (c.kind == Kind::Transistor).then_some(c.transistor.transistor_type),
        input,
        gate,
        n_gate,
    )
}

pub(crate) fn evaluate_switch(
    bits: u8,
    kind: Option<TransistorType>,
    input: Value,
    gate: Bit,
    n_gate: Bit,
) -> Value {
    let (on, off) = match kind {
        None => (
            (gate, n_gate) == (Bit::Zero, Bit::One),
            (gate, n_gate) == (Bit::One, Bit::Zero),
        ),
        Some(TransistorType::P) => (gate == Bit::Zero, gate == Bit::One),
        Some(TransistorType::N) => (gate == Bit::One, gate == Bit::Zero),
    };
    if on {
        input
    } else if off {
        Value::filled(bits, Bit::Unknown)
    } else {
        Value::from_bits((0..bits.clamp(1, 32)).map(|i| {
            if input.bit(i) == Bit::Unknown {
                Bit::Unknown
            } else {
                Bit::Error
            }
        }))
    }
}

#[cfg(test)]
mod tests;
