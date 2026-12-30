//! Runtime snapshots and ordered requests. The host owns the simulation service.
pub mod frequency;
mod signals;
pub mod values;
use crate::{TickHz, i18n::tr, tf};
pub use frequency::{DEFAULT_TICK_HZ, MAX_TICK_HZ};
pub use signals::{SignalIndex, SignalMap, SignalSource};
use slew_core::{Component, Id, Point};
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
/// A settled hit retained until the next resume or reset. The active halo
/// follows the current level independently of this pause notification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BreakpointNotice {
    pub instance_path: Vec<Id>,
    pub component: Id,
    pub label: String,
    pub message: String,
    pub mode: slew_core::BreakpointMode,
    pub actual: slew_core::Value,
    pub expected: slew_core::Value,
    pub hit_count: u64,
}
impl BreakpointNotice {
    pub fn description(&self) -> String {
        let mode = tr(match self.mode {
            slew_core::BreakpointMode::Trigger => "Breakpoint trigger",
            slew_core::BreakpointMode::AssertEqual => "Assert equal",
        });
        let path = self
            .instance_path
            .iter()
            .chain([&self.component])
            .map(|id| format!("#{id}"))
            .collect::<Vec<_>>()
            .join("/");
        let mut parts = vec![format!("{mode} {path}")];
        for text in [&self.label, &self.message] {
            if !text.is_empty() {
                parts.push(text.clone());
            }
        }
        parts.join(" · ")
    }
}

