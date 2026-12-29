//! Document-only label geometry shared by metrics and component previews.
use super::super::point;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slew_core::{Circuit, Component, Id, LabelEstimate, Point};
use slew_editor::drawing;
use slew_render::{SceneSink, text::Fonts};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::OnceLock,
};

#[derive(Debug, Default, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LabelMode {
    #[default]
    Estimated,
    Measured,
}

impl LabelMode {
    pub(crate) fn geometry(self, fonts: &OnceLock<Fonts>) -> Geometry {
        Geometry {
            sink: matches!(self, Self::Measured).then(|| {
                Box::new(SceneSink::with_fonts(
                    1.,
                    fonts.get_or_init(Fonts::default).clone(),
                ))
            }),
        }
    }
}

pub(crate) struct Geometry {
    sink: Option<Box<SceneSink>>,
}

impl Geometry {
    pub(crate) fn source(&self) -> &'static str {
        if self.sink.is_some() {
            "renderer_measured"
        } else {
            "core_estimate"
        }
    }

    pub(crate) fn items(
        &self,
        c: &Component,
        families: &mut BTreeSet<String>,
    ) -> Result<Vec<LabelEstimate>> {
        let Some(sink) = &self.sink else {
            return Ok(c.estimated_labels());
        };
        // Shape at a local origin, then translate the integer enclosure.
        // Large placements must not lose a fractional overhang to f32 rounding.
        let mut local = c.clone();
        local.position = Point::ZERO;
        let mut items = Vec::new();
        for (kind, op) in drawing::document_labels(&local) {
            let ink = sink
                .measure_with_fonts(&op, families)
                .map_err(|e| Error::new("unavailable", e))?
                .ink;
            if ink.width() > 0. && ink.height() > 0. {
                let min = Point::new(ink.min.x.floor() as i32, ink.min.y.floor() as i32);
                let max = Point::new(ink.max.x.ceil() as i32, ink.max.y.ceil() as i32);
                items.push(LabelEstimate {
                    kind,
                    text: op.text,
                    bounds: (c.position + min, c.position + max),
                });
            }
        }
        Ok(items)
    }

    pub(crate) fn label_bounds(&self, c: &Component) -> Result<Option<(Point, Point)>> {
        if self.sink.is_none() {
            return Ok(c.label_bounds());
        }
        Ok(self
            .items(c, &mut BTreeSet::new())?
            .into_iter()
            .map(|label| label.bounds)
            .reduce(union))
    }

    pub(crate) fn layout<'a>(&self, c: &'a Circuit) -> Result<LabelLayout<'a>> {
        let mut families = BTreeSet::new();
        let mut items = Vec::new();
        for component in &c.components {
            for label in self.items(component, &mut families)? {
                items.push((component, label));
            }
        }
        items.sort_by_key(|(c, l)| (l.bounds.0.x, c.id));
        Ok(LabelLayout { c, items, families })
    }

    pub(super) fn report(
        &self,
        c: &Circuit,
        nets: &BTreeMap<Id, usize>,
        contacts: &BTreeSet<(Id, usize)>,
        layout: &mut Value,
    ) -> Result<()> {
        let source = self.source();
        let labels = self.layout(c)?;
        let item = |i: usize| owner(labels.items[i].0, &labels.items[i].1);
        layout["label_overlaps"] = labels.overlaps().map(|(a, b, bounds)| {
            json!({"a":item(a),"b":item(b),"bounds":bounds,"source":source,"space":"world"})
        }).collect();
        let (mut captions, mut unrelated) = (0usize, 0usize);
        layout["wire_label_collisions"] = labels
            .collisions()
            .map(|(i, wire, [from, to])| {
                let (component, label) = &labels.items[i];
                let net = nets[&wire];
                let relation = if !contacts.contains(&(component.id, net)) {
                    unrelated += 1;
                    "unrelated"
                } else if label.kind == "width_caption" {
                    captions += 1;
                    "self_width_caption"
                } else {
                    "self_label"
                };
                json!({"wire_id":wire,"net_id":net,"owner":item(i),"relation":relation,
                "from":from,"to":to,"source":source,"space":"world"})
            })
            .collect();
        layout["self_width_caption_collisions"] = captions.into();
        layout["unrelated_wire_label_collisions"] = unrelated.into();
        let mut report = json!({
            "source":source,"space":"world","host_font_dependent":self.sink.is_some(),
            "included":["label","text","internal","pla_internal","width_caption"],
            "excluded":["interface_artwork","interface_text","runtime_values","pin_markings","pla_dimensions","plugin_artwork","unnamed_tunnel_placeholder"]
        });
        if self.sink.is_some() {
            report["scale"] = json!(1.0);
            report["resolved_fonts"] = json!(labels.families);
        }
        report["items"] = (0..labels.items.len()).map(item).collect();
        layout["labels"] = report;
        Ok(())
    }
}

/// Keep intersections lazy so rendering one category does not compute the other
/// or build the JSON projections for every label and wire.
pub(crate) struct LabelLayout<'a> {
    c: &'a Circuit,
    items: Vec<(&'a Component, LabelEstimate)>,
    families: BTreeSet<String>,
}

type Bounds = [[i32; 2]; 2];

impl LabelLayout<'_> {
    pub(crate) fn overlaps(&self) -> impl Iterator<Item = (usize, usize, Bounds)> {
        self.items.iter().enumerate().flat_map(|(i, (_, label))| {
            let (a, b) = label.bounds;
            self.items[i + 1..]
                .iter()
                .take_while(move |(_, rhs)| rhs.bounds.0.x < b.x)
                .enumerate()
                .filter_map(move |(j, (_, rhs))| {
                    let (x, y) = rhs.bounds;
                    intersection(a, b, x, y, false).map(|bounds| (i, i + 1 + j, bounds))
                })
        })
    }

    pub(crate) fn collisions(&self) -> impl Iterator<Item = (usize, Id, Bounds)> {
        self.items.iter().enumerate().flat_map(|(i, (_, label))| {
            let (a, b) = label.bounds;
            self.c.wires.iter().filter_map(move |wire| {
                let min = Point::new(wire.a.x.min(wire.b.x), wire.a.y.min(wire.b.y));
                let max = Point::new(wire.a.x.max(wire.b.x), wire.a.y.max(wire.b.y));
                intersection(a, b, min, max, true).map(|bounds| (i, wire.id, bounds))
            })
        })
    }
}

pub(crate) fn union((a, b): (Point, Point), (x, y): (Point, Point)) -> (Point, Point) {
    (
        Point::new(a.x.min(x.x), a.y.min(x.y)),
        Point::new(b.x.max(y.x), b.y.max(y.y)),
    )
}

fn owner(c: &Component, label: &LabelEstimate) -> Value {
    json!({"id":c.id,"kind":c.kind.name(),"label":label.text,"object_kind":label.kind,
        "bounds":[point(label.bounds.0),point(label.bounds.1)]})
}
fn intersection(a: Point, b: Point, x: Point, y: Point, segment: bool) -> Option<[[i32; 2]; 2]> {
    let min = [a.x.max(x.x), a.y.max(x.y)];
    let max = [b.x.min(y.x), b.y.min(y.y)];
    let valid = if segment {
        min[0] <= max[0] && min[1] <= max[1] && min != max
    } else {
        min[0] < max[0] && min[1] < max[1]
    };
    valid.then_some([min, max])
}
