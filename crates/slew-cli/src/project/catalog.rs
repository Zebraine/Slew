//! The names accepted by add_component and the session-independent component directory.
mod behavior;
use super::{builtins, edit, geometry, properties};
use crate::{Error, Result};
use serde_json::{Value, json};
use slew_core::{Component, Gate, Kind, Parity, Point};

pub(super) struct Entry {
    pub kind: Kind,
    alias: Option<&'static str>,
}

impl Entry {
    fn named(kind: Kind) -> Self {
        Self { kind, alias: None }
    }
    fn aliases(&self) -> &[&'static str] {
        if self.kind == Kind::HexDisplay {
            &["HexDisplay", "Hex Display"]
        } else {
            self.alias.as_slice()
        }
    }
    fn matches(&self, name: &str) -> bool {
        self.kind.name().eq_ignore_ascii_case(name)
            || self
                .aliases()
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(name))
    }
    pub fn requires_circuit_id(&self) -> bool {
        matches!(self.kind, Kind::Subcircuit(_))
    }
}

fn entries() -> impl Iterator<Item = Entry> {
    [Kind::Pin, Kind::Probe, Kind::Tunnel, Kind::Splitter]
        .into_iter()
        .chain(Gate::ALL.map(Kind::Gate))
        .chain(Parity::ALL.map(Kind::Parity))
        // Only the kind's name is used here. Placement resolves the caller's actual target ID.
        .chain([Kind::Subcircuit(0), Kind::Plugin])
        .map(Entry::named)
        .chain(builtins::names().map(|(kind, alias)| Entry { kind, alias }))
}

pub(crate) fn kind_name(name: &str) -> Option<&'static str> {
    entries()
        .find(|e| e.matches(name) || e.kind == Kind::Plugin && name.eq_ignore_ascii_case("plugin"))
        .map(|e| e.kind.name())
}

pub(super) fn placement(name: &str) -> Result<Entry> {
    entries()
        .find(|entry| entry.matches(name))
        .filter(|entry| !properties::fields(entry.kind).is_empty())
        .ok_or_else(|| edit::unsupported(name))
}

pub(crate) fn catalog(kind: Option<&str>, compact: bool) -> Result<Value> {
    let selected = kind
        .map(|name| {
            kind_name(name).ok_or_else(|| {
                let mut error = Error::new(
                    "invalid_argument",
                    format!("Unknown component kind {name}."),
                );
                error.details["field_path"] = "kind".into();
                error
            })
        })
        .transpose()?;
    let mut kinds: Vec<_> = entries()
        .filter(|e| selected.is_none_or(|name| name == e.kind.name()))
        .collect();
    kinds.sort_unstable_by_key(|entry| entry.kind.name());
    let kinds: Vec<_> = kinds
        .into_iter()
        .map(|entry| {
            let mut fields = properties::fields(entry.kind);
            let writable = !fields.is_empty();
            let component = Component::new(entry.kind, Point::ZERO);
            if compact {
                fields.retain(|(key, _)| !matches!(*key, "font" | "color" | "label"));
            }
            let mut schema = properties::property_schema(entry.kind, &fields);
            if compact && writable {
                let defaults = super::component(&component)?;
                for &(key, _) in &fields {
                    if let Some(value) = defaults.get(key) {
                        schema[key]["default"] = value.clone();
                    }
                }
            }
            let mut descriptor = json!({
                "name": entry.kind.name(),
                "aliases": entry.aliases(),
                "addable": writable,
                "editable": writable || entry.kind == Kind::Plugin,
                "requires_circuit_id": entry.requires_circuit_id(),
                "properties": schema,
            });
            geometry::annotation(entry.kind, &mut descriptor);
            if !entry.requires_circuit_id() && entry.kind != Kind::Plugin {
                descriptor["ports"] = geometry::ports(&component, "offset");
                if let Some(summary) = behavior::summary(entry.kind) {
                    descriptor["behavior"] = summary.into();
                    descriptor["conditional_ports"] = behavior::alternatives(component);
                }
            }
            if entry.kind == Kind::Plugin {
                descriptor["requires_plugin_source"] = true.into();
                descriptor["description"] =
                    "Use component_catalog with wasm or plugin_catalog for tool properties, register protocols and action constraints. Use add_plugin to create an instance."
                        .into();
            }
            Ok(descriptor)
        })
        .collect::<Result<_>>()?;
    Ok(json!({"schema":1,"kinds":kinds}))
}
