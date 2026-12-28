//! Document-space geometry for layout, picking and drawing.
use crate::{Component, HorizontalAlign, Kind, Point, Radix, VerticalAlign};

impl Component {
    /// Inclusive world bounds of the component body and terminals, excluding external labels.
    pub fn grid_bounds(&self) -> (Point, Point) {
        self.bounds_with_ports(&self.local_ports())
    }

    pub(super) fn bounds_with_ports(&self, ports: &[Point]) -> (Point, Point) {
        let [a, b] = self.body_bounds(ports);
        let mut min = Point::new(a.x.min(b.x), a.y.min(b.y));
        let mut max = Point::new(a.x.max(b.x), a.y.max(b.y));
        for port in ports {
            min.x = min.x.min(port.x);
            min.y = min.y.min(port.y);
            max.x = max.x.max(port.x);
            max.y = max.y.max(port.y);
        }
        if self.kind == Kind::Splitter {
            min = min - Point::new(4, 4);
            max = max + Point::new(4, 4);
        }
        // Each facing is a quarter turn, so opposite corners suffice.
        let [a, b] = [min, max].map(|p| self.position + self.facing.transform(p));
        (
            Point::new(a.x.min(b.x), a.y.min(b.y)),
            Point::new(a.x.max(b.x), a.y.max(b.y)),
        )
    }

    fn body_bounds(&self, ports: &[Point]) -> [Point; 2] {
        let rect = |w: i32, h: i32| [Point::new(-w, -h), Point::new(0, h)];
        match self.kind {
            Kind::Plugin => self
                .plugin
                .as_ref()
                .map_or([Point::new(-10, -10), Point::new(10, 10)], |p| {
                    p.tool.bounds.map(|[x, y]| Point::new(x, y))
                }),
            Kind::PullResistor => rect(46, 7),
            Kind::Transistor | Kind::TransmissionGate => rect(40, 21),
            Kind::ControlledBuffer | Kind::ControlledInverter => rect(self.gate_width(), 11),
            k if k.is_io() => self.io_body(),
            Kind::PlaRom => [Point::new(0, -30), Point::new(60, 30)],
            Kind::Rom | Kind::Ram => rect(140, 40),
            Kind::Arithmetic(_) => self.arithmetic_body(),
            Kind::Plexer(_) => {
                let mut min = Point::ZERO;
                let mut max = Point::ZERO;
                for p in self.plexer_body() {
                    min.x = min.x.min(p.x);
                    min.y = min.y.min(p.y);
                    max.x = max.x.max(p.x);
                    max.y = max.y.max(p.y);
                }
                [min, max]
            }
            k if k.is_sequential() => self.sequential_body(),
            Kind::Subcircuit(_) => [self.interface.min, self.interface.max],
            Kind::Parity(_) => rect(self.gate_width(), self.parity_half_height()),
            Kind::Splitter => [Point::ZERO; 2],
            Kind::Power | Kind::Ground => [Point::new(0, -10), Point::new(20, 10)],
            Kind::Text => {
                let (x, y) = self.text_offset();
                [
                    Point::new(x.floor() as i32, y.floor() as i32),
                    Point::new(
                        (x + self.text_width()).ceil() as i32,
                        (y + self.text_height()).ceil() as i32,
                    ),
                ]
            }
            Kind::Gate(_) => rect(self.gate_depth(), self.gate_half_height(ports)),
            Kind::Probe => rect(self.probe_width(), 20),
            Kind::BitExtender => rect(40, 20),
            Kind::Tunnel => rect(
                (self.text_width() + 22.0).ceil() as i32,
                (f32::from(self.font.size) * 0.7 + 5.0).max(16.0).ceil() as i32,
            ),
            _ => rect(self.pin_width(), 16),
        }
    }

    pub fn sequential_body(&self) -> [Point; 2] {
        match self.kind {
            Kind::Clock => [Point::new(-20, -10), Point::new(0, 10)],
            Kind::Register | Kind::Counter | Kind::Random => {
                [Point::new(-30, -20), Point::new(0, 20)]
            }
            Kind::ShiftRegister => [Point::new(0, -20), Point::new(30, 20)],
            _ if self.sequential.new_layout => [Point::new(-50, -10), Point::new(-10, 50)],
            _ => [Point::new(-40, -10), Point::new(0, 30)],
        }
    }

    pub fn pin_width(&self) -> i32 {
        if self.bits <= 1 {
            32
        } else {
            (i32::from(self.bits.clamp(1, 32).div_ceil(4)) * 8 + 22).max(40)
        }
    }
    pub fn gate_half_height(&self, ports: &[Point]) -> i32 {
        (self.gate_width() / 2).max(ports.iter().map(|p| p.y.abs()).max().unwrap_or(0) + 5)
    }
    pub fn probe_width(&self) -> i32 {
        match self.radix {
            Radix::Binary => 136,
            Radix::Octal => 100,
            Radix::Signed | Radix::Unsigned => 108,
            Radix::Hex => 84,
        }
    }
    pub fn text_width(&self) -> f32 {
        // Reserve a stable width for the editor's localized empty tunnel placeholder.
        let text = if self.kind == Kind::Tunnel && self.label.is_empty() {
            "(unnamed)"
        } else {
            &self.label
        };
        (text
            .lines()
            .map(|l| l.chars().count())
            .max()
            .unwrap_or(0)
            .max(1) as f32
            * f32::from(self.font.size)
            * 0.62)
            .max(24.0)
    }
    fn text_height(&self) -> f32 {
        f32::from(self.font.size) * 1.35 * self.label.lines().count().max(1) as f32
    }
    pub fn text_offset(&self) -> (f32, f32) {
        let x = match self.text_horizontal {
            HorizontalAlign::Left => 0.0,
            HorizontalAlign::Center => -self.text_width() / 2.0,
            HorizontalAlign::Right => -self.text_width(),
        };
        let y = match self.text_vertical {
            VerticalAlign::Top => 0.0,
            VerticalAlign::Center => -self.text_height() / 2.0,
            VerticalAlign::Baseline => -f32::from(self.font.size),
            VerticalAlign::Bottom => -self.text_height(),
        };
        (x, y)
    }
}
