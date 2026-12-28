//! Declarative, grid-aligned symbols. Pin identity owns each binding.
use super::{Aliases, Reference, circuit, connect, invalid};
use crate::{
    Result,
    project::{appearance::text_baseline, interface_ports, point},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slew_core::{
    AgentIdKind, Appearance, ArtworkFont, Component, Facing, Geometry, Id, Kind, Paint, Point,
    Project, Rgb, TextAnchor,
};
use std::collections::{BTreeMap, BTreeSet};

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
        let appearance = layout.map(|l| l.build(project, id, aliases)).transpose()?;
        install(project, id, appearance, change)
    }
    fn resolve(&self, project: &Project, aliases: &Aliases) -> Result<Id> {
        let target = match self {
            Self::Id(id) | Self::Circuit(id) => Reference::Id(*id),
            Self::Alias(name) | Self::CircuitAlias(name) => Reference::Alias(name.clone()),
            Self::AgentId(id) | Self::OwnerAgentId(id) => Reference::AgentId(id.clone()),
        };
        let (_, id) = target.resolve_in(project, AgentIdKind::Circuit, None, aliases)?;
        Ok(id)
    }
}

fn contacts(project: &Project, id: Id) -> BTreeMap<(Id, Id), Value> {
    project
        .circuits
        .iter()
        .flat_map(|def| {
            def.circuit
                .components
                .iter()
                .filter(move |c| c.kind == Kind::Subcircuit(id))
                .map(|c| ((def.id, c.id), super::diff::contacts(def, c)))
        })
        .collect()
}

