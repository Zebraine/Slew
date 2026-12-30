//! Normalized miniature line art shared by project browsers.
use super::*;
use crate::bounds::pos;
use slew_core::{Geometry, plugin::api::Shape as PluginShape};

pub const SIZE: Vec2F = Vec2F::new(56., 38.);
pub struct Thumbnail {
    segments: Vec<[PointF; 2]>,
    wire_count: usize,
    pub missing: bool,
}
impl Thumbnail {
    /// Stream strokes into a backend without retaining a second copy of the lines.
    pub fn lines(&self, paint: crate::theme::Palette) -> impl Iterator<Item = DrawOp> + '_ {
        self.segments
            .iter()
            .enumerate()
            .map(move |(i, &points)| DrawOp::Line {
                points,
                stroke: if i < self.wire_count {
                    Stroke::new(1., paint.border_strong)
                } else {
                    Stroke::new(1.5, paint.muted)
                },
            })
    }
    pub fn new(circuit: &Circuit) -> Self {
        let mut preview = Self {
            segments: circuit.wires.iter().map(|w| [pos(w.a), pos(w.b)]).collect(),
            wire_count: circuit.wires.len(),
            missing: false,
        };
        for c in &circuit.components {
            preview.component(c);
        }
        if !preview.segments.is_empty() {
            let bounds = preview
                .segments
                .iter()
                .flatten()
                .fold(RectF::EMPTY, |mut r, &p| {
                    r.extend_with(p);
                    r
                });
            let scale = ((SIZE.x - 8.0) / bounds.width().max(1.0))
                .min((SIZE.y - 8.0) / bounds.height().max(1.0));
            for p in preview.segments.iter_mut().flatten() {
                *p = (SIZE * 0.5 + (*p - bounds.center()) * scale).to_point();
            }
        }
        preview
    }

    fn path(&mut self, points: impl IntoIterator<Item = PointF>, closed: bool) {
        let mut points = points.into_iter();
        let Some(first) = points.next() else {
            return;
        };
        let mut last = first;
        for point in points {
            self.segments.push([last, point]);
            last = point;
        }
        if closed {
            self.segments.push([last, first]);
        }
    }

    fn rectangle(&mut self, r: RectF) {
        self.path(
            [
                r.left_top(),
                r.right_top(),
                r.right_bottom(),
                r.left_bottom(),
            ],
            true,
        );
    }

    fn component(&mut self, c: &Component) {
        let world = |v| local(c, v).to_point();
        match c.kind {
            Kind::Frame | Kind::Text | Kind::Callout => (),
            Kind::Plugin => {
                let Some(plugin) = &c.plugin else {
                    self.missing = true;
                    return;
                };
                let point = |v: [i32; 2]| world(vec2(v[0] as f32, v[1] as f32));
                for shape in &plugin.tool.graphics {
                    match shape {
                        PluginShape::Text { .. } => (),
                        PluginShape::Rect { min, max, .. } => {
                            self.rectangle(RectF::from_points(point(*min), point(*max)))
                        }
                        PluginShape::Line { a, b, .. } => {
                            self.segments.push([point(*a), point(*b)])
                        }
                        PluginShape::Ellipse { min, max, .. } => {
                            self.ellipse(RectF::from_points(point(*min), point(*max)))
                        }
                    }
                }
            }
            Kind::Subcircuit(_) => {
                if let Some(a) = &c.interface.appearance {
                    for shape in &a.shapes {
                        if matches!(shape.geometry, Geometry::Text { .. }) {
                            continue;
                        }
                        let (outline, closed) = artwork::outline(&shape.geometry);
                        self.path(
                            outline.into_iter().map(|v| {
                                world(artwork::rotate(
                                    a.facing.inverse(),
                                    v - artwork::vector(a.anchor),
                                ))
                            }),
                            closed,
                        );
                    }
                } else {
                    self.rectangle(bounds(c));
                }
            }
            Kind::Plexer(_) => self.path(
                c.plexer_body()
                    .into_iter()
                    .map(|p| world(artwork::vector(p))),
                true,
            ),
            Kind::Led | Kind::RgbLed => self.ellipse(bounds(c)),
            Kind::Pin | Kind::Tunnel => {
                let (w, h) = if c.kind == Kind::Pin {
                    (pin_width(c), 15.0)
                } else {
                    (
                        text_width(c) + 22.0,
                        (f32::from(c.font.size) * 0.7 + 5.0).max(16.0),
                    )
                };
                self.path(
                    [
                        vec2(-w, -h),
                        vec2(-8.0, -h),
                        Vec2F::ZERO,
                        vec2(-8.0, h),
                        vec2(-w, h),
                    ]
                    .map(world),
                    true,
                );
            }
            Kind::Gate(g) => {
                let w = c.gate_width() as f32;
                let h = half_height(c);
                let outline = match g {
                    Gate::Buffer | Gate::Not => vec![vec2(-w, -h), vec2(0.0, 0.0), vec2(-w, h)],
                    Gate::And | Gate::Nand => {
                        let mut points = vec![vec2(-w, -h)];
                        points.extend((0..=12).map(|i| {
                            let t = std::f32::consts::PI * (i as f32 / 12.0 - 0.5);
                            vec2((t.cos() - 1.0) * w * 0.5, h * t.sin())
                        }));
                        points.push(vec2(-w, h));
                        points
                    }
                    Gate::Or | Gate::Nor | Gate::Xor | Gate::Xnor => vec![
                        vec2(-w, -h),
                        vec2(-w * 0.40, -h * 0.80),
                        Vec2F::ZERO,
                        vec2(-w * 0.40, h * 0.80),
                        vec2(-w, h),
                        vec2(-w * 0.8, 0.0),
                    ],
                };
                self.path(outline.into_iter().map(world), true);
            }
            Kind::ResetPulse => {
                self.rectangle(bounds(c));
                let y = if c.reset_pulse.active_high { 4. } else { -4. };
                self.path(
                    [
                        vec2(-16., y),
                        vec2(-13., y),
                        vec2(-13., -y),
                        vec2(-8., -y),
                        vec2(-8., y),
                        vec2(-4., y),
                    ]
                    .map(world),
                    false,
                );
            }
            Kind::Breakpoint => {
                let r = bounds(c);
                let inset = 6.;
                self.path(
                    [
                        r.left_top() + vec2(inset, 0.),
                        r.right_top() - vec2(inset, 0.),
                        r.right_top() + vec2(0., inset),
                        r.right_bottom() - vec2(0., inset),
                        r.right_bottom() - vec2(inset, 0.),
                        r.left_bottom() + vec2(inset, 0.),
                        r.left_bottom() - vec2(0., inset),
                        r.left_top() + vec2(0., inset),
                    ],
                    true,
                );
            }
            Kind::LedBar | Kind::HexDisplay => {
                self.rectangle(bounds(c));
                let [min, max] = c.io_body();
                let pitch = if c.kind == Kind::LedBar { 10 } else { 40 };
                for x in (min.x + pitch..max.x).step_by(pitch as usize) {
                    self.path(
                        [min.y, max.y].map(|y| world(vec2(x as f32, y as f32))),
                        false,
                    );
                }
            }
            Kind::Parity(_)
            | Kind::ControlledBuffer
            | Kind::ControlledInverter
            | Kind::PullResistor
            | Kind::Transistor
            | Kind::TransmissionGate
            | Kind::Constant
            | Kind::Power
            | Kind::Ground
            | Kind::Probe
            | Kind::Splitter
            | Kind::BitSlice
            | Kind::ReductionGate
            | Kind::BitExtender
            | Kind::Clock
            | Kind::FlipFlop(_)
            | Kind::Latch(_)
            | Kind::Register
            | Kind::Counter
            | Kind::ShiftRegister
            | Kind::Random
            | Kind::Button
            | Kind::Switch
            | Kind::DipSwitch
            | Kind::Slider
            | Kind::Joystick
            | Kind::Keyboard
            | Kind::Tty
            | Kind::SevenSegment
            | Kind::DotMatrix
            | Kind::Rom
            | Kind::PlaRom
            | Kind::Ram
            | Kind::Arithmetic(_) => self.rectangle(bounds(c)),
        }
    }

    fn ellipse(&mut self, r: RectF) {
        self.path(
            (0..24).map(|i| {
                let angle = std::f32::consts::TAU * i as f32 / 24.0;
                r.center() + r.size() * 0.5 * vec2(angle.cos(), angle.sin())
            }),
            true,
        );
    }
}
