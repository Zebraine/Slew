//! Declarative, grid-aligned symbols. Pin identity owns each binding.
mod effects;
use super::{Aliases, Reference, circuit, connect, field_error, invalid};
use crate::{
    Error, Result,
    project::{appearance, interface_ports, point},
};
pub(super) use effects::{Effects, binding_changes};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slew_core::{
    AgentIdKind, Appearance, ArtworkFont, Component, Facing, Geometry, Id, Kind, Paint, Point,
    Project, Rgb, TextAnchor,
};
use std::collections::BTreeMap;

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Circuit(Id),
    CircuitAlias(String),
    Id(Id),
    AgentId(String),
    OwnerAgentId(String),
    Alias(String),
}

impl Target {
    pub(super) fn apply(
        &self,
        project: &mut Project,
        aliases: &Aliases,
        layout: Option<&Layout>,
        change: &mut Value,
    ) -> Result<()> {
        let id = self.resolve(project, aliases)?;
        let appearance = if let Some(layout) = layout {
            if !layout.replace_artwork
                && project
                    .circuit(id)
                    .unwrap()
                    .circuit
                    .appearance
                    .as_ref()
                    .is_some_and(|a| !a.shapes.is_empty())
            {
                return Err(target_error(
                    field_error(
                        "replace_artwork",
                        "Set replace_artwork:true to replace custom shapes, or use update_appearance for binding edits.",
                    ),
                    id,
                ));
            }
            Some(
                layout
                    .build(project, id, aliases, change)
                    .map_err(|e| target_error(e, id))?,
            )
        } else {
            None
        };
        install(project, id, appearance, change)
    }
    fn resolve(&self, project: &Project, aliases: &Aliases) -> Result<Id> {
        let (field, target) = match self {
            Self::Id(id) => ("id", Reference::Id(*id)),
            Self::Circuit(id) => ("circuit", Reference::Id(*id)),
            Self::Alias(name) => ("alias", Reference::Alias(name.clone())),
            Self::CircuitAlias(name) => ("circuit_alias", Reference::Alias(name.clone())),
            Self::AgentId(id) => ("agent_id", Reference::AgentId(id.clone())),
            Self::OwnerAgentId(id) => ("owner_agent_id", Reference::AgentId(id.clone())),
        };
        let (_, id) = target
            .resolve_in(project, AgentIdKind::Circuit, None, aliases)
            .map_err(|mut e| {
                e.details["field_path"] = field.into();
                e.details["selector"] = json!(self);
                e
            })?;
        Ok(id)
    }
}

fn target_error(mut error: Error, id: Id) -> Error {
    error.details["circuit"] = id.into();
    error
}

fn pin_error(mut error: Error, pin: Id) -> Error {
    error.details["pin"] = pin.into();
    error
}

