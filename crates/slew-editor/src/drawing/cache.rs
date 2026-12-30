//! Derived geometry only: never cached signals, simulation state or document history.
use super::*;

#[derive(Default)]
struct Index {
    nodes: Vec<Node>,
    entries: Vec<(RectF, usize)>,
}
struct Node {
    bounds: RectF,
    range: std::ops::Range<usize>,
    end: usize,
}
impl Index {
    // Flat bounding volume hierarchy. Traversal skips entire branches, including
    // long segments which would otherwise span thousands of uniform grid cells.
    fn build(rects: impl Iterator<Item = RectF>) -> Self {
        let mut tree = Self {
            entries: rects.enumerate().map(|(i, r)| (r, i)).collect(),
            ..Default::default()
        };
        tree.split(0..tree.entries.len());
        tree
    }
    fn split(&mut self, range: std::ops::Range<usize>) {
        let items = &mut self.entries[range.clone()];
        let bounds = items.iter().fold(RectF::EMPTY, |r, (b, _)| r.union(*b));
        let index = self.nodes.len();
        self.nodes.push(Node {
            bounds,
            range: range.clone(),
            end: 0,
        });
        if items.len() > 16 {
            let mid = items.len() / 2;
            let coord = |(r, _): &(RectF, usize)| {
                if bounds.width() > bounds.height() {
                    r.center().x
                } else {
                    r.center().y
                }
            };
            items.select_nth_unstable_by(mid, |a, b| coord(a).total_cmp(&coord(b)));
            let cut = range.start + mid;
            self.split(range.start..cut);
            self.split(cut..range.end);
        }
        self.nodes[index].end = self.nodes.len();
    }
    fn query(&self, clip: RectF, result: &mut Vec<usize>) {
        result.clear();
        if self
            .nodes
            .first()
            .is_some_and(|root| clip.contains_rect(root.bounds))
        {
            // A fitted sheet is already in document order before BVH partitioning.
            result.extend(0..self.entries.len());
            return;
        }
        let mut i = 0;
        while i < self.nodes.len() {
            let node = &self.nodes[i];
            if !node.bounds.intersects(clip) {
                i = node.end;
                continue;
            }
            if node.range.len() <= 16 || clip.contains_rect(node.bounds) {
                result.extend(
                    self.entries[node.range.clone()]
                        .iter()
                        .filter_map(|(r, j)| r.intersects(clip).then_some(*j)),
                );
                i = node.end;
            } else {
                i += 1;
            }
        }
        result.sort_unstable();
    }
}

fn extent(c: &Component, ports: &[Point]) -> RectF {
    let mut r = super::bounds(c);
    for &port in ports {
        r.extend_with(crate::bounds::pos(port));
    }
    // Unknown custom artwork and interface labels can extend beyond the
    // picking rectangle. Keep these candidates until their ink is measured.
    if matches!(c.kind, Kind::Subcircuit(_)) {
        return RectF::from_min_max(
            Vec2F::splat(f32::MIN).to_point(),
            Vec2F::splat(f32::MAX).to_point(),
        );
    }
    let chars = c.label.chars().count() as f32;
    r.expand(24. + chars * 2. * f32::from(c.font.size))
}