fn install(
    project: &mut Project,
    id: Id,
    appearance: Option<Appearance>,
    change: &mut Value,
) -> Result<()> {
    let before = contacts(project, id);
    circuit(project, id)?.appearance = appearance;
    project.refresh_interfaces(false);
    let interface = project.circuit(id).expect("resolved circuit").interface();
    change["circuit"] = id.into();
    change["bounds"] = json!([point(interface.min), point(interface.max)]);
    change["interface_ports"] = interface_ports(&interface);
    let mut symbol = json!({});
    crate::project::appearance::describe(&interface, &mut symbol);
    change["slots"] = symbol["appearance"]["ports"].take();
    change["parent_contacts"] = contacts(project, id)
        .into_iter()
        .filter_map(|(key, after)| {
            let old = before.get(&key)?;
            (old != &after)
                .then(|| json!({"circuit":key.0,"component":key.1,"before":old,"after":after}))
        })
        .collect();
    Ok(())
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Update {
    #[serde(flatten)]
    target: Target,
    preserve_artwork: bool,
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
        if !self.preserve_artwork || self.bindings.is_empty() {
            return Err(super::field_error(
                "bindings",
                "Supply exact binding positions and preserve_artwork:true.",
            ));
        }
        let def = project.circuit(id).unwrap();
        let mut art = def
            .circuit
            .appearance
            .clone()
            .ok_or_else(|| invalid("update_appearance requires an existing custom symbol."))?;
        let mut seen = BTreeSet::new();
        for (index, binding) in self.bindings.iter().enumerate() {
            let path = format!("bindings[{index}]");
            let pin = binding
                .pin
                .component(project, id, aliases, true)
                .map_err(|mut e| {
                    e.details["field_path"] = path.as_str().into();
                    e
                })?;
            aliases.resolved(id, pin.id, super::Role::Constraint, &format!("{path}.pin"));
            let Some(pos) = binding.position else {
                return Err(super::field_error(
                    &path,
                    "Specify an exact drawing position.",
                ));
            };
            if binding.side.is_some()
                || binding.offset.is_some()
                || !seen.insert(pin.id)
                || !art.ports.contains_key(&pin.id)
            {
                return Err(super::field_error(
                    &path,
                    "Bind each existing Pin once using only position.",
                ));
            }
            art.ports.insert(pin.id, super::point(pos)?);
        }
        if art.ports.values().collect::<BTreeSet<_>>().len() != art.ports.len() {
            return Err(super::field_error(
                "bindings",
                "Symbol slots must be distinct.",
            ));
        }
        art.validate(
            &def.circuit
                .components
                .iter()
                .filter(|p| p.kind == Kind::Pin)
                .map(|p| p.id)
                .collect(),
        )
        .map_err(|s| super::field_error("bindings", &s))?;
        install(project, id, Some(art), change)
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
    ports: Vec<PortPlacement>,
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

fn grid(n: i32) -> Result<i32> {
    if !(0..=2000).contains(&n) || n % 10 != 0 {
        return Err(invalid(
            "Use multiples of 10 from 0 to 2000 for symbol coordinates.",
        ));
    }
    Ok(n)
}

fn dimension(explicit: Option<i32>, auto: i32) -> Result<i32> {
    let n = grid(explicit.unwrap_or((auto + 9) / 10 * 10))?;
    if n < 20 {
        return Err(invalid("Symbol dimensions must be at least 20."));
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
            ports: Vec::new(),
            require_all_pins: None,
        }
    }

    fn build(&self, project: &Project, owner: Id, aliases: &Aliases) -> Result<Appearance> {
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
        for (index, port) in self.ports.iter().enumerate() {
            let pin = port
                .pin
                .component(project, owner, aliases, true)
                .map_err(|e| invalid(e.message))?;
            aliases.resolved(
                owner,
                pin.id,
                super::Role::Constraint,
                &format!("ports[{index}].pin"),
            );
            if pin.kind != Kind::Pin || explicit.insert(pin.id, port).is_some() {
                return Err(invalid("Bind each Pin at most once."));
            }
            match (port.side, port.offset, port.position) {
                (Some(side), offset, None) => {
                    let offset = grid(offset.unwrap_or(0))?;
                    if vertical(side) {
                        max.y = max.y.max(offset);
                    } else {
                        max.x = max.x.max(offset);
                    }
                }
                (None, None, Some([x, y])) => {
                    max.x = max.x.max(grid(x)?);
                    max.y = max.y.max(grid(y)?);
                }
                _ => {
                    return Err(invalid(
                        "Supply side with optional offset, or position alone.",
                    ));
                }
            }
        }

        if self.require_all_pins == Some(true) && explicit.len() != pins.len() {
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
            let placement = explicit.get(&pin.id);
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
                width,
                text_width
                    .max((max.x + 10).min(2000))
                    .max(pitch(Facing::North, Facing::South)),
            )?,
            dimension(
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
        let mut used = BTreeSet::new();
        // Reserve all exact locations before filling gaps, independent of request order.
        for &(pin, side, offset, position) in &slots {
            if let Some(p) = position.or_else(|| offset.map(|n| edge(side, n, size))) {
                if p.x > size.x
                    || p.y > size.y
                    || (p.x != 0 && p.x != size.x && p.y != 0 && p.y != size.y)
                    || !used.insert(p)
                {
                    return Err(invalid(
                        "Port positions must be distinct points on the box boundary.",
                    ));
                }
                art.ports.insert(pin.id, p);
            }
        }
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
                .find(|&p| used.insert(p))
                .ok_or_else(|| invalid("No free port position on this edge."))?;
            art.ports.insert(pin.id, p);
        }
        let ink = self.stroke.unwrap_or([23, 39, 56]);
        art.add(
            Geometry::Rect {
                a: Point::ZERO,
                b: size,
                radius: 0,
            },
            Paint {
                fill: Some(self.fill.unwrap_or([244, 248, 252])),
                stroke: Some(ink),
                width: 2,
            },
        )
        .ok_or_else(|| invalid("Invalid symbol rectangle."))?;
        text(
            &mut art,
            title,
            Point::new(size.x / 2, size.y / 2),
            TextAnchor::Middle,
            size,
            ink,
            true,
        )?;
        if self.pin_labels.unwrap_or(true) {
            for (pin, side, _, _) in slots {
                label(&mut art, pin, side, size, ink)?;
            }
        }
        art.validate(&pins.iter().map(|p| p.id).collect())
            .map_err(invalid)?;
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
        text_baseline(at.y, pixels, size.y),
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
