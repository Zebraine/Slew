//! Canonical four-state planes. Bits beyond width are zero on all three
//! planes. Value is still the representation at every observer boundary.
use crate::{Bit, Value};
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) struct Packed {
    pub val: u32,
    pub unk: u32,
    pub err: u32,
    pub width: u8,
}

pub(crate) fn mask(width: u8) -> u32 {
    u32::MAX.checked_shr(32 - u32::from(width)).unwrap_or(0)
}

impl Packed {
    pub fn known(width: u8, val: u32) -> Self {
        let width = width.min(32);
        Self {
            width,
            val: val & mask(width),
            unk: 0,
            err: 0,
        }
    }
    pub fn filled(width: u8, bit: Bit) -> Self {
        let width = width.min(32);
        let m = mask(width);
        Self {
            width,
            val: if bit == Bit::One { m } else { 0 },
            unk: if bit == Bit::Unknown { m } else { 0 },
            err: if bit == Bit::Error { m } else { 0 },
        }
    }
    pub fn defined(self) -> bool {
        self.unk | self.err == 0
    }
    pub fn bit(self, i: u8) -> Bit {
        if i >= self.width {
            return Bit::Unknown;
        }
        let m = 1 << i;
        if self.val & m != 0 {
            Bit::One
        } else if self.unk & m != 0 {
            Bit::Unknown
        } else if self.err & m != 0 {
            Bit::Error
        } else {
            Bit::Zero
        }
    }
    pub fn difference(self, other: Self) -> u32 {
        (self.val ^ other.val) | (self.unk ^ other.unk) | (self.err ^ other.err)
    }
    pub fn reduce(self, op: slew_core::ReductionOp) -> Self {
        use slew_core::ReductionOp::*;
        let zeros = mask(self.width) & !(self.val | self.unk | self.err);
        let result = match op {
            And | Nand if zeros != 0 => false,
            Or | Nor if self.val != 0 => true,
            _ if !self.defined() => return Self::filled(1, Bit::Error),
            And | Nand => true,
            Or | Nor => false,
            Xor | Xnor => self.val.count_ones() % 2 == 1,
        };
        Self::known(1, u32::from(result ^ matches!(op, Nand | Nor | Xnor)))
    }
    pub fn slice(self, start: u8, width: u8) -> Self {
        let m = mask(width);
        Self {
            width,
            val: (self.val >> start) & m,
            unk: (self.unk >> start) & m,
            err: (self.err >> start) & m,
        }
    }
    pub fn gather(bits: impl Iterator<Item = Bit>) -> Self {
        let mut p = Self::known(0, 0);
        for bit in bits.take(32) {
            let m = 1 << p.width;
            match bit {
                Bit::One => p.val |= m,
                Bit::Unknown => p.unk |= m,
                Bit::Error => p.err |= m,
                Bit::Zero => {}
            }
            p.width += 1;
        }
        p
    }
}
impl From<Value> for Packed {
    fn from(value: Value) -> Self {
        if let Some(n) = value.number() {
            return Self::known(value.width(), n);
        }
        Self::gather((0..value.width()).map(|i| value.bit(i)))
    }
}
impl From<Packed> for Value {
    fn from(p: Packed) -> Self {
        if p.width == 1 {
            Self::from_bits(std::iter::once(p.bit(0)))
        } else if p.defined() {
            Self::known(p.width, p.val)
        } else {
            Self::from_bits((0..p.width).map(|i| p.bit(i)))
        }
    }
}