#[derive(Default)]
pub struct CircuitCache {
    // Standalone callers compare the whole document. A revision identifies
    // all other changes, so only the wire topology needs a snapshot there.
    document: Option<Circuit>,
    key: Option<(Id, u64)>,
    versioned_wires: Vec<slew_core::Wire>,
    generation: u64,
    bodies: Index,
    segments: Index,
    points: Index,
    pub(super) visible_wires: Vec<usize>,
    pub(super) visible_markers: Vec<usize>,
    pub(super) visible_bodies: Vec<usize>,
    pub(super) visible_underlays: Vec<usize>,
    has_underlays: bool,
    base_visibility: BaseVisibility,
    query_rect: Option<RectF>,
    pub(super) badges: Vec<RectF>,
    measured_zoom: Vec<f32>,
    ports: Vec<Vec<Point>>,
    pub(super) markers: Vec<(Point, Option<Id>)>,
    selection: BTreeSet<Id>,
    pub(super) selected_net: BTreeSet<Id>,
    visual_bounds: Vec<Option<RectF>>,
    scale: Option<f32>,
    compact: Option<f32>,
    artwork_outline: bool,
    language: Option<crate::i18n::Language>,
}
impl CircuitCache {
    /// Call when backend font definitions, layout options or fallback faces change.
    pub fn invalidate_bounds(&mut self) {
        self.visual_bounds.fill(None);
    }
    pub fn markers(&self) -> &[(Point, Option<Id>)] {
        &self.markers
    }
    pub fn selected_net(&self) -> &BTreeSet<Id> {
        &self.selected_net
    }
    /// World-space ink extents for components with stable geometry, in document order.
    pub fn visual_bounds(&self) -> &[Option<RectF>] {
        &self.visual_bounds
    }
    pub fn working_generation(&self) -> u64 {
        self.generation
    }
    pub(super) fn set_base_visibility(&mut self, visibility: BaseVisibility) {
        if self.base_visibility != visibility {
            self.base_visibility = visibility;
            self.query_rect = None;
            self.invalidate_bounds();
            self.generation = self.generation.wrapping_add(1);
        }
    }
    pub(super) fn query(&mut self, world: RectF, circuit: &Circuit) {
        if self.query_rect == Some(world) {
            return;
        }
        self.query_rect = Some(world);
        self.segments.query(world, &mut self.visible_wires);
        self.points.query(world, &mut self.visible_markers);
        self.bodies.query(world, &mut self.visible_bodies);
        self.visible_underlays.clear();
        if self.has_underlays || !self.base_visibility.text {
            self.visible_bodies.retain(|&i| {
                let kind = circuit.components[i].kind;
                if !self.base_visibility.shows(kind) {
                    return false;
                }
                if matches!(kind, Kind::Frame | Kind::Callout) {
                    self.visible_underlays.push(i);
                    false
                } else {
                    true
                }
            });
        }
    }
    pub fn synchronize(&mut self, circuit: &Circuit, selection: &BTreeSet<Id>) {
        self.key = None;
        let changed = self.document.as_ref() != Some(circuit);
        self.update(circuit, selection, changed);
    }

    /// The revision must uniquely identify the working copy, including
    /// unpublished gestures and document replacements that reuse circuit IDs.
    pub fn synchronize_revision(
        &mut self,
        circuit: &Circuit,
        id: Id,
        revision: u64,
        selection: &BTreeSet<Id>,
    ) {
        let key = Some((id, revision));
        let changed = self.key != key;
        self.key = key;
        self.update(circuit, selection, changed);
    }

    fn update(&mut self, circuit: &Circuit, selection: &BTreeSet<Id>, changed: bool) {
        if changed {
            let ports: Vec<_> = circuit.components.iter().map(Component::ports).collect();
            let old_wires = self
                .document
                .as_ref()
                .map_or(&self.versioned_wires, |c| &c.wires);
            let wires_changed = *old_wires != circuit.wires;
            if self.ports != ports || wires_changed {
                let index = slew_core::WireIndex::new(&circuit.wires);
                self.markers = circuit
                    .junctions()
                    .into_iter()
                    .chain(circuit.dangling_ends())
                    .map(|point| {
                        // Keep the previous first-in-document color at a junction.
                        let mut first = None;
                        index.visit(point, |i, _| {
                            first = Some(first.map_or(i, |j: usize| i.min(j)))
                        });
                        (point, first.map(|i| circuit.wires[i].id))
                    })
                    .collect();
                self.ports = ports;
            }
            self.generation = self.generation.wrapping_add(1);
            self.query_rect = None;
            self.has_underlays = circuit
                .components
                .iter()
                .any(|c| matches!(c.kind, Kind::Frame | Kind::Callout));
            self.bodies = Index::build(
                circuit
                    .components
                    .iter()
                    .zip(&self.ports)
                    .map(|(c, ports)| extent(c, ports)),
            );
            self.segments = Index::build(
                circuit
                    .wires
                    .iter()
                    .map(|w| RectF::from_points(crate::bounds::pos(w.a), crate::bounds::pos(w.b))),
            );
            self.points = Index::build(self.markers.iter().map(|(p, _)| {
                let p = crate::bounds::pos(*p);
                RectF::from_points(p, p)
            }));
            self.measured_zoom = vec![0.; circuit.components.len()];
            if self.key.is_some() {
                if self.document.take().is_some() || wires_changed {
                    self.versioned_wires.clone_from(&circuit.wires);
                }
            } else {
                self.versioned_wires = Vec::new();
                self.document = Some(circuit.clone());
            }
            self.visual_bounds = vec![None; circuit.components.len()];
        }
        if !changed && selection.is_empty() && self.selection.is_empty() {
            return;
        }
        if changed || self.selection != *selection {
            self.selected_net = connectivity::selected_wires(circuit, selection);
            self.selection.clone_from(selection);
        }
    }