fn install(
    project: &mut Project,
    id: Id,
    appearance: Option<Appearance>,
    change: &mut Value,
) -> Result<()> {
    let before = Effects::capture(project, id);
    circuit(project, id)?.appearance = appearance;
    project.refresh_interfaces(false);
    let def = project.circuit(id).expect("resolved circuit");
    let interface = def.interface();
    change["circuit"] = id.into();
    change["bounds"] = json!([point(interface.min), point(interface.max)]);
    change["interface_ports"] = interface_ports(&interface);
    appearance::report(def, &interface, change)?;
    change["materialized_default"] = change.get("default_appearance").is_some().into();
    before.report(project, change);
    Ok(())
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Update {
    #[serde(flatten)]
    target: Target,
    #[serde(default)]
    materialize_default: bool,
    bindings: Vec<PortPlacement>,
}
impl Update {
    pub(super) fn apply(
        &self,
        project: &mut Project,
        aliases: &Aliases,
        change: &mut Value,
    ) -> Result<()> {
        let id = self.target.resolve(project, aliases)?;
        let art = self
            .edit(project, id, aliases, change)
            .map_err(|e| target_error(e, id))?;
        install(project, id, Some(art), change)
    }

    fn edit(
        &self,
        project: &Project,
        id: Id,
        aliases: &Aliases,
        change: &mut Value,
    ) -> Result<Appearance> {
        let def = project.circuit(id).unwrap();
        let default = def.circuit.appearance.is_none();
        if default && !self.materialize_default {
            return Err(field_error(
                "materialize_default",
                "Use materialize_default:true to fix default styling as custom artwork, or use set_appearance.",
            ));
        }
        if !default && self.bindings.is_empty() {
            return Err(field_error(
                "bindings",
                "Supply at least one exact drawing position.",
            ));
        }
        let mut art = def.editable_appearance();
        let mut seen = BTreeMap::new();
        for (index, binding) in self.bindings.iter().enumerate() {
            let path = format!("bindings[{index}]");
            let pin = binding.resolve(project, id, aliases, &path)?;
            if seen.insert(pin, index).is_some() || !art.ports.contains_key(&pin) {
                return Err(pin_error(
                    field_error(&format!("{path}.pin"), "Bind each existing Pin once."),
                    pin,
                ));
            }
            let (None, None, Some([x, y])) = (binding.side, binding.offset, binding.position)
            else {
                return Err(pin_error(
                    field_error(
                        &format!("{path}.position"),
                        "Specify an exact drawing position only.",
                    ),
                    pin,
                ));
            };
            let at = Point::new(x, y);
            if !Appearance::valid_position(at) {
                return Err(pin_error(
                    field_error(
                        &format!("{path}.position"),
                        "Use a drawing position on the 10-unit grid within ±1,000,000.",
                    ),
                    pin,
                ));
            }
            art.ports.insert(pin, at);
        }
        if default {
            let interface = def.default_interface();
            let missing: Vec<_> = interface
                .ports
                .iter()
                .filter(|p| {
                    !seen.contains_key(&p.pin)
                        && appearance::requires_replacement(&interface, p.offset)
                })
                .map(|p| p.pin)
                .collect();
            if !missing.is_empty() {
                let mut error = field_error(
                    "bindings",
                    "Supply explicit editable positions for all off-grid default Pins.",
                );
                error.details["missing_pins"] = json!(missing);
                return Err(error);
            }
            change["default_appearance"] = appearance::describe(def, &interface, false)?;
        }
        // Check the final assignment so two Pins can exchange slots in one edit.
        let mut used = BTreeMap::new();
        for (&pin, &at) in &art.ports {
            if let Some(other) = used.insert(at, pin) {
                let (pin, other) = if seen.contains_key(&pin) {
                    (pin, other)
                } else {
                    (other, pin)
                };
                let path = seen.get(&pin).map_or_else(
                    || "bindings".to_owned(),
                    |i| format!("bindings[{i}].position"),
                );
                let mut error =
                    pin_error(field_error(&path, "Symbol slots must be distinct."), pin);
                error.details["conflicting_pin"] = other.into();
                return Err(error);
            }
        }
        art.validate(
            &def.circuit
                .components
                .iter()
                .filter(|p| p.kind == Kind::Pin)
                .map(|p| p.id)
                .collect(),
        )
        .map_err(|message| field_error("bindings", &message))?;
        Ok(art)
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    #[serde(flatten)]
    pub(super) target: Target,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    width: Option<i32>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    height: Option<i32>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    title: Option<String>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    fill: Option<Rgb>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    stroke: Option<Rgb>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pin_labels: Option<bool>,
    #[serde(default)]
    replace_artwork: bool,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    ports: Option<Vec<PortPlacement>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::supplied"
    )]
    require_all_pins: Option<bool>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PortPlacement {
    pin: connect::Target,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    side: Option<Facing>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    offset: Option<i32>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    position: Option<[i32; 2]>,
}

impl PortPlacement {
    fn resolve(&self, project: &Project, owner: Id, aliases: &Aliases, path: &str) -> Result<Id> {
        let field = format!("{path}.pin");
        let pin = self
            .pin
            .component(project, owner, aliases, true)
            .and_then(|p| {
                if p.kind == Kind::Pin {
                    Ok(p)
                } else {
                    Err(pin_error(invalid("Only Pins can be bound."), p.id))
                }
            })
            .map_err(|mut e| {
                e.details["field_path"] = field.as_str().into();
                e.details["selector"] = json!(self.pin);
                e
            })?;
        aliases.resolved(owner, pin.id, super::Role::Constraint, &field);
        Ok(pin.id)
    }
}

fn grid(n: i32, path: &str) -> Result<i32> {
    if !(0..=2000).contains(&n) || n % 10 != 0 {
        return Err(field_error(
            path,
            "Use multiples of 10 from 0 to 2000 for symbol coordinates.",
        ));
    }
    Ok(n)
}

fn dimension(path: &str, explicit: Option<i32>, auto: i32) -> Result<i32> {
    let n = grid(explicit.unwrap_or((auto + 9) / 10 * 10), path)?;
    if n < 20 {
        return Err(field_error(path, "Symbol dimensions must be at least 20."));
    }
    Ok(n)
}

fn vertical(side: Facing) -> bool {
    matches!(side, Facing::West | Facing::East)
}

fn edge(side: Facing, offset: i32, size: Point) -> Point {
    match side {
        Facing::West => Point::new(0, offset),
        Facing::East => Point::new(size.x, offset),
        Facing::North => Point::new(offset, 0),
        Facing::South => Point::new(offset, size.y),
    }
}

impl Layout {
    pub(super) fn labeled(owner: Id) -> Self {
        Self {
            target: Target::Circuit(owner),
            width: None,
            height: None,
            title: None,
            fill: None,
            stroke: None,
            pin_labels: Some(true),
            ports: None,
            replace_artwork: false,
            require_all_pins: None,
        }
    }

    fn build(
        &self,
        project: &Project,
        owner: Id,
        aliases: &Aliases,
        change: &mut Value,
    ) -> Result<Appearance> {
        let def = project.circuit(owner).expect("resolved circuit");
        let title = self.title.as_deref().unwrap_or(&def.name);
        let pins: Vec<_> = def
            .circuit
            .components
            .iter()
            .filter(|c| c.kind == Kind::Pin)
            .collect();
        let mut explicit = BTreeMap::new();
        let mut max = Point::ZERO;
        for (index, port) in self.ports.iter().flatten().enumerate() {
            let path = format!("ports[{index}]");
            let pin = port.resolve(project, owner, aliases, &path)?;
            if explicit.insert(pin, (index, port)).is_some() {
                return Err(pin_error(
                    field_error(&format!("{path}.pin"), "Bind each Pin at most once."),
                    pin,
                ));
            }
            let coordinate =
                |n, key| grid(n, &format!("{path}.{key}")).map_err(|e| pin_error(e, pin));
            match (port.side, port.offset, port.position) {
                (Some(side), offset, None) => {
                    let offset = coordinate(offset.unwrap_or(0), "offset")?;
                    if vertical(side) {
                        max.y = max.y.max(offset);
                    } else {
                        max.x = max.x.max(offset);
                    }
                }
                (None, None, Some([x, y])) => {
                    max.x = max.x.max(coordinate(x, "position[0]")?);
                    max.y = max.y.max(coordinate(y, "position[1]")?);
                }
                _ => {
                    return Err(pin_error(
                        field_error(
                            &path,
                            "Supply side with optional offset, or position alone.",
                        ),
                        pin,
                    ));
                }
            }
        }

        let require_all = self.require_all_pins.unwrap_or(self.ports.is_some());
        change["require_all_pins"] = require_all.into();
        if require_all && explicit.len() != pins.len() {
            let mut error =
                super::field_error("ports", "Bind every Pin when require_all_pins is true.");
            error.details["missing_pins"] = pins
                .iter()
                .filter(|p| !explicit.contains_key(&p.id))
                .map(|p| Value::from(p.id))
                .collect();
            return Err(error);
        }
        let mut slots = Vec::new();
        let mut counts = [0; 4];
        let mut label_width = 0;
        for &pin in &pins {
            let placement = explicit.get(&pin.id).map(|e| e.1);
            let position = placement
                .and_then(|p| p.position)
                .map(|[x, y]| Point::new(x, y));
            let side = placement
                .and_then(|p| p.side)
                .unwrap_or_else(|| match position {
                    Some(p) if p.x == 0 => Facing::West,
                    Some(p) if p.y == 0 => Facing::North,
                    Some(p) if self.height == Some(p.y) => Facing::South,
                    Some(p) if p.x >= 20 && p.x == self.width.unwrap_or(max.x) => Facing::East,
                    Some(_) => Facing::South,
                    None if pin.output => Facing::East,
                    None => Facing::West,
                });
            counts[side as usize] += 1;
            if self.pin_labels.unwrap_or(true) {
                label_width = label_width.max(pin.label.chars().count() as i32 * 8);
            }
            slots.push((pin, side, placement.and_then(|p| p.offset), position));
        }
        // An absolute point off the top and left edges fixes a missing far edge.
        let mut width = self.width;
        let mut height = self.height;
        for &(_, side, _, position) in &slots {
            if let Some(p) = position {
                if side == Facing::East {
                    width.get_or_insert(p.x);
                }
                if side == Facing::South {
                    height.get_or_insert(p.y);
                }
            }
        }
        let pitch = |a: Facing, b: Facing| 20 * counts[a as usize].max(counts[b as usize]);
        let text_width = title.chars().count() as i32 * 9 + 2 * label_width + 30;
        let size = Point::new(
            dimension(
                "width",
                width,
                text_width
                    .max((max.x + 10).min(2000))
                    .max(pitch(Facing::North, Facing::South)),
            )?,
            dimension(
                "height",
                height,
                60.max((max.y + 10).min(2000))
                    .max(pitch(Facing::West, Facing::East)),
            )?,
        );
        let mut art = Appearance {
            anchor: Point::ZERO,
            facing: Facing::East,
            ports: BTreeMap::new(),
            shapes: vec![],
        };
        let mut used = BTreeMap::new();
        // Reserve all exact locations before filling gaps, independent of request order.
        for &(pin, side, offset, position) in &slots {
            if let Some(p) = position.or_else(|| offset.map(|n| edge(side, n, size))) {
                if p.x > size.x
                    || p.y > size.y
                    || (p.x != 0 && p.x != size.x && p.y != 0 && p.y != size.y)
                {
                    let field = if position.is_some() {
                        "position"
                    } else {
                        "offset"
                    };
                    return Err(pin_error(
                        field_error(
                            &format!("ports[{}].{field}", explicit[&pin.id].0),
                            "Port positions must be on the box boundary.",
                        ),
                        pin.id,
                    ));
                }
                if let Some(other) = used.insert(p, pin.id) {
                    let mut error = pin_error(
                        field_error(
                            &format!("ports[{}]", explicit[&pin.id].0),
                            "Symbol slots must be distinct.",
                        ),
                        pin.id,
                    );
                    error.details["conflicting_pin"] = other.into();
                    return Err(error);
                }
                art.ports.insert(pin.id, p);
            }
        }
        let mut generated = Vec::new();
        for &(pin, side, _, _) in &slots {
            if art.ports.contains_key(&pin.id) {
                continue;
            }
            let length = if vertical(side) { size.y } else { size.x };
            let p = (10..length)
                .step_by(20)
                .chain((20..length).step_by(20))
                .chain([0, length])
                .map(|n| edge(side, n, size))
                .find(|p| !used.contains_key(p))
                .ok_or_else(|| {
                    pin_error(
                        field_error("ports", "No free port position on this edge."),
                        pin.id,
                    )
                })?;
            used.insert(p, pin.id);
            generated.push(pin.id);
            art.ports.insert(pin.id, p);
        }
        let ink = self.stroke.unwrap_or([23, 39, 56]);
        let fill = self.fill.unwrap_or([244, 248, 252]);
        let pin_labels = self.pin_labels.unwrap_or(true);
        let ports: Vec<_> = slots
            .iter()
            .map(|(pin, side, _, _)| {
                let at = art.ports[&pin.id];
                json!({"pin":{"id":pin.id},"side":side,"offset":if vertical(*side){at.y}else{at.x}})
            })
            .collect();
        change["generated_pins"] = json!(generated);
        change["recipe"] = json!({"width":size.x,"height":size.y,"title":title,
            "fill":fill,"stroke":ink,"pin_labels":pin_labels,"ports":ports,"require_all_pins":require_all});
        art.add(
            Geometry::Rect {
                a: Point::ZERO,
                b: size,
                radius: 0,
            },
            Paint {
                fill: Some(fill),
                stroke: Some(ink),
                width: 2,
            },
        )
        .ok_or_else(|| field_error("width", "Invalid symbol rectangle."))?;
        text(
            &mut art,
            title,
            Point::new(size.x / 2, size.y / 2),
            TextAnchor::Middle,
            size,
            ink,
            true,
        )
        .map_err(|e| field_error("title", &e.message))?;
        if pin_labels {
            for (pin, side, _, _) in slots {
                label(&mut art, pin, side, size, ink)
                    .map_err(|e| pin_error(field_error("pin_labels", &e.message), pin.id))?;
            }
        }
        art.validate(&pins.iter().map(|p| p.id).collect())
            .map_err(|s| field_error("ports", &s))?;
        Ok(art)
    }
}

fn label(art: &mut Appearance, pin: &Component, side: Facing, size: Point, ink: Rgb) -> Result<()> {
    let p = art.ports[&pin.id];
    let (at, anchor) = match side {
        Facing::West => (Point::new(5, p.y), TextAnchor::Start),
        Facing::East => (Point::new(size.x - 5, p.y), TextAnchor::End),
        Facing::North => (Point::new(p.x, 10), TextAnchor::Middle),
        Facing::South => (Point::new(p.x, size.y - 10), TextAnchor::Middle),
    };
    text(art, &pin.label, at, anchor, size, ink, false)
}

fn text(
    art: &mut Appearance,
    value: &str,
    at: Point,
    anchor: TextAnchor,
    size: Point,
    ink: Rgb,
    bold: bool,
) -> Result<()> {
    if value.is_empty() {
        return Ok(());
    }
    let chars = value.chars().count() as i32;
    let pixels = (if bold { 12 } else { 10 })
        .min((size.x - 6) * 4 / (3 * chars))
        .max(1);
    let width = (chars * pixels * 3 / 4).max(1);
    if width > size.x {
        return Err(invalid("Text too long for this symbol."));
    }
    let left = match anchor {
        TextAnchor::Middle => width / 2,
        TextAnchor::Start => 0,
        TextAnchor::End => width,
    };
    let at = Point::new(
        at.x.clamp(left, size.x - width + left),
        (at.y + pixels / 2 - 1).max(pixels).min(size.y - 3),
    );
    let font = ArtworkFont {
        size: pixels as u8,
        bold,
        ..Default::default()
    };
    art.add(
        Geometry::Text {
            at,
            text: value.into(),
            font,
            anchor,
        },
        Paint {
            stroke: None,
            fill: Some(ink),
            width: 1,
        },
    )
    .ok_or_else(|| invalid("Invalid symbol text or artwork limit exceeded."))?;
    Ok(())
}
