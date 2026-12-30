//! Common port dispatch and world-coordinate transforms. Family modules own their layouts.
use crate::{
    Component, Extension, Facing, Gate, GateSize, Kind, MemoryInterface, Point, SplitAppearance,
};

/// Electrical direction as seen by the containing circuit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PortRole {
    Input,
    Output,
    Bidirectional,
}

impl PortRole {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Input => "input",
            Self::Output => "output",
            Self::Bidirectional => "bidirectional",
        }
    }

    /// Nearest outward edge in the given coordinate frame. Prefer the facing
    /// axis at corners, then the clockwise edge. Inputs break ties to the rear.
    pub fn nearest_side(self, p: Point, (min, max): (Point, Point), front: Facing) -> Facing {
        let rear = front.next().next();
        let mut order = [front, rear, front.next(), rear.next()];
        if self == Self::Input {
            order.swap(0, 1);
        }
        order
            .into_iter()
            .min_by_key(|side| match side {
                Facing::East => max.x.abs_diff(p.x),
                Facing::West => p.x.abs_diff(min.x),
                Facing::South => max.y.abs_diff(p.y),
                Facing::North => p.y.abs_diff(min.y),
            })
            .expect("four sides")
    }
}

impl Component {
    pub fn port_role(&self, index: usize) -> Option<PortRole> {
        self.local_ports().get(index)?;
        Some(self.terminal_role(index))
    }

    pub(super) fn terminal_role(&self, index: usize) -> PortRole {
        match self.kind {
            Kind::Tunnel | Kind::Splitter => PortRole::Bidirectional,
            Kind::Ram if index == 0 && self.memory.interface != MemoryInterface::Separate => {
                PortRole::Bidirectional
            }
            Kind::PullResistor => PortRole::Output,
            _ if self.drives_port(index) => PortRole::Output,
            _ => PortRole::Input,
        }
    }

    /// Nearest outward edge in world space, using [`PortRole::nearest_side`].
    pub fn port_side(&self, index: usize) -> Option<Facing> {
        let ports = self.local_ports();
        let p = self.position + self.facing.transform(*ports.get(index)?);
        Some(
            self.terminal_role(index)
                .nearest_side(p, self.bounds_with_ports(&ports), self.facing),
        )
    }

    pub fn input_count(&self) -> u8 {
        match self.kind {
            Kind::Gate(g) if g.unary() => 1,
            Kind::Gate(_) => self.gate_options.inputs.clamp(2, Gate::MAX_INPUTS),
            Kind::Parity(_) => self.parity.inputs.clamp(2, 32),
            _ => 0,
        }
    }
    pub fn local_ports(&self) -> Vec<Point> {
        if self.kind == Kind::Plugin {
            return self.plugin.as_ref().map_or_else(Vec::new, |p| {
                p.tool
                    .ports
                    .iter()
                    .map(|p| Point::new(p.at[0], p.at[1]))
                    .collect()
            });
        }

        if self.kind == Kind::PlaRom {
            return vec![Point::new(60, 0), Point::ZERO, Point::new(30, 30)];
        }
        if matches!(self.kind, Kind::Parity(_)) {
            return self.parity_ports();
        }
        if self.kind.is_transistor() {
            return self.transistor_ports();
        }
        if self.kind.is_controlled() {
            return self.controlled_ports();
        }
        if self.kind.is_io() {
            return self.io_ports();
        }
        if self.kind.is_memory() {
            return self.memory_terminals().iter().map(|p| p.offset).collect();
        }
        if matches!(self.kind, Kind::Plexer(_)) {
            return self
                .plexer_terminals()
                .into_iter()
                .map(|p| p.offset)
                .collect();
        }
        if let Some(ports) = self.arithmetic_ports() {
            return ports;
        }
        if let Some(ports) = self.sequential_ports() {
            return ports;
        }
        if matches!(self.kind, Kind::Subcircuit(_)) {
            return self.interface.ports.iter().map(|p| p.offset).collect();
        }
        if self.kind.is_annotation() {
            return vec![];
        }
        if self.kind == Kind::Splitter {
            let mut ports = self.splitter.ports();
            if matches!(self.facing, Facing::West | Facing::North) {
                ports[1..].reverse();
            }
            // Even centered layouts keep their extra branch on the world top/left side.
            // Rotating an asymmetric East layout alone shifts West/South by one grid cell.
            if matches!(
                self.splitter.appearance,
                SplitAppearance::Center | SplitAppearance::Legacy
            ) && self.splitter.fanout.is_multiple_of(2)
                && matches!(self.facing, Facing::West | Facing::South)
            {
                for port in &mut ports[1..] {
                    port.y += 10;
                }
            }
            return ports;
        }
        if matches!(self.kind, Kind::BitSlice | Kind::ReductionGate) {
            return vec![Point::new(-40, 0), Point::ZERO];
        }
        if self.kind == Kind::Breakpoint
            && self.breakpoint.mode == crate::BreakpointMode::AssertEqual
        {
            return vec![Point::new(0, -10), Point::new(0, 10), Point::new(-10, 20)];
        }
        if self.kind == Kind::BitExtender {
            let mut ports = vec![Point::ZERO, Point::new(-40, 0)];
            if self.extension == Extension::Input {
                ports.push(Point::new(-20, -20));
            }
            return ports;
        }
        let count = self.input_count();
        let mut ports = vec![Point::ZERO];
        for i in 0..count {
            let y = self.gate_options.size.input_y(count, i, self.facing);
            ports.push(Point::new(
                -self.gate_depth() - if self.gate_negated(i) { 10 } else { 0 },
                y,
            ));
        }
        ports
    }
    pub fn gate_width(&self) -> i32 {
        match self.kind {
            Kind::Gate(Gate::Buffer) | Kind::ControlledBuffer => 20,
            Kind::Gate(Gate::Not) => {
                if self.gate_options.size == GateSize::Wide {
                    30
                } else {
                    20
                }
            }
            Kind::ControlledInverter => {
                if self.bus.size == GateSize::Wide {
                    30
                } else {
                    20
                }
            }
            Kind::Gate(_) => self.gate_options.size.width(),
            Kind::Parity(_) => self.parity.size.width(),
            _ => 0,
        }
    }
    pub fn gate_depth(&self) -> i32 {
        self.gate_width()
            + match self.kind {
                Kind::Gate(Gate::Nand | Gate::Nor | Gate::Xor) => 10,
                Kind::Gate(Gate::Xnor) => 20,
                _ => 0,
            }
    }
    pub fn ports(&self) -> Vec<Point> {
        self.local_ports()
            .into_iter()
            .map(|p| self.position + self.facing.transform(p))
            .collect()
    }
}
