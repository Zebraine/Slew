//! Derived geometry only: never cached signals, simulation state or document history.
use super::*;

#[derive(Default)]
pub struct CircuitCache {
    document: Option<Circuit>,
    ports: BTreeSet<Point>,
    pub(super) markers: Vec<(Point, Option<Id>)>,
    selection: BTreeSet<Id>,
    pub(super) selected_net: BTreeSet<Id>,
    visual_bounds: Vec<Option<RectF>>,
    scale: Option<(f32, f32)>,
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
    pub fn synchronize(&mut self, circuit: &Circuit, selection: &BTreeSet<Id>) {
        let changed = self.document.as_ref() != Some(circuit);
        if changed {
            let ports = circuit
                .components
                .iter()
                .flat_map(Component::ports)
                .collect();
            if self.ports != ports
                || self
                    .document
                    .as_ref()
                    .is_none_or(|old| old.wires != circuit.wires)
            {
                let index = logisim_core::WireIndex::new(&circuit.wires);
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
            // Comparing document values catches in-progress gestures and undo/redo as well
            // as project replacement, including reused IDs. No mutation hook can be missed.
            self.document = Some(circuit.clone());
            self.visual_bounds = vec![None; circuit.components.len()];
        }
        if changed || self.selection != *selection {
            self.selected_net = connectivity::selected_wires(circuit, selection);
            self.selection.clone_from(selection);
        }
    }

    pub(super) fn prepare_view(&mut self, p: &Painter, canvas: &Viewport, artwork_outline: bool) {
        let scale = (canvas.camera.zoom, p.pixels_per_point);
        if self.scale != Some(scale)
            || self.language != Some(crate::i18n::current_language())
            || self.artwork_outline != artwork_outline
        {
            self.visual_bounds.fill(None);
            self.scale = Some(scale);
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
        simulation: &SimulationView,
        contrast: Option<ArtworkContrast>,
    ) {
        let selected = self.selection.contains(&c.id);
        // Positive list: newly added kinds and all runtime-sized artwork must use the
        // normal renderer until their visual extent is known to be independent of state.
        let static_extent = matches!(
            c.kind,
            Kind::Tunnel
                | Kind::Text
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
        );
        if !static_extent {
            super::component(p, canvas, c, selected, false, Some(simulation), contrast);
            return;
        }
        if let Some(bounds) = self.visual_bounds[index] {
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
            super::component(p, canvas, c, selected, false, Some(simulation), contrast);
            return;
        }
        let painted = p.capture_bounds(|| {
            super::component(p, canvas, c, selected, false, Some(simulation), contrast)
        });
        let body = super::bounds(c);
        let selection = RectF::from_min_max(
            canvas.screen_vec(body.min.to_vec()),
            canvas.screen_vec(body.max.to_vec()),
        )
        .expand(9.0);
        let all = painted.union(selection);
        if all.is_finite() {
            self.visual_bounds[index] = Some(RectF::from_min_max(
                canvas.world(all.min).to_point(),
                canvas.world(all.max).to_point(),
            ));
        }
    }
}
