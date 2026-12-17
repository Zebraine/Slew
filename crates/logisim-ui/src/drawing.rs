//! Backend glue for the shared circuit scene.
mod cache;
mod sink;
pub(crate) mod thumbnails;
use crate::{canvas::Canvas, simulation::SimulationView};
pub(crate) use cache::CircuitCache;
use egui::Painter;
use logisim_core::{Circuit, Id};
pub(crate) use sink::{EguiCanvasSink, logical_rect};
use std::collections::BTreeSet;

pub(crate) fn circuit(
    p: &Painter,
    canvas: &Canvas,
    circuit: &Circuit,
    selection: &BTreeSet<Id>,
    simulation: &SimulationView,
    cache: &mut CircuitCache,
    display: crate::settings::EditorDisplay,
) {
    cache.prepare(p);
    let sink = EguiCanvasSink::new(p);
    logisim_editor::drawing::circuit(
        &sink.painter(),
        &canvas.viewport(),
        circuit,
        selection,
        simulation,
        &mut cache.geometry,
        display,
    );
}
#[cfg(test)]
pub(crate) fn bounds(c: &logisim_core::Component) -> egui::Rect {
    let b = logisim_editor::bounds::bounds(c);
    egui::Rect::from_min_max(
        crate::canvas::position(b.min),
        crate::canvas::position(b.max),
    )
}
#[cfg(test)]
pub(crate) fn pos(p: logisim_core::Point) -> egui::Pos2 {
    crate::canvas::position(logisim_editor::bounds::pos(p))
}
#[cfg(test)]
mod tests;
