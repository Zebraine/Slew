//! Static, unit-zoom scene text and ownership for headless inspection.
use super::*;

pub struct StaticText {
    pub kind: &'static str,
    pub op: TextOp,
    pub clip: Option<RectF>,
    pub branch_index: Option<usize>,
}

impl StaticText {
    pub fn port_index(&self) -> Option<usize> {
        self.branch_index.map(|index| index + 1)
    }

    /// Font-independent enclosure for text without a core rectangle.
    /// Keep the deterministic artwork anchor, allowing extra advance for wide scripts.
    pub fn estimated_bounds(&self) -> RectF {
        let op = &self.op;
        let columns = op
            .text
            .lines()
            .map(|line| {
                line.chars()
                    .map(|ch| if ch.is_ascii() { 0.75 } else { 1. })
                    .sum::<f32>()
            })
            .fold(0., f32::max);
        // Splitter captions are one centered line of digits and punctuation.
        // Their ink fits an em. Including paragraph leading would occupy
        // adjacent escape lanes even for a straight horizontal departure.
        let height = if self.branch_index.is_some() {
            op.font.size
        } else {
            1.35 * op.font.size * op.text.split('\n').count() as f32
        };
        let size = Vec2F::new(columns * op.font.size, height);
        let slant = if op.font.italic {
            op.font.size * 0.25
        } else {
            0.
        };
        let extent = size + Vec2F::X * (slant + op.bold_offset);
        // Subtract the anchor offset before translation. In particular the
        // aligned edge must stay exact when the height is fractional.
        let offset = op.align.offset(size);
        let ink = RectF::from_points(
            op.anchor - op.rotation.rotate(offset),
            op.anchor + op.rotation.rotate(extent - offset),
        );
        self.bounds(TextMetrics { size, ink })
    }

    /// Include the visible pill behind a Frame or Callout title. All other labels use
    /// the clipped glyph enclosure, with rotation already applied by the sink.
    pub fn bounds(&self, metrics: TextMetrics) -> RectF {
        let bounds = if matches!(self.kind, "frame_badge" | "callout_badge") {
            frame::badge_bounds(&self.op, metrics, 1.)
        } else {
            metrics.ink
        };
        self.clip.map_or(bounds, |clip| clip.intersect(bounds))
    }
}

pub(super) fn viewport() -> Viewport {
    Viewport {
        camera: crate::Camera {
            zoom: 1.,
            offset: Vec2F::ZERO,
        },
        rect: RectF::from_min_size(PointF::ZERO, Vec2F::ZERO),
    }
}

