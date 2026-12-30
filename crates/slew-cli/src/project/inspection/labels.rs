//! Document and static scene label geometry shared by metrics and component previews.
use super::super::point;
use super::TextScope;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slew_core::{Circuit, Component, Id, LabelEstimate, Point};
use slew_editor::{RectF, drawing, scene::RecordingCanvasSink};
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

    pub(crate) fn captions(&self, component: &Component) -> Result<Vec<Value>> {
        let mut circuit = Circuit::default();
        circuit.components.push(component.clone());
        let mut captions = self
            .scoped_layout(&circuit, TextScope::Static)?
            .items
            .into_iter()
            .filter(|item| {
                item.branch.is_some()
                    || matches!(
                        item.label.kind,
                        "frame_badge"
                            | "callout_badge"
                            | "slice_range"
                            | "reduction_op"
                            | "actual_caption"
                            | "expected_caption"
                            | "enable_caption"
                    )
            })
            .map(|item| item.owner())
            .collect::<Vec<_>>();
        captions.sort_by_key(|item| {
            (
                item["port_index"].as_u64(),
                item["object_kind"] == "branch_index",
            )
        });
        Ok(captions)
    }

    pub(crate) fn route_labels(
        &self,
        c: &Circuit,
        soft: bool,
    ) -> Result<Vec<slew_core::routing::Keepout>> {
        use slew_core::routing::{Keepout, RouteLabel};
        let make = |item: Item<'_>| Keepout {
            min: item.label.bounds.0,
            max: item.label.bounds.1,
            label: Some(RouteLabel {
                owner: Some(item.component.id),
                branch: item.branch,
                port_index: item.port,
                kind: item.label.kind,
                source: self.source(),
                soft,
            }),
        };
        if soft {
            return Ok(self
                .scoped_layout(c, TextScope::Static)?
                .items
                .into_iter()
                .map(make)
                .collect());
        }
        // Preserve the document scope and source order of legacy hard obstacles.
        let mut families = BTreeSet::new();
        let mut boxes = vec![];
        for component in &c.components {
            for label in self.items(component, &mut families)? {
                boxes.push(make(Item::new(component, label)));
            }
        }
        Ok(boxes)
    }

    /// Independent final check, including frozen wires already attached to this net.
    pub(crate) fn unrelated_hits(
        &self,
        c: &Circuit,
        soft: bool,
        ports: &BTreeMap<(Id, usize), usize>,
        wires: &BTreeMap<Id, usize>,
    ) -> Result<BTreeMap<usize, Value>> {
        let labels = self.scoped_layout(
            c,
            if soft {
                TextScope::Static
            } else {
                TextScope::Document
            },
        )?;
        let mut findings = BTreeMap::new();
        for (i, wire, [from, to]) in labels.collisions() {
            let item = &labels.items[i];
            let net = wires[&wire];
            let binding = item
                .port
                .or_else(|| (item.component.ports().len() == 1).then_some(0));
            if !binding.is_some_and(|port| ports.get(&(item.component.id, port)) == Some(&net)) {
                findings.entry(net).or_insert_with(|| {
                    json!({
                        "wire_id":wire,"net_id":net,"owner":item.owner(),"from":from,"to":to,
                        "relation":"unrelated","source":self.source(),"space":"world"
                    })
                });
            }
        }
        Ok(findings)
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
        self.scoped_layout(c, TextScope::Document)
    }

    fn scoped_layout<'a>(&self, c: &'a Circuit, scope: TextScope) -> Result<LabelLayout<'a>> {
        let mut families = BTreeSet::new();
        let mut incomplete = BTreeSet::new();
        let mut items = Vec::new();
        for component in &c.components {
            if scope == TextScope::Document {
                for label in self.items(component, &mut families)? {
                    items.push(Item::new(component, label));
                }
                continue;
            }
            let mut local = component.clone();
            local.position = Point::ZERO;
            if let Some(sink) = &self.sink {
                for entry in sink
                    .measure_static_labels(&local, &mut families)
                    .map_err(|e| Error::new("unavailable", e))?
                {
                    items.push(Item::scene(
                        component,
                        entry.label,
                        entry.bounds,
                        Some(entry.ink),
                    ));
                }
            } else {
                let start = items.len();
                for mut label in component.estimated_labels() {
                    label.kind = match component.kind {
                        slew_core::Kind::Frame => "frame_badge",
                        slew_core::Kind::Callout => "callout_badge",
                        _ => label.kind,
                    };
                    items.push(Item::new(component, label));
                }
                let end = items.len();
                // Fill any gaps in the core inventory from actual scene operations.
                let stub = RecordingCanvasSink::default();
                for label in drawing::static_labels(&local, &stub) {
                    if label.op.text.trim().is_empty()
                        || items[start..end]
                            .iter()
                            .any(|item| item.label.kind == label.kind)
                    {
                        continue;
                    }
                    let bounds = label.estimated_bounds();
                    if !bounds.is_finite() {
                        incomplete.insert(label.kind);
                        continue;
                    }
                    if bounds.width() > 0. && bounds.height() > 0. {
                        items.push(Item::scene(component, label, bounds, None));
                    }
                }
            }
        }
        items.sort_by_key(|item| (item.label.bounds.0.x, item.component.id));
        Ok(LabelLayout {
            c,
            items,
            families,
            incomplete,
        })
    }

    pub(super) fn report(
        &self,
        c: &Circuit,
        nets: &BTreeMap<Id, usize>,
        contacts: &BTreeSet<(Id, Option<usize>, usize)>,
        scope: TextScope,
        layout: &mut Value,
    ) -> Result<()> {
        let source = self.source();
        let labels = self.scoped_layout(c, scope)?;
        let item = |i: usize| labels.items[i].owner();
        layout["label_overlaps"] = labels.overlaps().map(|(a, b, bounds)| {
            json!({"a":item(a),"b":item(b),"bounds":bounds,"source":source,"space":"world"})
        }).collect();
        let (mut captions, mut unrelated, mut branches) = (0usize, 0usize, 0usize);
        layout["wire_label_collisions"] = labels
            .collisions()
            .map(|(i, wire, [from, to])| {
                let hit = &labels.items[i];
                let net = nets[&wire];
                // Artwork carries no electrical pin binding. On a multiport device
                // a coincident net alone cannot establish ownership of that text.
                let unbound = matches!(hit.label.kind, "interface_text" | "plugin_text")
                    && hit.component.ports().len() > 1;
                let relation = if unbound || !contacts.contains(&(hit.component.id, hit.port, net))
                {
                    unrelated += 1;
                    "unrelated"
                } else if hit.branch.is_some() {
                    branches += 1;
                    "self_branch_caption"
                } else if hit.label.kind == "width_caption" {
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
        if scope == TextScope::Static {
            layout["self_branch_caption_collisions"] = branches.into();
            report["text_scope"] = json!(scope);
            report["included"] = json!([
                "label",
                "text",
                "internal",
                "pla_internal",
                "width_caption",
                "frame_badge",
                "callout_badge",
                "slice_range",
                "reduction_op",
                "actual_caption",
                "expected_caption",
                "enable_caption",
                "branch_caption",
                "branch_index",
                "interface_text",
                "plugin_text"
            ]);
            report["excluded"] = json!([
                "runtime_values",
                "pin_markings",
                "pla_dimensions",
                "unnamed_tunnel_placeholder",
                "component_symbols",
                "dynamic_plugin_text"
            ]);
            report["incomplete_kinds"] = json!(labels.incomplete);
        }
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
    items: Vec<Item<'a>>,
    families: BTreeSet<String>,
    incomplete: BTreeSet<&'static str>,
}

type Bounds = [[i32; 2]; 2];

impl LabelLayout<'_> {
    pub(crate) fn overlaps(&self) -> impl Iterator<Item = (usize, usize, Bounds)> {
        self.items.iter().enumerate().flat_map(|(i, item)| {
            let (a, b) = item.label.bounds;
            self.items[i + 1..]
                .iter()
                .take_while(move |rhs| rhs.label.bounds.0.x < b.x)
                .enumerate()
                .filter_map(move |(j, rhs)| {
                    let (x, y) = rhs.label.bounds;
                    let bounds = intersection(a, b, x, y, false)?;
                    if let (Some(l), Some(r)) = (item.exact, rhs.exact)
                        && !intersects(l, r, false)
                    {
                        return None;
                    }
                    Some((i, i + 1 + j, bounds))
                })
        })
    }

    pub(crate) fn collisions(&self) -> impl Iterator<Item = (usize, Id, Bounds)> {
        self.items.iter().enumerate().flat_map(|(i, item)| {
            let (a, b) = item.label.bounds;
            self.c.wires.iter().filter_map(move |wire| {
                let min = Point::new(wire.a.x.min(wire.b.x), wire.a.y.min(wire.b.y));
                let max = Point::new(wire.a.x.max(wire.b.x), wire.a.y.max(wire.b.y));
                let bounds = intersection(a, b, min, max, true)?;
                if let Some(l) = item.exact
                    && !intersects(l, world_line(min, max), true)
                {
                    return None;
                }
                Some((i, wire.id, bounds))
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

type Box64 = [[f64; 2]; 2];

fn world_line(min: Point, max: Point) -> Box64 {
    [min, max].map(|p| [f64::from(p.x), f64::from(p.y)])
}

fn intersects(a: Box64, b: Box64, segment: bool) -> bool {
    let [w, h] = [0, 1].map(|i| a[1][i].min(b[1][i]) - a[0][i].max(b[0][i]));
    if segment {
        w >= 0. && h >= 0. && w + h > 0.
    } else {
        w > 0. && h > 0.
    }
}

struct Item<'a> {
    component: &'a Component,
    label: LabelEstimate,
    branch: Option<usize>,
    port: Option<usize>,
    anchor: Option<[f64; 2]>,
    exact: Option<Box64>,
    ink: Option<Box64>,
}

impl<'a> Item<'a> {
    fn new(component: &'a Component, label: LabelEstimate) -> Self {
        Self {
            component,
            label,
            branch: None,
            port: None,
            anchor: None,
            exact: None,
            ink: None,
        }
    }

    fn scene(
        component: &'a Component,
        text: drawing::StaticText,
        bounds: RectF,
        ink: Option<RectF>,
    ) -> Self {
        let pos = component.position;
        let world = |p: slew_editor::PointF| {
            [
                f64::from(pos.x) + f64::from(p.x),
                f64::from(pos.y) + f64::from(p.y),
            ]
        };
        let rect = |r: RectF| [world(r.min), world(r.max)];
        let min = Point::new(bounds.min.x.floor() as i32, bounds.min.y.floor() as i32);
        let max = Point::new(bounds.max.x.ceil() as i32, bounds.max.y.ceil() as i32);
        Self {
            component,
            branch: text.branch_index,
            port: text.port_index(),
            anchor: Some(world(text.op.anchor)),
            exact: ink.map(|_| rect(bounds)),
            ink: ink.map(rect),
            label: LabelEstimate {
                kind: text.kind,
                text: text.op.text,
                bounds: (pos + min, pos + max),
            },
        }
    }

    fn owner(&self) -> Value {
        let c = self.component;
        let label = &self.label;
        let mut result = json!({"id":c.id,"kind":c.kind.name(),"label":label.text,"object_kind":label.kind,
            "bounds":[point(label.bounds.0),point(label.bounds.1)]});
        if let Some(branch) = self.branch {
            result["branch_index"] = branch.into();
            result["port_index"] = json!(self.port);
        }
        if let Some(anchor) = self.anchor {
            result["anchor"] = json!(anchor);
        }
        if let Some(ink) = self.ink {
            result["ink_bounds"] = json!(ink);
            if matches!(label.kind, "frame_badge" | "callout_badge") {
                result["badge_bounds"] = json!(self.exact);
            }
        }
        result
    }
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
