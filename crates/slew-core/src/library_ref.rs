//! Provenance for native circuit snapshots. Paths are portable hints, never resolved here.
use crate::{AgentIdKind, CircuitDefinition, Id, Kind, Project, ValidationContext};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

const MAX_LIBRARIES: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CircuitLibrarySource {
    pub id: String,
    pub name: String,
    pub path: String,
    pub fallback: String,
    pub content_sha256: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CircuitVisibility {
    #[default]
    Public,
    Private,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CircuitOrigin {
    pub library_id: String,
    pub source_circuit_agent_id: String,
    pub interface_hash: String,
    /// Local Pin ID to upstream component agent_id. The native codec persists both as agent IDs.
    pub pin_map: BTreeMap<Id, String>,
    pub transitive: bool,
}

fn lower_hex(text: &str, len: usize) -> bool {
    text.len() == len
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl CircuitLibrarySource {
    pub fn validate(&self) -> Result<(), String> {
        for text in [&self.id, &self.name] {
            if text.trim().is_empty()
                || text.chars().count() > 128
                || text.chars().any(char::is_control)
            {
                return Err("Invalid circuit library ID or display name.".into());
            }
        }
        // Recognize Unix, drive-rooted and UNC hints regardless of the reading host.
        let absolute = |s: &str| {
            s.starts_with('/')
                || s.starts_with(r"\\")
                || matches!(s.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
        };
        if [&self.path, &self.fallback].iter().any(|p| {
            p.len() > 1024
                || p.chars().any(char::is_control)
                || (!p.is_empty() && p.trim().is_empty())
        }) || absolute(&self.path)
            || (!self.fallback.is_empty() && !absolute(&self.fallback))
        {
            return Err("Invalid circuit library path or absolute fallback.".into());
        }
        if !lower_hex(&self.content_sha256, 64) {
            return Err("Invalid circuit library SHA-256.".into());
        }
        Ok(())
    }
}

impl Project {
    pub fn uses_v2_features(&self) -> bool {
        !self.circuit_libraries.is_empty()
            || self
                .circuits
                .iter()
                .any(|d| d.visibility != CircuitVisibility::Public || d.library_origin.is_some())
    }

    pub(crate) fn validate_libraries(&self, context: &mut ValidationContext) -> Result<(), String> {
        context.at(None, None, "circuit_libraries");
        if self.circuit_libraries.len() > MAX_LIBRARIES {
            context.limit(
                "circuit_libraries",
                self.circuit_libraries.len(),
                MAX_LIBRARIES,
            );
            return Err("Too many circuit library sources.".into());
        }
        let mut libraries = BTreeSet::new();
        for source in &self.circuit_libraries {
            source.validate()?;
            if !libraries.insert(&source.id) {
                return Err("Duplicate circuit library ID.".into());
            }
        }
        for d in &self.circuits {
            let Some(origin) = &d.library_origin else {
                continue;
            };
            context.at(Some(d.id), None, "library_origin");
            if d.id == self.main {
                return Err("The main circuit must be local.".into());
            }
            if !libraries.contains(&origin.library_id) {
                return Err("Unknown circuit library ID.".into());
            }
            if AgentIdKind::Circuit
                .decode(&origin.source_circuit_agent_id)
                .is_none()
            {
                return Err("Invalid source circuit agent_id.".into());
            }
            if !lower_hex(&origin.interface_hash, 32) {
                return Err("Invalid circuit library interface fingerprint.".into());
            }
            context.field = "library_origin.pin_map";
            let mut seen = BTreeSet::new();
            for pin in d.circuit.components.iter().filter(|p| p.kind == Kind::Pin) {
                context.item = Some(pin.id);
                let source = origin
                    .pin_map
                    .get(&pin.id)
                    .ok_or("Missing library Pin mapping.")?;
                if AgentIdKind::Component.decode(source).is_none() || !seen.insert(source) {
                    return Err("Invalid or duplicate source Pin agent_id.".into());
                }
            }
            if seen.len() != origin.pin_map.len() {
                context.item = None;
                return Err("Library mapping refers to an unknown Pin.".into());
            }
        }
        Ok(())
    }
}

impl CircuitDefinition {
    pub fn is_read_only(&self) -> bool {
        self.library_origin.is_some()
    }

    pub fn is_exported(&self) -> bool {
        self.visibility == CircuitVisibility::Public && !self.is_transitive()
    }

    pub fn is_transitive(&self) -> bool {
        self.library_origin.as_ref().is_some_and(|o| o.transitive)
    }

    /// FNV-1a-128 over UTF-8 lines, as 32 lowercase hex digits. For change detection only.
    /// The first line describes the symbol. Each subsequent line binds an upstream Pin
    /// identity to its electrical signature and external position in sorted identity order.
    pub fn interface_fingerprint(&self) -> String {
        let mut text = String::new();
        let default_ports;
        let ports = if let Some(a) = &self.circuit.appearance {
            let (min, max) = a.bounds();
            writeln!(
                text,
                "custom,{},{},{},{},{},{},{}",
                min.x,
                min.y,
                max.x,
                max.y,
                a.anchor.x,
                a.anchor.y,
                a.facing.name()
            )
            .unwrap();
            &a.ports
        } else {
            text.push_str("default\n");
            default_ports = self
                .default_interface()
                .ports
                .into_iter()
                .map(|p| (p.pin, p.offset))
                .collect();
            &default_ports
        };
        let mut pins = self
            .circuit
            .components
            .iter()
            .filter(|p| p.kind == Kind::Pin)
            .map(|pin| {
                let id = self
                    .library_origin
                    .as_ref()
                    .and_then(|o| o.pin_map.get(&pin.id))
                    .cloned()
                    .or_else(|| {
                        self.circuit
                            .agent_ids
                            .items
                            .get(&pin.id)
                            .map(|&id| AgentIdKind::Component.encode(id))
                    })
                    // Unsaved local sheets can still have unassigned identities.
                    .unwrap_or_else(|| format!("local-{}", pin.id));
                (id, pin)
            })
            .collect::<Vec<_>>();
        pins.sort_by(|a, b| a.0.cmp(&b.0));
        for (id, pin) in pins {
            write!(
                text,
                "{id},{},{},{},",
                pin.bits,
                u8::from(pin.output),
                pin.facing.name()
            )
            .unwrap();
            if let Some(p) = ports.get(&pin.id) {
                writeln!(text, "{},{}", p.x, p.y).unwrap();
            } else {
                text.push_str("unbound\n");
            }
        }
        const BASIS: u128 = 0x6c62272e07bb014262b821756295c58d;
        const PRIME: u128 = 0x0000000001000000000000000000013b;
        let hash = text
            .bytes()
            .fold(BASIS, |h, b| (h ^ u128::from(b)).wrapping_mul(PRIME));
        format!("{hash:032x}")
    }
}

#[cfg(test)]
mod tests;
