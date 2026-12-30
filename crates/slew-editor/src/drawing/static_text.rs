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
        let size = Vec2F::new(
            columns * op.font.size,
            1.35 * op.font.size * op.text.split('\n').count() as f32,
        );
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

    /// Include the visible pill behind a Frame title. All other labels use
    /// the clipped glyph enclosure, with rotation already applied by the sink.
    pub fn bounds(&self, metrics: TextMetrics) -> RectF {
        let bounds = if self.kind == "frame_badge" {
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

pub(super) fn branch_caption(
    canvas: &Viewport,
    c: &Component,
    color: Rgba8,
    branch: usize,
    y: i32,
) -> StaticText {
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
    StaticText {
        kind: "branch_caption",
        branch_index: Some(branch),
        clip: None,
        op: TextOp::new(
            canvas.screen_vec(local(c, vec2(23., y as f32))),
            Align::LeftBottom,
            format!("{branch}:{}", if text.is_empty() { "—" } else { &text }),
            Font::proportional(8. * canvas.camera.zoom),
            color,
        ),
    }
}

/// Collect the same operations as the editor. The sink is used for artwork
/// anchoring (middle/end) and never receives the component's graphics.
pub fn static_labels(c: &Component, metrics: &dyn CanvasSink) -> Vec<StaticText> {
    let mut labels: Vec<_> = document_labels(c)
        .into_iter()
        .map(|(kind, op)| StaticText {
            kind: if c.kind == Kind::Frame {
                "frame_badge"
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
        Kind::Splitter => {
            labels.extend(
                c.local_ports()
                    .iter()
                    .skip(1)
                    .enumerate()
                    .map(|(branch, p)| branch_caption(&canvas, c, color, branch, p.y)),
            );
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