    pub(super) fn prepare_view(&mut self, p: &Painter, artwork_outline: bool) {
        let scale = p.pixels_per_point;
        let compact = p.compact;
        if self.scale != Some(scale)
            || self.compact != compact
            || self.language != Some(crate::i18n::current_language())
            || self.artwork_outline != artwork_outline
        {
            self.visual_bounds.fill(None);
            self.scale = Some(scale);
            self.compact = compact;
            self.artwork_outline = artwork_outline;
            self.language = Some(crate::i18n::current_language());
        }
    }

    pub(super) fn component(
        &mut self,
        index: usize,
        p: &Painter,
        canvas: &Viewport,
        c: &Component,
        ink: ComponentInk<'_>,
    ) {
        let selected = self.selection.contains(&c.id);
        let draw = || {
            super::component_with_ports(
                p,
                canvas,
                (c, &self.ports[index], Some(index)),
                super::ComponentStyle::Canvas {
                    selected,
                    ghost: false,
                },
                ink,
            )
        };
        if !static_extent(c) {
            draw();
            return;
        }
        // Fixed-pixel ink changes its world extent on zoom. Measure the new
        // extent once, including for unbounded custom subcircuit artwork.
        if let Some(bounds) = self.visual_bounds[index]
            && self.measured_zoom[index] == canvas.camera.zoom
        {
            let screen = RectF::from_min_max(
                canvas.screen_vec(bounds.min.to_vec()),
                canvas.screen_vec(bounds.max.to_vec()),
            );
            if !screen
                .expand(1.0_f32.max(p.pixels_per_point.recip()))
                .intersects(p.clip_rect())
            {
                return;
            }
            draw();
            return;
        }
        let painted = p.capture_bounds(draw);
        let body = super::bounds(c);
        let selection = RectF::from_min_max(
            canvas.screen_vec(body.min.to_vec()),
            canvas.screen_vec(body.max.to_vec()),
        )
        .expand(9.0);
        let all = painted.union(selection);
        if all.is_finite() {
            self.measured_zoom[index] = canvas.camera.zoom;
            self.visual_bounds[index] = Some(RectF::from_min_max(
                canvas.world(all.min).to_point(),
                canvas.world(all.max).to_point(),
            ));
        }
    }
}

pub(super) fn static_extent(c: &Component) -> bool {
    // Positive list: newly added kinds and all runtime-sized artwork must use the
    // normal renderer until their visual extent is known to be independent of state.
    matches!(
        c.kind,
        Kind::Tunnel
            | Kind::Text
            | Kind::Frame
            | Kind::Callout
            | Kind::BitSlice
            | Kind::ReductionGate
            | Kind::Gate(_)
            | Kind::Parity(_)
            | Kind::ControlledBuffer
            | Kind::ControlledInverter
            | Kind::PullResistor
            | Kind::Transistor
            | Kind::TransmissionGate
            | Kind::Constant
            | Kind::Power
            | Kind::Ground
            | Kind::Splitter
            | Kind::BitExtender
            | Kind::Plexer(_)
            | Kind::Arithmetic(_)
            | Kind::PlaRom
            | Kind::Subcircuit(_)
    )
}
