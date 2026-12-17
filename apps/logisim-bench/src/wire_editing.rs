//! Native desktop fixture for the open and closed feedback measurements.
use crate::Result;
use logisim_core::{Circuit, Component, Gate, Kind, Point, Project};
use std::io::Write;

pub fn write(mut args: impl Iterator<Item = String>) -> Result<()> {
    let closed = match args.next().as_deref() {
        None => false,
        Some("--closed") if args.next().is_none() => true,
        _ => return Err("Usage: logisim-bench wire-editing [--closed] > fixture.lrs".into()),
    };
    std::io::stdout().write_all(&fixture(closed)?)?;
    Ok(())
}

pub fn fixture(closed: bool) -> Result<Vec<u8>> {
    let mut circuit = Circuit::default();
    let mut segment = |x, y, x2, y2| {
        circuit
            .add_wire(Point::new(x, y), Point::new(x2, y2))
            .unwrap();
    };
    segment(180, 140, 140, 140);
    segment(140, 140, 140, 40);
    segment(140, 40, 190, 40);
    segment(220, 150, 300, 150);
    segment(80, 160, 180, 160);
    segment(90, 270, 150, 270);
    let (mut x, mut y) = (300, 150);
    for _ in 0..11 {
        segment(x, y, x + 10, y);
        segment(x + 10, y, x + 10, y - 10);
        x += 10;
        y -= 10;
    }
    segment(x, y, 300, 40);
    if closed {
        segment(190, 40, 300, 40);
    }
    for i in 0..4000 {
        let x = 600 + i % 32 * 50;
        let y = 800 + i / 32 * 40;
        segment(x, y, x + 20, y);
    }
    // Clamping the NOR with the clock forces a known output before oscillation.
    circuit.add_component(Component::new(Kind::Gate(Gate::Nor), Point::new(220, 150)));
    circuit.add_component(Component::new(Kind::Clock, Point::new(80, 160)));
    circuit.agent_ids.circuit = Some(1);
    circuit.agent_ids.items = circuit
        .ids()
        .into_iter()
        .map(|id| (id, id.into()))
        .collect();
    Ok(logisim_file::serialize_native(&Project::single(
        "Wire editing",
        circuit,
    ))?)
}
