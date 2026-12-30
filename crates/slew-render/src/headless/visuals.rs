//! World-space text ink from the full-detail, unit-zoom circuit pass.
use crate::SceneSink;
use slew_core::{Circuit, Id};
use slew_editor::{
    RectF,
    bounds::pos,
    scene::{CanvasSink, DrawOp},
};

const SAMPLE_LIMIT: usize = 64;

#[derive(Debug)]
pub struct TextOverlap {
    pub a_text: String,
    pub b_text: String,
    pub bounds: RectF,
}

#[derive(Debug)]
pub struct WireTextCollision {
    pub wire_id: Id,
    pub text: String,
    /// The part of the segment within the text's ink bounds.
    pub segment: RectF,
    pub bounds: RectF,
}

#[derive(Debug, Default)]
pub struct VisualInspection {
    pub text_count: usize,
    pub text_overlap_count: usize,
    pub text_overlaps: Vec<TextOverlap>,
    pub wire_text_collision_count: usize,
    pub wire_text_collisions: Vec<WireTextCollision>,
    pub truncated: bool,
}

pub(super) fn inspect(sink: &SceneSink, circuit: &Circuit) -> VisualInspection {
    let scene = sink.ops.borrow();
    let mut labels = Vec::new();
    let mut clips = Vec::<RectF>::new();
    for op in scene.iter() {
        match op {
            DrawOp::PushClip(rect) => {
                clips.push(clips.last().map_or(*rect, |r| r.intersect(*rect)))
            }
            DrawOp::PopClip => {
                clips.pop();
            }
            DrawOp::Text(text) if text.color.a != 0 => {
                let ink = sink.measure(text).ink;
                let bounds = clips.last().map_or(ink, |r| r.intersect(ink));
                if bounds.width() > 0. && bounds.height() > 0. {
                    labels.push((bounds, text.text.as_str()));
                }
            }
            _ => {}
        }
    }

    // Stable order for equal left edges, including identical strings emitted
    // by different components. Stop scanning once x ranges no longer overlap.
    labels.sort_by(|a, b| a.0.left().total_cmp(&b.0.left()));
    let mut report = VisualInspection {
        text_count: labels.len(),
        ..Default::default()
    };
    for (i, &(a, a_text)) in labels.iter().enumerate() {
        for &(b, b_text) in &labels[i + 1..] {
            if b.left() >= a.right() {
                break;
            }
            let bounds = a.intersect(b);
            if bounds.height() > 0. {
                report.text_overlap_count += 1;
                if report.text_overlaps.len() < SAMPLE_LIMIT {
                    report.text_overlaps.push(TextOverlap {
                        a_text: a_text.into(),
                        b_text: b_text.into(),
                        bounds,
                    });
                }
            }
        }
    }
    for wire in &circuit.wires {
        let line = RectF::from_points(pos(wire.a), pos(wire.b));
        for &(bounds, text) in &labels {
            if bounds.left() > line.right() {
                break;
            }
            if !line.intersects(bounds) {
                continue;
            }
            let segment = line.intersect(bounds);
            if segment.min == segment.max {
                continue;
            }
            report.wire_text_collision_count += 1;
            if report.wire_text_collisions.len() < SAMPLE_LIMIT {
                report.wire_text_collisions.push(WireTextCollision {
                    wire_id: wire.id,
                    text: text.into(),
                    segment,
                    bounds,
                });
            }
        }
    }
    report.truncated =
        report.text_overlap_count > SAMPLE_LIMIT || report.wire_text_collision_count > SAMPLE_LIMIT;
    report
}

/// Exact unit-zoom scene enclosures, including transformed artwork and clips.
/// No viewport, raster tiles, framebuffer or image encoder are needed.
pub struct StaticLabel {
    pub label: slew_editor::drawing::StaticText,
    pub bounds: RectF,
    pub ink: RectF,
}

impl SceneSink {
    pub fn measure_static_labels(
        &self,
        component: &slew_core::Component,
        families: &mut std::collections::BTreeSet<String>,
    ) -> Result<Vec<StaticLabel>, &'static str> {
        let mut result = Vec::new();
        for label in slew_editor::drawing::static_labels(component, self) {
            let metrics = self.measure_with_fonts(&label.op, families)?;
            let bounds = label.bounds(metrics);
            if bounds.width() > 0. && bounds.height() > 0. {
                let ink = label
                    .clip
                    .map_or(metrics.ink, |clip| clip.intersect(metrics.ink));
                result.push(StaticLabel { label, bounds, ink });
            }
        }
        Ok(result)
    }
}
