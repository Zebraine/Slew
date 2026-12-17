//! Runtime snapshots and ordered requests. The host owns the simulation service.
pub mod frequency;
use crate::{i18n::tr, tf};
pub use frequency::{DEFAULT_TICK_HZ, MAX_TICK_HZ};
use logisim_core::{Component, Id, Point};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default)]
pub struct TtyView {
    pub lines: Vec<Vec<u16>>,
    pub row: usize,
    pub column: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignalTone {
    Low,
    High,
    Bus,
    Unknown,
    Error,
    WidthMismatch,
}
impl SignalTone {
    pub fn bit(high: bool) -> Self {
        if high { Self::High } else { Self::Low }
    }

    pub fn word(bits: u8, value: u32) -> Self {
        if bits == 1 {
            Self::bit(value != 0)
        } else {
            Self::Bus
        }
    }
}
#[derive(Clone, Debug)]
pub struct SignalView {
    pub text: String,
    pub binary: String,
    pub tone: SignalTone,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InputValue {
    pub bits: u8,
    pub value: u32,
    pub unknown: u32,
    pub error: u32,
}
impl InputValue {
    pub fn bit_text(self, bit: u8) -> &'static str {
        let mask = 1u32 << bit;
        if self.error & mask != 0 {
            "E"
        } else if self.unknown & mask != 0 {
            "X"
        } else if self.value & mask != 0 {
            "1"
        } else {
            "0"
        }
    }
    pub fn text(self) -> String {
        if self.bits == 1 {
            self.bit_text(0).into()
        } else {
            (0..self.bits.div_ceil(4))
                .rev()
                .map(|n| {
                    let mask = 15u32 << (n * 4);
                    if self.error & mask != 0 {
                        'E'
                    } else if self.unknown & mask != 0 {
                        'X'
                    } else {
                        char::from_digit((self.value >> (n * 4)) & 15, 16)
                            .unwrap()
                            .to_ascii_uppercase()
                    }
                })
                .collect()
        }
    }
}
#[derive(Clone, Debug)]
pub struct SimulationIssue {
    pub message: String,
    pub targets: BTreeSet<Id>,
}
#[derive(Default)]
pub struct SimulationView {
    pub awaiting_snapshot: bool,
    pub plugin_error_count: usize,
    pub plugin_rasters: BTreeMap<Id, std::sync::Arc<logisim_core::plugin::api::raster::Image>>,
    pub plugin_graphics: BTreeMap<Id, Vec<logisim_core::plugin::api::Shape>>,
    pub plugin_errors: BTreeMap<Id, String>,
    pub enabled: bool,
    pub pending: usize,
    pub steps: u64,
    /// Propagation committed during document initialization in this counter epoch.
    pub initial_steps: u64,
    pub limited: bool,
    pub has_clocks: bool,
    pub ticks: u64,
    pub automatic_ticks: bool,
    pub tick_hz: u32,
    /// Host measurements over a wall-clock sampling interval, not target rates.
    pub frames_per_second: Option<f64>,
    pub actual_tick_hz: f64,
    pub clocks: BTreeSet<Id>,
    pub buttons: BTreeMap<Id, bool>,
    pub joysticks: BTreeMap<Id, Point>,
    pub keyboards: BTreeMap<Id, Vec<u16>>,
    pub ttys: BTreeMap<Id, TtyView>,
    pub keyboard_focus: Option<Id>,
    pub indicators: BTreeMap<Id, [bool; 8]>,
    pub rgb: BTreeMap<Id, [u8; 3]>,
    /// Row-major cells: None is an unknown/error signal.
    pub matrices: BTreeMap<Id, Vec<Option<bool>>>,
    pub storage: BTreeMap<Id, SignalView>,
    pub memories: BTreeMap<Id, logisim_core::MemoryContents>,
    pub wires: BTreeMap<Id, std::sync::Arc<SignalView>>,
    pub ports: BTreeMap<(Id, usize), std::sync::Arc<SignalView>>,
    pub inputs: BTreeMap<Id, InputValue>,
    pub issues: Vec<SimulationIssue>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SimulationAction {
    PluginInput {
        target: Box<crate::PluginInputTarget>,
        event: logisim_core::plugin::api::interaction::InputEvent,
    },
    PluginAction {
        id: Id,
        action: String,
        argument: String,
    },
    PressButton {
        id: Id,
    },
    ReleaseButtons,
    SetJoystick {
        id: Id,
        offset: Point,
    },
    ReleaseJoysticks,
    TypeCharacter {
        id: Id,
        value: u16,
    },
    ToggleEnabled,
    Step,
    Reset,
    Tick,
    ToggleTicks,
    SetTickRate(u32),
    PokeClock {
        id: Id,
    },
    ToggleStored {
        id: Id,
    },
    ToggleInput {
        id: Id,
        bit: u8,
    },
    SetInput {
        id: Id,
        value: u32,
    },
    SetInputUnknown {
        id: Id,
    },
    FillMemory {
        id: Id,
        start: u32,
        end: u32,
        value: u32,
    },
}
impl SimulationView {
    pub fn clock_running(&self) -> bool {
        self.enabled
            && self.has_clocks
            && self.automatic_ticks
            && !self.limited
            && !self.awaiting_snapshot
    }
    pub fn state_label(&self) -> &'static str {
        if self.awaiting_snapshot {
            "Preparing circuit"
        } else if self.limited {
            "Propagation limit"
        } else if self.plugin_error_count > 0 || !self.issues.is_empty() {
            "Error"
        } else if !self.enabled {
            "Paused"
        } else if self.pending > 0 || self.clock_running() {
            "Running"
        } else {
            "Ready"
        }
    }
    pub fn status(&self) -> String {
        if self.limited {
            return tr("Propagation limit — paused").into();
        }
        let name = tr(self.state_label());
        if self.plugin_error_count > 0 {
            format!(
                "{name} · {}",
                tf!("{} plugin error(s)", self.plugin_error_count)
            )
        } else if self.pending > 0 {
            format!("{name} · {}", tf!("{} pending", self.pending))
        } else {
            name.into()
        }
    }
    pub fn can_tick(&self) -> bool {
        self.has_clocks && self.pending == 0 && !self.limited
    }
    pub fn has_component_controls(&self, c: &Component) -> bool {
        use logisim_core::Kind;
        self.ports.contains_key(&(c.id, 0))
            || self.storage.contains_key(&c.id)
            || self.inputs.contains_key(&c.id)
            || self.clocks.contains(&c.id)
            || matches!(
                c.kind,
                Kind::Keyboard
                    | Kind::Switch
                    | Kind::DipSwitch
                    | Kind::Joystick
                    | Kind::Slider
                    | Kind::Button
            )
    }
    /// Localized measurement labels with untranslated tooltip keys.
    pub fn telemetry(&self) -> [(String, &'static str); 3] {
        let fps = self
            .frames_per_second
            .map_or_else(|| "—".into(), |value| format!("{value:.1}"));
        [
            (
                tf!("UI: {} FPS", fps),
                "Completed UI frames per second, measured over about one second. Idle redraws are included.",
            ),
            (
                tf!("Target: {} Hz", frequency::format_target(self.tick_hz)),
                "Configured automatic clock tick frequency.",
            ),
            (
                tf!(
                    "Actual: {} Hz",
                    frequency::format_actual(self.actual_tick_hz)
                ),
                "Successful clock ticks per second, measured over about one second. Includes manual ticks; not full clock cycles or propagation steps.",
            ),
        ]
    }
}
pub fn parse_input(text: &str, bits: u8) -> Option<u32> {
    let text = text.trim();
    let text = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    let value = u32::from_str_radix(text, 16).ok()?;
    (bits == 32 || value < (1u32 << bits.clamp(1, 31))).then_some(value)
}

#[cfg(test)]
mod tests;
