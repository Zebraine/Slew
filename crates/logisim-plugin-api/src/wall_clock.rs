//! Optional wall clock v1. `logisim_wall_clock_version() -> u32` returns 1 and
//! `logisim_wall_clock() -> u64` returns length/offset for bounded JSON metadata.
//! Hosts may explicitly push UTC seconds as a JSON action argument. A guest
//! cannot read the clock and must work deterministically without these events.
use crate::{MAX_MESSAGE, Manifest};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WallClockEvent {
    pub unix_seconds: u64,
}

impl WallClockEvent {
    pub fn argument(&self) -> String {
        serde_json::to_string(self).expect("serializable wall clock event")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClockBinding {
    pub tool: String,
    pub action: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WallClock {
    pub clocks: Vec<ClockBinding>,
}

impl WallClock {
    pub fn validate(&self, manifest: &Manifest) -> Result<(), String> {
        if self.clocks.len() > 64
            || serde_json::to_vec(self).map_err(|e| e.to_string())?.len() > MAX_MESSAGE
        {
            return Err("Plugin wall clock metadata exceeds limits.".into());
        }
        let mut seen = BTreeSet::new();
        for clock in &self.clocks {
            let action = manifest
                .tools
                .iter()
                .find(|t| t.id == clock.tool)
                .and_then(|t| t.actions.iter().find(|a| a.id == clock.action));
            if !seen.insert(&clock.tool) || action.is_none_or(|a| a.argument.is_none()) {
                return Err("Invalid plugin wall clock binding.".into());
            }
        }
        Ok(())
    }
}