/// Branch identity is independent of the physical order of rotated ports.
/// Range strings cannot fit a 10-unit vertical escape pitch. Number the
/// spaces between stubs and put the key beyond both the bus and the branches.
pub(super) fn splitter_labels(
    canvas: &Viewport,
    c: &Component,
    color: Rgba8,
    ports: &[Point],
) -> Vec<StaticText> {
    let vertical = matches!(c.facing, Facing::North | Facing::South);
    let right = ports
        .iter()
        .map(|p| c.facing.transform(*p).x)
        .max()
        .unwrap_or(0);
    let mut labels = Vec::with_capacity(ports.len() * if vertical { 2 } else { 1 });
    for (branch, port) in ports[1..].iter().enumerate() {
        let (anchor, align) = match c.facing {
            Facing::North | Facing::South => {
                let row = if c.facing == Facing::North {
                    branch as i32
                } else {
                    branch as i32 + 2 - ports.len() as i32
                };
                // Keep the first rows between the adjacent grid lines used by bus elbows.
                let start = if c.facing == Facing::North { -17 } else { 17 };
                (
                    canvas.screen(c.position + Point::new(right + 10, start + 11 * row)),
                    Align::LeftCenter,
                )
            }
            Facing::East => (
                canvas.screen_vec(local(c, vec2(23., port.y as f32 - 5.))),
                Align::LeftCenter,
            ),
            Facing::West => (
                canvas.screen_vec(local(c, vec2(23., port.y as f32 + 5.))),
                Align::RightCenter,
            ),
        };
        let bits = c.splitter.branch_bits(c.bits, branch as u8);
        let text = bits
            .chunk_by(|a, b| *b == *a + 1)
            .map(|range| {
                if range.len() == 1 {
                    range[0].to_string()
                } else {
                    format!("{}-{}", range[0], range[range.len() - 1])
                }
            })
            .collect::<Vec<_>>()
            .join(",");
        labels.push(StaticText {
            kind: "branch_caption",
            branch_index: Some(branch),
            clip: None,
            op: TextOp::new(
                anchor,
                align,
                format!("{branch}:{}", if text.is_empty() { "—" } else { &text }),
                Font::proportional(8. * canvas.camera.zoom),
                color,
            ),
        });
    }
    if vertical {
        for (branch, port) in ports[1..].iter().enumerate() {
            let x = c.facing.transform(*port).x + 5;
            let y = if c.facing == Facing::North { -15 } else { 15 };
            let size = if branch < 10 { 7. } else { 6. };
            labels.push(StaticText {
                kind: "branch_index",
                branch_index: Some(branch),
                clip: None,
                op: TextOp::new(
                    canvas.screen(c.position + Point::new(x, y)),
                    Align::Center,
                    branch.to_string(),
                    Font::proportional(size * canvas.camera.zoom),
                    color,
                ),
            });
        }
    }
    labels
}

/// Collect the same operations as the editor. The sink is used for artwork
/// anchoring (middle/end) and never receives the component's graphics.
pub fn static_labels(c: &Component, metrics: &dyn CanvasSink) -> Vec<StaticText> {
    let mut labels: Vec<_> = document_labels(c)
        .into_iter()
        .map(|(kind, op)| StaticText {
            kind: if c.kind == Kind::Frame {
                "frame_badge"
            } else if c.kind == Kind::Callout {
                "callout_badge"
            } else {
                kind
            },
            op,
            clip: None,
            branch_index: None,
        })
        .collect();
    let canvas = viewport();
    let [r, g, b] = c.color;
    let color = Rgba8::new(r, g, b, c.color_alpha);
    match c.kind {
        Kind::BitSlice | Kind::ReductionGate | Kind::Breakpoint => {
            primitives::captions(&canvas, c, color, |kind, op| {
                labels.push(StaticText {
                    kind,
                    op,
                    clip: None,
                    branch_index: None,
                })
            });
        }
        Kind::Splitter => {
            labels.extend(splitter_labels(&canvas, c, color, &c.local_ports()));
        }
        Kind::Plugin | Kind::Subcircuit(_) => {
            // Record only the body so document labels cannot be counted twice.
            // Reuse all appearance transforms, clip pushes and static plugin paths.
            let recorder = RecordingCanvasSink::with_metrics(metrics);
            let painter = Painter::new(
                &recorder,
                canvas.rect,
                1.,
                crate::ResolvedTheme::from(&crate::Settings::default()),
            );
            body_graphics(
                &painter,
                &canvas,
                c,
                false,
                ComponentInk {
                    simulation: None,
                    contrast: None,
                    show_live_values: false,
                },
                color,
            );
            let mut clips = Vec::<RectF>::new();
            for op in recorder.into_ops() {
                match op {
                    DrawOp::PushClip(r) => {
                        clips.push(clips.last().map_or(r, |prev| prev.intersect(r)))
                    }
                    DrawOp::PopClip => {
                        clips.pop();
                    }
                    DrawOp::Text(op) if op.color.a != 0 => labels.push(StaticText {
                        kind: if c.kind == Kind::Plugin {
                            "plugin_text"
                        } else {
                            "interface_text"
                        },
                        op,
                        clip: clips.last().copied(),
                        branch_index: None,
                    }),
                    _ => {}
                }
            }
        }
        _ => {}
    }
    labels
}
