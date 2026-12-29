//! Optional read-only tool documentation and action constraints. These never
//! enter the manifest, tool identity, or saved component definitions.
use crate::{
    MAX_MESSAGE, Manifest,
    interaction::{InputEvent, Key, Keyboard},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const VERSION: u32 = 1;
pub const VERSION_EXPORT: &str = "slew_catalog_meta_version";
pub const DATA_EXPORT: &str = "slew_catalog_meta";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogMeta {
    pub tools: Vec<ToolMeta>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolMeta {
    pub tool_id: String,
    pub summary: String,
    pub reset_behavior: Option<String>,
    pub address_unit: Option<String>,
    pub registers: Vec<RegisterMeta>,
    pub actions: Vec<ActionMeta>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegisterMeta {
    pub offset: String,
    pub name: String,
    pub access: AccessMode,
    pub description: String,
    pub side_effects: Option<String>,
    pub example: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AccessMode {
    #[serde(rename = "r")]
    Read,
    #[serde(rename = "w")]
    Write,
    #[serde(rename = "rw")]
    ReadWrite,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionMeta {
    pub action_id: String,
    pub description: String,
    pub validator: Option<ActionValidator>,
    pub example: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ActionValidator {
    HexBytes {
        max_bytes: u16,
        allow_whitespace: bool,
    },
    NonEmpty {
        max_bytes: u16,
    },
    Choice {
        values: Vec<String>,
    },
    IntegerRange {
        min: i64,
        max: i64,
    },
    #[serde(deserialize_with = "empty_event")]
    KeyboardInputEvent,
}

// Serde otherwise ignores extra fields on internally tagged unit variants.
fn empty_event<'de, D: serde::Deserializer<'de>>(d: D) -> Result<(), D::Error> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Empty {}
    Empty::deserialize(d).map(|_| ())
}

fn text(s: &str, limit: usize) -> Result<(), String> {
    if s.len() > limit || s.trim().is_empty() || s.contains('\0') {
        return Err(format!(
            "Expected nonblank catalog text of at most {limit} bytes without NUL."
        ));
    }
    Ok(())
}

impl CatalogMeta {
    pub fn tool(&self, id: &str) -> Option<&ToolMeta> {
        self.tools.iter().find(|t| t.tool_id == id)
    }

    pub fn validate(&self, manifest: &Manifest) -> Result<(), String> {
        if self.tools.len() > 64 {
            return Err("Too many catalog tools.".into());
        }
        let mut tools = BTreeSet::new();
        for t in &self.tools {
            let tool = manifest
                .tools
                .iter()
                .find(|v| v.id == t.tool_id)
                .ok_or("Unknown catalog tool.")?;
            if !tools.insert(&t.tool_id) {
                return Err("Duplicate catalog tool.".into());
            }
            if t.registers.len() > 256 || t.actions.len() > 64 {
                return Err("Too many catalog entries.".into());
            }
            text(&t.tool_id, 128)?;
            text(&t.summary, 2048)?;
            if let Some(s) = &t.address_unit {
                text(s, 128)?;
            }
            if let Some(s) = &t.reset_behavior {
                text(s, 1024)?;
            }
            for r in &t.registers {
                text(&r.name, 128)?;
                text(&r.offset, 128)?;
                text(&r.description, 2048)?;
                for s in r.side_effects.iter().chain(&r.example) {
                    text(s, 1024)?;
                }
            }
            let mut actions = BTreeSet::new();
            for a in &t.actions {
                let declared = tool
                    .actions
                    .iter()
                    .find(|v| v.id == a.action_id)
                    .ok_or("Unknown catalog action.")?;
                if !actions.insert(&a.action_id) {
                    return Err("Duplicate catalog action.".into());
                }
                text(&a.action_id, 128)?;
                text(&a.description, 2048)?;
                if let Some(s) = &a.example {
                    text(s, 1024)?;
                }
                if let Some(v) = &a.validator {
                    if declared.argument.is_none() {
                        return Err("Validator requires an argument action.".into());
                    }
                    v.validate()?;
                }
            }
        }
        if serde_json::to_vec(self).map_err(|e| e.to_string())?.len() > MAX_MESSAGE {
            return Err("Catalog metadata exceeds message limit.".into());
        }
        Ok(())
    }
}

impl ActionValidator {
    fn validate(&self) -> Result<(), String> {
        let valid = match self {
            Self::HexBytes { max_bytes, .. } => (1..=512).contains(max_bytes),
            Self::NonEmpty { max_bytes } => (1..=1024).contains(max_bytes),
            Self::IntegerRange { min, max } => min <= max,
            Self::Choice { values } => {
                let mut seen = BTreeSet::new();
                (1..=64).contains(&values.len())
                    && values
                        .iter()
                        .all(|s| text(s, 1024).is_ok() && seen.insert(s))
            }
            Self::KeyboardInputEvent => true,
        };
        valid
            .then_some(())
            .ok_or_else(|| "Invalid catalog action validator.".into())
    }

    pub fn validate_argument(&self, argument: &str) -> Result<(), String> {
        if argument.len() > 1024 {
            return Err("Action argument exceeds 1024 UTF-8 bytes.".into());
        }
        match self {
            Self::HexBytes {
                max_bytes,
                allow_whitespace,
            } => {
                let mut digits = 0;
                for ch in argument.chars() {
                    if *allow_whitespace && ch.is_whitespace() {
                        continue;
                    }
                    if !ch.is_ascii_hexdigit() {
                        return Err("Expected hexadecimal byte pairs.".into());
                    }
                    digits += 1;
                }
                if digits == 0 || digits % 2 != 0 || digits > usize::from(*max_bytes) * 2 {
                    return Err(format!(
                        "Expected 1 to {max_bytes} complete hexadecimal byte pairs."
                    ));
                }
            }
            Self::NonEmpty { max_bytes } => {
                if argument.trim().is_empty() || argument.len() > usize::from(*max_bytes) {
                    return Err(format!(
                        "Expected a nonblank argument of at most {max_bytes} UTF-8 bytes."
                    ));
                }
            }
            Self::Choice { values } => {
                if !values.iter().any(|s| s == argument) {
                    return Err("Expected a declared argument choice.".into());
                }
            }
            Self::IntegerRange { min, max } => {
                if !argument
                    .parse::<i64>()
                    .is_ok_and(|v| (*min..=*max).contains(&v))
                {
                    return Err(format!("Expected a decimal integer in {min}..={max}."));
                }
            }
            Self::KeyboardInputEvent => {
                let event: InputEvent =
                    serde_json::from_str(argument).map_err(|e| e.to_string())?;
                // Binding-specific restrictions remain with the interaction extension.
                event.validate_for(&Keyboard {
                    tool: String::new(),
                    action: String::new(),
                    keys: Key::ALL.to_vec(),
                    text: true,
                })?;
            }
        }
        Ok(())
    }
}