#[derive(Clone, Default)]
pub struct SimulationView {
    pub awaiting_snapshot: bool,
    pub plugin_error_count: usize,
    pub plugin_rasters: BTreeMap<Id, std::sync::Arc<slew_core::plugin::api::raster::Image>>,
    pub plugin_graphics: BTreeMap<Id, std::sync::Arc<[slew_core::plugin::api::Shape]>>,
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
    pub tick_hz: TickHz,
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
    pub hex_indicators: BTreeMap<Id, Vec<[bool; 8]>>,
    pub led_bar_lights: BTreeMap<Id, Vec<bool>>,
    pub reset_pulse_remaining: BTreeMap<Id, u32>,
    pub active_breakpoints: BTreeSet<Id>,
    pub breakpoint_hits: Vec<BreakpointNotice>,
    pub rgb: BTreeMap<Id, [u8; 3]>,
    /// Row-major cells: None is an unknown/error signal.
    pub matrices: BTreeMap<Id, Vec<Option<bool>>>,
    pub storage: BTreeMap<Id, SignalView>,
    pub memories: BTreeMap<Id, slew_core::MemoryContents>,
    /// First word in a requested eight-word RAM view. The address port stays live.
    pub memory_views: BTreeMap<Id, u32>,
    pub wires: SignalMap<Id>,
    pub ports: SignalMap<(Id, usize)>,
    pub inputs: BTreeMap<Id, InputValue>,
    pub issues: Vec<SimulationIssue>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SimulationAction {
    PluginInput {
        target: Box<crate::PluginInputTarget>,
        event: slew_core::plugin::api::interaction::InputEvent,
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
    Reset,
    Tick,
    ToggleTicks,
    SetTickRate(TickHz),
    TriggerResetPulse {
        id: Id,
    },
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
        } else if self.plugin_error_count == 0 && !self.breakpoint_hits.is_empty() {
            "Paused at breakpoint"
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
        } else if !self.breakpoint_hits.is_empty() {
            format!(
                "{name} · {}",
                self.breakpoint_hits
                    .iter()
                    .map(BreakpointNotice::description)
                    .collect::<Vec<_>>()
                    .join("\n")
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
        use slew_core::Kind;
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
                frequency::target_label(self.tick_hz),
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

#[derive(Default)]
pub struct SimulationControls {
    pub plugin_keyboard: Option<crate::plugins::keyboard::Focus>,
    pub tick_rate_draft: Option<String>,
    pub tick_rate_focus: bool,
    pub plugin_arguments: BTreeMap<(Id, String), String>,
    pub view: SimulationView,
    pub actions: Vec<SimulationAction>,
    pub focus_value: bool,
    pub keyboard_focus: Option<Id>,
    pub draft: Option<(Id, InputValue, String)>,
    held_button: Option<Id>,
    held_joystick: Option<(Id, Point)>,
}
impl SimulationControls {
    pub(crate) fn new(tick_hz: TickHz) -> Self {
        let mut controls = Self::default();
        controls.view.tick_hz = tick_hz;
        controls
    }
    pub fn press_button(&mut self, id: Id) {
        if self.held_button != Some(id) {
            self.release_momentary();
            self.held_button = Some(id);
            self.actions.push(SimulationAction::PressButton { id });
        }
    }
    pub fn press_joystick(&mut self, id: Id) {
        self.release_momentary();
        self.held_joystick = Some((id, Point::ZERO));
    }
    pub fn held_joystick(&self) -> Option<Id> {
        self.held_joystick.map(|(id, _)| id)
    }
    pub fn move_joystick(&mut self, offset: Point) {
        if let Some((id, current)) = &mut self.held_joystick {
            let offset = Point::new(offset.x.clamp(-14, 14), offset.y.clamp(-14, 14));
            if *current != offset {
                *current = offset;
                self.actions
                    .push(SimulationAction::SetJoystick { id: *id, offset });
            }
        }
    }
    pub fn release_momentary(&mut self) {
        if self.held_joystick.take().is_some() {
            self.actions.push(SimulationAction::ReleaseJoysticks);
        }
        if self.held_button.take().is_some() {
            self.actions.push(SimulationAction::ReleaseButtons);
        }
    }
    pub fn clock_running(&self) -> bool {
        self.view.clock_running()
    }
    pub fn status(&self) -> String {
        self.view.status()
    }
    pub fn can_tick(&self) -> bool {
        self.view.can_tick()
    }
    pub fn has_component_controls(&self, c: &Component) -> bool {
        self.view.has_component_controls(c)
    }
    pub fn typing(&self) -> bool {
        self.keyboard_focus.is_some() || self.plugin_keyboard.is_some()
    }
    /// Only committed-text consumers should install a platform IME handler.
    pub fn text_target(&self) -> Option<Id> {
        self.keyboard_focus.or_else(|| {
            self.plugin_keyboard
                .as_ref()
                .filter(|f| f.target.binding.text)
                .map(|f| f.target.id)
        })
    }
    /// Deliver one ordered event to the captured component. Return true to consume it.
    pub fn keyboard_event(&mut self, event: crate::workspace::shortcuts::Event<'_>) -> bool {
        use crate::{KeyId, plugins::keyboard::KeyResponse, workspace::shortcuts::Event};
        if let Some(focus) = &mut self.plugin_keyboard {
            return match event {
                Event::Key(k) => match focus.handle(k, &mut self.actions) {
                    KeyResponse::Pass => false,
                    KeyResponse::Consumed => true,
                    KeyResponse::Release => {
                        self.release_keyboard();
                        true
                    }
                },
                Event::Text(text) | Event::Paste(text) => focus.text(text, &mut self.actions),
                _ => false,
            };
        }
        let Some(id) = self.keyboard_focus else {
            return false;
        };
        let text = match event {
            Event::Text(text) | Event::Paste(text) => text,
            Event::Key(k)
                if k.pressed && !k.modifiers.command && !k.modifiers.ctrl && !k.modifiers.alt =>
            {
                match k.key {
                    KeyId::Named("Enter") => "\n",
                    KeyId::Named("Backspace") => "\u{8}",
                    KeyId::Named("Escape" | "Tab") => {
                        self.release_keyboard();
                        return false;
                    }
                    _ => return false,
                }
            }
            _ => return false,
        };
        // Preserve the terminal's single low-16-bit code per character.
        self.actions
            .extend(text.chars().map(|ch| SimulationAction::TypeCharacter {
                id,
                value: ch as u32 as u16,
            }));
        true
    }
    pub fn release_keyboard(&mut self) {
        self.keyboard_focus = None;
        if let Some(focus) = self.plugin_keyboard.take() {
            self.actions.push(focus.release());
        }
    }
    pub fn set_tick_rate(&mut self, current: &mut TickHz, rate: TickHz) {
        if *current != rate {
            *current = rate;
            self.view.tick_hz = rate;
            self.actions.push(SimulationAction::SetTickRate(rate));
        }
    }
}

#[cfg(test)]
mod tests;
