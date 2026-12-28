//! Structural symbol projection. Generation choices never survive as document fields.
use super::{interface_port, point};
use crate::{Error, Result};
use serde_json::{Value, json};
use slew_core::{
    AgentIdKind, Appearance, CircuitDefinition, Facing, Id, Interface, Kind, Point, PortRole,
};
use std::collections::BTreeSet;

pub(super) fn shapes(art: &Appearance) -> Value {
    art.shapes
        .iter()
        .map(|s| json!({"id":s.id,"geometry":s.geometry,"paint":s.paint}))
        .collect()
}

fn validate_bindings(def: &CircuitDefinition, art: &Appearance) -> Result<()> {
    // Interface construction omits unbound Pins. Check the definition itself.
    let pins: BTreeSet<_> = def
        .circuit
        .components
        .iter()
        .filter(|c| c.kind == Kind::Pin)
        .map(|p| p.id)
        .collect();
    art.validate(&pins).map_err(|message| {
        let mut error = Error::new("invalid_project", message);
        error.details = json!({"circuit":def.id,"field_path":"appearance.ports",
            "missing_pins":pins.iter().filter(|id| !art.ports.contains_key(id)).collect::<Vec<_>>(),
            "foreign_pins":art.ports.keys().filter(|id| !pins.contains(id)).collect::<Vec<_>>()});
        error
    })
}

pub(super) fn requires_replacement(interface: &Interface, offset: Point) -> bool {
    interface.appearance.is_none()
        && (!Appearance::valid_position(offset - interface.min)
            || !Appearance::valid_position(offset + Appearance::DEFAULT_ANCHOR))
}

pub(super) fn describe(
    def: &CircuitDefinition,
    interface: &Interface,
    artwork: bool,
) -> Result<Value> {
    let art = interface.appearance.as_ref();
    if let Some(a) = art {
        validate_bindings(def, a)?;
    }
    let size = interface.max - interface.min;
    let facing = art.map_or(Facing::East, |a| a.facing);
    let anchor = art.map_or(Point::ZERO - interface.min, |a| a.anchor);
    let editable_anchor = art.map_or(Appearance::DEFAULT_ANCHOR, |a| a.anchor);
    let (min, max) = art.map_or((Point::ZERO, size), Appearance::bounds);
    let shift = editable_anchor - anchor;
    let mut ports = Vec::with_capacity(interface.ports.len());
    for port in &interface.ports {
        let drawing = match art {
            Some(a) => *a
                .ports
                .get(&port.pin)
                .ok_or_else(|| invalid_pin(def.id, port.pin))?,
            None => port.offset - interface.min,
        };
        let tag = def
            .circuit
            .agent_ids
            .items
            .get(&port.pin)
            .ok_or_else(|| invalid_pin(def.id, port.pin))?;
        let role = if port.output {
            PortRole::Output
        } else {
            PortRole::Input
        };
        let mut data = interface_port(port);
        data["agent_id"] = AgentIdKind::Component.encode(*tag).into();
        data["drawing"] = json!(point(drawing));
        data["editable_drawing"] = json!(point(drawing + shift));
        data["requires_replacement"] = requires_replacement(interface, port.offset).into();
        data["geometric_side"] = json!(role.nearest_side(drawing, (min, max), facing));
        ports.push(data);
    }
    let mut symbol = json!({
        "kind":if art.is_some() { "custom" } else { "default" },
        "local_bounds":[point(interface.min),point(interface.max)],
        "drawing_bounds":[point(min),point(max)],
        "anchor":point(anchor),"facing":facing,
        "editable_anchor":point(editable_anchor),"editable_bounds":[point(min+shift),point(max+shift)],
        "shape_count":art.map_or(0, |a| a.shapes.len()), "ports":ports
    });
    if artwork {
        symbol["artwork"] = art.map_or_else(|| json!([]), shapes);
    }
    Ok(symbol)
}

pub(super) fn report(
    def: &CircuitDefinition,
    interface: &Interface,
    change: &mut Value,
) -> Result<()> {
    let mut symbol = describe(def, interface, false)?;
    change["slots"] = symbol.as_object_mut().unwrap().remove("ports").unwrap();
    change["symbol"] = symbol;
    Ok(())
}

fn invalid_pin(circuit: Id, pin: Id) -> Error {
    let mut error = Error::new("invalid_project", "Missing symbol binding or Pin identity.");
    error.details = json!({"circuit":circuit,"field_path":"appearance.ports","pin":pin});
    error
}

#[cfg(test)]
mod tests;
