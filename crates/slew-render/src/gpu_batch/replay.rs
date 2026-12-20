//! Plan an ordered replay without allocating device resources.
use super::{DrawBatch, GpuFrame};
use slew_editor::RectF;
use std::ops::Range;

/// Shared canvas shader. The frame uniform occupies 32 bytes.
pub const CANVAS_WGSL: &str = include_str!("canvas.wgsl");

/// Placement in physical pixels. Rectangles are [x, y, width, height] in
/// target coordinates. The canvas origin need not coincide with the slot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderTarget {
    pub origin: [f32; 2],
    pub size: [u32; 2],
    pub slot: [u32; 4],
    pub scissor: Option<[u32; 4]>,
}

impl RenderTarget {
    pub fn full(width: u32, height: u32) -> Self {
        Self::embedded([0., 0.], [width, height], [0, 0, width, height], None)
    }

    pub fn embedded(
        origin: [f32; 2],
        target_size: [u32; 2],
        slot: [u32; 4],
        scissor: Option<[u32; 4]>,
    ) -> Self {
        Self {
            origin,
            size: target_size,
            slot,
            scissor,
        }
    }
}

/// Convert a scene clip to a nonempty target scissor. Inner clips snap to
/// pixel edges as in CPU replay. The root keeps the exact physical frame size,
/// including a fractional final row or column at non-integral display scales.
pub fn scissor_in_target(
    clip: RectF,
    viewport: RectF,
    scale: f32,
    frame_size: (u32, u32),
    target: RenderTarget,
) -> Option<[u32; 4]> {
    if !clip.is_finite()
        || !viewport.is_finite()
        || clip.width() <= 0.
        || clip.height() <= 0.
        || !scale.is_finite()
        || scale <= 0.
        || !target.origin.iter().all(|v| v.is_finite())
    {
        return None;
    }
    let start = (clip.min - viewport.min) * scale;
    let end = (clip.max - viewport.min) * scale;
    if !start.is_finite() || !end.is_finite() {
        return None;
    }
    let axis = |i: usize, lo: f32, hi: f32, limit: u32| {
        let offset = f64::from(target.origin[i].round());
        let translate = |v: u32| ((offset + f64::from(v)) as u32).min(target.size[i]);
        let edge = |v: f32| (v.round() as u32).min(limit);
        let mut left = translate(edge(lo));
        let mut right = translate(if clip == viewport { limit } else { edge(hi) });
        for rect in [Some(target.slot), target.scissor].into_iter().flatten() {
            left = left.max(rect[i]);
            right = right.min(rect[i].saturating_add(rect[i + 2]));
        }
        (left < right).then(|| (left, right - left))
    };
    let (x, width) = axis(0, start.x, end.x, frame_size.0)?;
    let (y, height) = axis(1, start.y, end.y, frame_size.1)?;
    Some([x, y, width, height])
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextureCacheStats {
    pub atlas_pages: usize,
    /// Occupied slots, including space from evicted bitmaps until the next repack.
    pub atlas_entries: usize,
    pub dedicated_textures: usize,
    pub atlas_bytes: u64,
    pub dedicated_bytes: u64,
    /// Incremented by both explicit clears and automatic repacks.
    pub generation: u64,
    /// Cumulative automatic repacks only.
    pub atlas_resets: u64,
}

/// Commands submitted by one replay of the last prepared frame. Scissor
/// changes and draws under empty scissors are excluded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameStats {
    pub draws: usize,
    pub shape_draws: usize,
    pub grid_draws: usize,
    pub texture_draws: usize,
    pub texture_quads: usize,
    /// Group 1 bindings, including the first binding and subsequent changes.
    pub bind_group_switches: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreparedDraw {
    Clip([u32; 4]),
    Grid(u32),
    Shapes(Range<u32>),
    Textures { group: usize, instances: Range<u32> },
}

/// Resolve texture indices in painter's order, reusing both output buffers.
/// Each entry of `resolved` holds the binding index and backend instance for
/// the corresponding texture in the frame.
pub fn plan_frame<Q: Copy>(
    frame: &GpuFrame,
    target: RenderTarget,
    resolved: &[(usize, Q)],
    draws: &mut Vec<PreparedDraw>,
    staged_quads: &mut Vec<Q>,
) -> FrameStats {
    draws.clear();
    staged_quads.clear();
    let mut stats = FrameStats::default();

    let clip_rect = |clip| {
        scissor_in_target(
            clip,
            frame.viewport,
            frame.scale,
            (frame.width, frame.height),
            target,
        )
    };
    // A hand-built frame may start with geometry. Enforce the host bounds
    // even if the recorder did not emit an explicit root clip.
    let mut visible = true;
    if !matches!(frame.draws.first(), None | Some(DrawBatch::Clip(_)))
        && target != RenderTarget::full(frame.width, frame.height)
    {
        let Some(rect) = clip_rect(frame.viewport) else {
            return stats;
        };
        draws.push(PreparedDraw::Clip(rect));
    }
    let mut bound = None;
    for draw in &frame.draws {
        match draw {
            DrawBatch::Clip(i) => {
                let clip = clip_rect(frame.clips[*i as usize]);
                visible = clip.is_some();
                if let Some(rect) = clip {
                    draws.push(PreparedDraw::Clip(rect));
                }
            }
            _ if !visible => continue,
            DrawBatch::Grid(i) => {
                draws.push(PreparedDraw::Grid(*i));
                stats.grid_draws += 1;
            }
            DrawBatch::Shapes(range) => {
                draws.push(PreparedDraw::Shapes(range.clone()));
                stats.shape_draws += 1;
            }
            DrawBatch::Texture(i) => {
                // Source indices may repeat or arrive out of order. Only
                // adjacent quads using the same binding can share a draw.
                let (group, quad) = resolved[*i as usize];
                let start = staged_quads.len() as u32;
                staged_quads.push(quad);
                if let Some(PreparedDraw::Textures {
                    group: previous,
                    instances,
                }) = draws.last_mut()
                    && *previous == group
                {
                    instances.end += 1;
                    continue;
                }
                draws.push(PreparedDraw::Textures {
                    group,
                    instances: start..start + 1,
                });
                stats.texture_draws += 1;
                if bound != Some(group) {
                    stats.bind_group_switches += 1;
                    bound = Some(group);
                }
            }
        }
    }
    stats.texture_quads = staged_quads.len();
    stats.draws = stats.shape_draws + stats.grid_draws + stats.texture_draws;
    stats
}

#[cfg(test)]
mod tests;
