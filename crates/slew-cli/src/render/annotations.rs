//! Resolve selectors only after simulation has chosen the rendered definition.
use crate::{
    CheckScope, Error, LabelMode, Reference, Result, Session,
    project::{patch::connect::Endpoint, scope},
    supplied,
};
use serde::{Deserialize, Deserializer, Serialize, de};
use slew_core::{Circuit, Component, Id};
use slew_editor::{PointF, RectF, bounds::pos};
use slew_render::{
    headless::{Overlay, OverlayStyle as Style, RenderOptions, overlay_bounds},
    text::Fonts,
};
use std::{
    collections::{HashMap, HashSet},
    sync::OnceLock,
};

pub(super) fn nonempty<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Vec<T>, D::Error> {
    let items = Vec::deserialize(d)?;
    if items.is_empty() {
        return Err(de::Error::custom("Expected a non-empty list."));
    }
    Ok(items)
}

#[derive(Debug, Deserialize)]
#[serde(try_from = "[[f32; 2]; 2]")]
struct Region(RectF);

impl TryFrom<[[f32; 2]; 2]> for Region {
    type Error = &'static str;
    fn try_from([[x, y], [u, v]]: [[f32; 2]; 2]) -> std::result::Result<Self, Self::Error> {
        let rect = RectF::from_min_max(PointF::new(x, y), PointF::new(u, v));
        if !rect.is_finite() || !rect.size().is_finite() || x > u || y > v {
            return Err("Expected finite world bounds with min_x <= max_x and min_y <= max_y.");
        }
        Ok(Self(rect))
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Focus {
    #[serde(default, deserialize_with = "nonempty")]
    components: Vec<Reference>,
    #[serde(default, deserialize_with = "nonempty")]
    endpoints: Vec<Endpoint>,
    #[serde(default, deserialize_with = "supplied")]
    region: Option<Region>,
    #[serde(default)]
    diagnostics: bool,
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    OverlappingComponents,
    WireBodyCollisions,
    BoundaryHuggingWires,
    DanglingWireEnds,
    UnconnectedPorts,
    CrossingPoints,
    LabelOverlaps,
    WireLabelCollisions,
}

impl Kind {
    fn uses_labels(&self) -> bool {
        matches!(self, Self::LabelOverlaps | Self::WireLabelCollisions)
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct HighlightBox {
    bounds: Region,
    #[serde(default, deserialize_with = "supplied")]
    label: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Overlays {
    #[serde(default, deserialize_with = "nonempty")]
    layout: Vec<Kind>,
    #[serde(default, deserialize_with = "supplied")]
    labels: Option<LabelMode>,
    #[serde(default)]
    electrical: bool,
    #[serde(default, deserialize_with = "nonempty")]
    highlight_components: Vec<Reference>,
    #[serde(default, deserialize_with = "nonempty")]
    highlight_nets: Vec<Endpoint>,
    #[serde(default, deserialize_with = "nonempty")]
    highlight_boxes: Vec<HighlightBox>,
}

#[derive(Default, Serialize)]
pub(super) struct Counts {
    overlapping_components: usize,
    wire_body_collisions: usize,
    boundary_hugging_wires: usize,
    dangling_wire_ends: usize,
    unconnected_ports: usize,
    crossing_points: usize,
    label_overlaps: usize,
    wire_label_collisions: usize,
    electrical_errors: usize,
    electrical_warnings: usize,
    highlight_components: usize,
    highlight_nets: usize,
    highlight_boxes: usize,
    total: usize,
}

fn point([x, y]: [i32; 2]) -> PointF {
    PointF::new(x as f32, y as f32)
}

fn box_marker(bounds: RectF, style: Style) -> Overlay {
    Overlay::Box {
        bounds,
        style,
        label: None,
    }
}

fn ring(at: PointF, style: Style) -> Overlay {
    Overlay::Point {
        at,
        radius: 5.,
        style,
        label: None,
    }
}

fn collision(from: [i32; 2], to: [i32; 2]) -> Overlay {
    Overlay::Segment {
        from: point(from),
        to: point(to),
        style: Style::Collision,
    }
}

fn visual(c: &Component) -> RectF {
    let (a, b) = c.visual_bounds();
    RectF::from_points(pos(a), pos(b))
}

impl Overlays {
    fn validate(&self) -> Result<()> {
        if self.labels.is_some() && !self.layout.iter().any(Kind::uses_labels) {
            return Err(Error::invalid(
                "overlays.labels requires label_overlaps or wire_label_collisions.",
            ));
        }
        if self.layout.is_empty()
            && !self.electrical
            && self.highlight_components.is_empty()
            && self.highlight_nets.is_empty()
            && self.highlight_boxes.is_empty()
        {
            return Err(Error::invalid("Supply at least one overlay source."));
        }
        for b in &self.highlight_boxes {
            if b.label
                .as_ref()
                .is_some_and(|s| s.chars().count() > 64 || s.chars().any(char::is_control))
            {
                return Err(Error::invalid(
                    "Use a single-line highlight box label of at most 64 characters.",
                ));
            }
        }
        Ok(())
    }

    fn diagnostics(
        &self,
        circuit: &Circuit,
        fonts: &OnceLock<Fonts>,
        out: &mut Vec<Overlay>,
        counts: &mut Counts,
    ) -> Result<()> {
        // Process each category once, in a stable paint order independent of request order.
        let wants = |kind| self.layout.contains(&kind);
        if self.layout.iter().any(|kind| !kind.uses_labels()) {
            let layout = circuit.layout_diagnostics();
            if wants(Kind::OverlappingComponents) {
                counts.overlapping_components = layout.overlapping_components.len();
                for item in layout.overlapping_components {
                    let [a, b] = item.bounds.map(point);
                    out.push(box_marker(RectF::from_min_max(a, b), Style::Collision));
                }
            }
            if wants(Kind::WireBodyCollisions) {
                counts.wire_body_collisions = layout.wire_body_collisions.len();
                out.extend(
                    layout
                        .wire_body_collisions
                        .into_iter()
                        .map(|w| collision(w.from, w.to)),
                );
            }
            if wants(Kind::BoundaryHuggingWires) {
                counts.boundary_hugging_wires = layout.boundary_hugging_wires.len();
                out.extend(
                    layout
                        .boundary_hugging_wires
                        .into_iter()
                        .map(|w| Overlay::Segment {
                            from: point(w.from),
                            to: point(w.to),
                            style: Style::Warning,
                        }),
                );
            }
            if wants(Kind::DanglingWireEnds) {
                counts.dangling_wire_ends = layout.dangling_wire_ends.len();
                out.extend(
                    layout
                        .dangling_wire_ends
                        .into_iter()
                        .map(|w| ring(point(w.point), Style::Warning)),
                );
            }
            if wants(Kind::UnconnectedPorts) {
                counts.unconnected_ports = layout.unconnected_ports.len();
                out.extend(
                    layout
                        .unconnected_ports
                        .into_iter()
                        .map(|p| ring(point(p.position), Style::Warning)),
                );
            }
            if wants(Kind::CrossingPoints) {
                counts.crossing_points = layout.crossing_points.len();
                out.extend(
                    layout
                        .crossing_points
                        .into_iter()
                        .map(|p| ring(point(p.point), Style::Collision)),
                );
            }
        }
        if wants(Kind::LabelOverlaps) || wants(Kind::WireLabelCollisions) {
            let labels = self
                .labels
                .unwrap_or_default()
                .geometry(fonts)
                .layout(circuit)?;
            if wants(Kind::LabelOverlaps) {
                for (_, _, bounds) in labels.overlaps() {
                    let [a, b] = bounds.map(point);
                    out.push(box_marker(RectF::from_min_max(a, b), Style::Collision));
                    counts.label_overlaps += 1;
                }
            }
            if wants(Kind::WireLabelCollisions) {
                for (_, _, [from, to]) in labels.collisions() {
                    out.push(collision(from, to));
                    counts.wire_label_collisions += 1;
                }
            }
        }
        Ok(())
    }
}

fn electrical(
    doc: &Session,
    owner: Id,
    circuit: &Circuit,
    out: &mut Vec<Overlay>,
    counts: &mut Counts,
) -> Result<()> {
    let check = doc
        .inspecting()
        .check(Some(&owner.into()), None, CheckScope::Definition)?;
    let components: HashMap<_, _> = circuit.components.iter().map(|c| (c.id, c)).collect();
    for finding in check["diagnostics"].as_array().expect("check diagnostics") {
        if finding["circuit_id"] != owner {
            continue;
        }
        let (style, count) = if finding["severity"] == "error" {
            (Style::Error, &mut counts.electrical_errors)
        } else {
            (Style::Warning, &mut counts.electrical_warnings)
        };
        for id in finding["components"].as_array().expect("check components") {
            let Some(c) = id.as_u64().and_then(|id| components.get(&id)) else {
                continue;
            };
            if let Some(port) = finding["port"].as_u64() {
                out.push(ring(pos(c.ports()[port as usize]), style));
            } else {
                out.push(box_marker(visual(c), style));
            }
            *count += 1;
        }
    }
    Ok(())
}

// Preserve port choices and other selector evidence from the shared edit resolver.
pub(super) fn selector_error(mut error: Error) -> Error {
    if error.code == "invalid_edit" {
        error.code = "invalid_arguments";
    }
    error
}

fn selected_nets(
    doc: &Session,
    owner: Id,
    terminals: &HashMap<(Id, usize), usize>,
    endpoints: &[Endpoint],
) -> Result<HashSet<usize>> {
    endpoints
        .iter()
        .map(|endpoint| {
            let key = endpoint
                .resolve_persistent(&doc.project, owner)
                .map_err(selector_error)?;
            Ok(terminals[&key])
        })
        .collect()
}

pub(super) fn prepare(
    doc: &Session,
    fonts: &OnceLock<Fonts>,
    focus: Option<Focus>,
    overlays: Option<Overlays>,
    options: &mut RenderOptions,
) -> Result<Option<Counts>> {
    if focus.is_none() && overlays.is_none() {
        return Ok(None);
    }
    let owner = options.circuit.unwrap_or(doc.project.main);
    let circuit = &doc
        .project
        .circuit(owner)
        .expect("resolved circuit")
        .circuit;
    let focused = focus.is_some();
    let focus = focus.unwrap_or_default();
    let annotated = overlays.is_some();
    if let Some(overlays) = &overlays {
        overlays.validate()?;
    }
    let overlays = overlays.unwrap_or_default();
    let out = &mut options.overlays;
    let mut counts = Counts::default();
    let mut bounds = focus.region.map_or(RectF::EMPTY, |r| r.0);
    let targets = |refs: &[Reference]| {
        if refs.is_empty() {
            Ok(HashSet::new())
        } else {
            scope::targets(&doc.project, owner, refs).map_err(selector_error)
        }
    };
    let mut selected = targets(&focus.components)?;
    let highlights = targets(&overlays.highlight_components)?;
    if !focus.endpoints.is_empty() || !overlays.highlight_nets.is_empty() {
        let nets = circuit.connectivity();
        let terminals = nets
            .terminals
            .iter()
            .map(|t| ((t.component.id, t.index), t.net))
            .collect();
        let crop = selected_nets(doc, owner, &terminals, &focus.endpoints)?;
        let mark = selected_nets(doc, owner, &terminals, &overlays.highlight_nets)?;
        for (wire, net) in circuit.wires.iter().zip(nets.wire_nets) {
            let (from, to) = (pos(wire.a), pos(wire.b));
            if crop.contains(&net) {
                bounds.extend_with(from);
                bounds.extend_with(to);
            }
            if mark.contains(&net) {
                out.push(Overlay::Segment {
                    from,
                    to,
                    style: Style::Net,
                });
            }
        }
        for terminal in nets.terminals {
            if crop.contains(&terminal.net) {
                selected.insert(terminal.component.id);
            }
            if mark.contains(&terminal.net) {
                out.push(ring(pos(terminal.point), Style::Net));
            }
        }
        counts.highlight_nets = out.len();
    }
    if !selected.is_empty() || !highlights.is_empty() {
        let geometry = LabelMode::Measured.geometry(fonts);
        for c in circuit
            .components
            .iter()
            .filter(|c| selected.contains(&c.id) || highlights.contains(&c.id))
        {
            let mut rect = visual(c);
            if let Some((a, b)) = geometry.label_bounds(c)? {
                rect = rect.union(RectF::from_points(pos(a), pos(b)));
            }
            if selected.contains(&c.id) {
                bounds = bounds.union(rect);
            }
            if highlights.contains(&c.id) {
                out.push(box_marker(rect, Style::Focus));
                counts.highlight_components += 1;
            }
        }
    }
    overlays.diagnostics(circuit, fonts, out, &mut counts)?;
    if overlays.electrical {
        electrical(doc, owner, circuit, out, &mut counts)?;
    }
    counts.highlight_boxes = overlays.highlight_boxes.len();
    for b in overlays.highlight_boxes {
        out.push(Overlay::Box {
            bounds: b.bounds.0,
            style: Style::Keepout,
            label: b.label,
        });
    }
    counts.total = out.len();
    if focus.diagnostics {
        let rect =
            overlay_bounds(out, fonts.get_or_init(Fonts::default).clone()).ok_or_else(|| {
                Error::invalid("focus.diagnostics requires overlays with at least one marker.")
            })?;
        bounds = bounds.union(rect);
    }
    if focused {
        if bounds == RectF::EMPTY {
            return Err(Error::invalid(
                "Supply focus components, endpoints, region or diagnostics=true.",
            ));
        }
        options.world_bounds = Some(bounds);
    }
    Ok(annotated.then_some(counts))
}
