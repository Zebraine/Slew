//! Persistent options and validity rules for native v4 primitives.
#[cfg(test)]
mod tests;
use crate::{Component, FrameOptions, Kind, Point};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BitSliceOptions {
    pub lsb: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum ReductionOp {
    And,
    #[default]
    Or,
    Nand,
    Nor,
    Xor,
    Xnor,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReductionOptions {
    pub op: ReductionOp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResetPulseOptions {
    pub ticks: u32,
    pub active_high: bool,
}

impl Default for ResetPulseOptions {
    fn default() -> Self {
        Self {
            ticks: 2,
            active_high: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum LedBarOrder {
    #[default]
    MsbFirst,
    LsbFirst,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LedBarOptions {
    pub bit_order: LedBarOrder,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum BreakpointMode {
    #[default]
    Trigger,
    AssertEqual,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BreakpointOptions {
    pub mode: BreakpointMode,
    pub active_high: bool,
    pub enabled: bool,
    pub message: String,
}

impl Default for BreakpointOptions {
    fn default() -> Self {
        Self {
            mode: BreakpointMode::Trigger,
            active_high: true,
            enabled: true,
            message: String::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum CalloutElbow {
    #[default]
    Straight,
    Hv,
    Vh,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum CalloutArrow {
    #[default]
    End,
    Both,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CalloutOptions {
    pub dx: i32,
    pub dy: i32,
    pub elbow: CalloutElbow,
    pub arrow: CalloutArrow,
}

impl Default for CalloutOptions {
    fn default() -> Self {
        Self {
            dx: 80,
            dy: 0,
            elbow: CalloutElbow::Straight,
            arrow: CalloutArrow::End,
        }
    }
}

impl CalloutOptions {
    pub fn valid_at(self, at: Point) -> bool {
        let valid = |start: i32, delta: i32| {
            let range = -FrameOptions::LIMIT..=FrameOptions::LIMIT;
            (-FrameOptions::MAX..=FrameOptions::MAX).contains(&delta)
                && range.contains(&start)
                && range.contains(&(start + delta))
        };
        (self.dx != 0 || self.dy != 0) && valid(at.x, self.dx) && valid(at.y, self.dy)
    }

    pub fn clamp_position(self, at: Point) -> Point {
        let clamp = |start: i32, delta: i32| {
            let d = delta.clamp(-FrameOptions::MAX, FrameOptions::MAX);
            start.clamp(
                -FrameOptions::LIMIT - d.min(0),
                FrameOptions::LIMIT - d.max(0),
            )
        };
        Point::new(clamp(at.x, self.dx), clamp(at.y, self.dy))
    }

    pub fn head(self, at: Point) -> Point {
        at + Point::new(self.dx, self.dy)
    }
}

impl Component {
    pub fn requires_v4(&self) -> bool {
        matches!(
            self.kind,
            Kind::BitSlice
                | Kind::ReductionGate
                | Kind::ResetPulse
                | Kind::LedBar
                | Kind::Breakpoint
                | Kind::Callout
        ) || (self.kind == Kind::HexDisplay && (self.io.hex_digits != 1 || !self.io.hex_show_dp))
    }

    pub(crate) fn validate_primitives(&self) -> Result<(), String> {
        let width = (1..=32).contains(&self.bits);
        let valid = match self.kind {
            Kind::BitSlice => {
                width
                    && (1..=32).contains(&self.input_bits)
                    && u16::from(self.bit_slice.lsb) + u16::from(self.bits)
                        <= u16::from(self.input_bits)
            }
            Kind::ReductionGate | Kind::Breakpoint => width,
            Kind::ResetPulse => self.bits == 1 && (1..=65_535).contains(&self.reset_pulse.ticks),
            Kind::LedBar => (2..=32).contains(&self.bits),
            Kind::HexDisplay => (1..=8).contains(&self.io.hex_digits),
            Kind::Callout => self.callout.valid_at(self.position),
            _ => true,
        };
        if !valid {
            return Err(format!(
                "Invalid {} properties or position.",
                self.kind.name()
            ));
        }
        if (self.kind != Kind::BitSlice && self.bit_slice != Default::default())
            || (self.kind != Kind::ReductionGate && self.reduction != Default::default())
            || (self.kind != Kind::ResetPulse && self.reset_pulse != Default::default())
            || (self.kind != Kind::LedBar && self.led_bar != Default::default())
            || (self.kind != Kind::Breakpoint && self.breakpoint != Default::default())
            || (self.kind != Kind::Callout && self.callout != Default::default())
            || (self.kind != Kind::HexDisplay && (self.io.hex_digits != 1 || !self.io.hex_show_dp))
        {
            return Err("Unexpected native v4 properties on component.".into());
        }
        Ok(())
    }
}
