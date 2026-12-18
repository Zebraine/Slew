use crate::attributes::{boolean, value};
use crate::{Error, Result};
use slew_core::{Component, ControlPosition, CounterOverflow, Kind, Trigger};
use std::collections::BTreeMap;

pub(crate) fn allowed(kind: Kind, key: &str) -> bool {
    if matches!(key, "label" | "labelfont" | "labelcolor") {
        return true;
    }
    match kind {
        Kind::Clock => matches!(key, "facing" | "labelloc" | "highDuration" | "lowDuration"),
        Kind::Random => matches!(key, "width" | "seed" | "trigger"),
        Kind::Counter => matches!(key, "width" | "max" | "ongoal" | "trigger" | "behavior"),
        Kind::ShiftRegister => matches!(key, "length" | "trigger"),
        Kind::Register => matches!(key, "width" | "trigger" | "Select"),
        Kind::FlipFlop(_) => matches!(
            key,
            "trigger" | "Pre/Clr Positions" | "NegatePresetClear" | "NewFFLayout"
        ),
        _ => false,
    }
}
pub(crate) fn read(c: &mut Component, attrs: &BTreeMap<String, String>) -> Result<()> {
    if c.kind == Kind::ShiftRegister {
        c.bits = crate::attributes::number(attrs, "length", 8, 1..=32)?;
    }
    let s = &mut c.sequential;
    if c.kind.is_storage() && !matches!(c.kind, Kind::Latch(_)) {
        s.trigger = match value(attrs, "trigger", "rising") {
            "rising" => Trigger::Rising,
            "falling" => Trigger::Falling,
            "high" if c.kind == Kind::Register => Trigger::High,
            "low" if c.kind == Kind::Register => Trigger::Low,
            v => return Err(Error(format!("Unsupported trigger: {v}"))),
        };
    }
    match c.kind {
        Kind::Random => {
            s.random_seed = value(attrs, "seed", "0").parse().map_err(|_| {
                Error("Invalid random seed: expected a signed 32-bit integer".into())
            })?;
        }
        Kind::Counter => {
            let mask = u32::MAX >> (32 - c.bits);
            s.counter_max = match attrs.get("max") {
                None => mask,
                Some(v) => v
                    .strip_prefix("0x")
                    .and_then(|v| u32::from_str_radix(v, 16).ok())
                    .filter(|v| *v <= mask)
                    .ok_or_else(|| Error("Counter maximum exceeds its bit width".into()))?,
            };
            s.counter_old = match attrs.get("behavior").map(String::as_str) {
                None => false,
                Some("old") => true,
                Some(v) => return Err(Error(format!("Unsupported counter behavior: {v}"))),
            };
            s.counter_overflow = match attrs.get("ongoal").map(String::as_str) {
                None => CounterOverflow::Wrap,
                Some("stay") => CounterOverflow::Stay,
                Some("continue") => CounterOverflow::Continue,
                Some("load") => CounterOverflow::Load,
                Some(v) => return Err(Error(format!("Unsupported counter overflow: {v}"))),
            };
        }
        Kind::Clock => {
            for (key, target) in [
                ("highDuration", &mut s.high_ticks),
                ("lowDuration", &mut s.low_ticks),
            ] {
                *target = value(attrs, key, "1")
                    .parse()
                    .ok()
                    .filter(|v| (1..=65_535).contains(v))
                    .ok_or_else(|| Error(format!("Unsupported {key}: expected 1–65535 ticks")))?;
            }
        }
        Kind::Register => {
            s.select_high = match value(attrs, "Select", "low") {
                "low" => false,
                "high" => true,
                v => return Err(Error(format!("Unsupported chip select: {v}"))),
            }
        }
        Kind::FlipFlop(_) => {
            s.new_layout = boolean(attrs, "NewFFLayout", true)?;
            s.negate_controls = boolean(attrs, "NegatePresetClear", false)?;
            s.controls = match value(
                attrs,
                "Pre/Clr Positions",
                if s.new_layout { "" } else { "LEGACY" },
            ) {
                "" => ControlPosition::AboveBelow,
                "BELOW_ABOVE" => ControlPosition::BelowAbove,
                "LEGACY" => ControlPosition::Legacy,
                v => return Err(Error(format!("Unsupported preset/clear layout: {v}"))),
            };
            if !s.new_layout && s.controls != ControlPosition::Legacy {
                return Err(Error("Unverified legacy preset/clear layout".into()));
            }
        }
        _ => {}
    }
    Ok(())
}
pub(crate) fn write(out: &mut String, c: &Component) -> Result<()> {
    use crate::xml::attribute as a;
    let s = c.sequential;
    if c.kind.is_storage() && !matches!(c.kind, Kind::Latch(_)) {
        if c.facing != slew_core::Facing::East
            || (matches!(c.kind, Kind::FlipFlop(_)) && c.bits != 1)
        {
            return Err(Error(
                "Unsupported sequential orientation or bit width".into(),
            ));
        }
        a(
            out,
            "trigger",
            match s.trigger {
                Trigger::Rising => "rising",
                Trigger::Falling => "falling",
                Trigger::High if c.kind == Kind::Register => "high",
                Trigger::Low if c.kind == Kind::Register => "low",
                _ => return Err(Error("This component requires an edge trigger".into())),
            },
        )?;
    }
    match c.kind {
        Kind::ShiftRegister => a(out, "length", c.bits)?,
        Kind::Random => a(out, "seed", s.random_seed)?,
        Kind::Counter => {
            if s.counter_max > (u32::MAX >> (32 - c.bits)) {
                return Err(Error("Counter maximum exceeds its bit width".into()));
            }
            a(out, "max", format!("0x{:x}", s.counter_max))?;
            if s.counter_old {
                a(out, "behavior", "old")?;
            }
            if s.counter_overflow != CounterOverflow::Wrap {
                a(
                    out,
                    "ongoal",
                    match s.counter_overflow {
                        CounterOverflow::Stay => "stay",
                        CounterOverflow::Continue => "continue",
                        CounterOverflow::Load => "load",
                        CounterOverflow::Wrap => unreachable!(),
                    },
                )?;
            }
        }
        Kind::Clock => {
            if c.bits != 1
                || !(1..=65_535).contains(&s.high_ticks)
                || !(1..=65_535).contains(&s.low_ticks)
            {
                return Err(Error("Invalid clock duration or width".into()));
            }
            a(out, "highDuration", s.high_ticks)?;
            a(out, "lowDuration", s.low_ticks)?;
            a(out, "labelloc", c.label_facing.name().to_ascii_lowercase())?;
        }
        Kind::Register => a(out, "Select", if s.select_high { "high" } else { "low" })?,
        Kind::FlipFlop(_) => {
            if !s.new_layout && s.controls != ControlPosition::Legacy {
                return Err(Error(
                    "Legacy flip-flops require the legacy control layout".into(),
                ));
            }
            if s.controls != ControlPosition::AboveBelow {
                a(
                    out,
                    "Pre/Clr Positions",
                    if s.controls == ControlPosition::BelowAbove {
                        "BELOW_ABOVE"
                    } else {
                        "LEGACY"
                    },
                )?;
            }
            a(out, "NewFFLayout", s.new_layout)?;
            a(out, "NegatePresetClear", s.negate_controls)?;
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests;
