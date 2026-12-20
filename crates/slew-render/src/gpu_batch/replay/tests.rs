use super::*;
use slew_editor::{PointF, Vec2F};

fn rect(x: f32, y: f32, w: f32, h: f32) -> RectF {
    RectF::from_min_size(PointF::new(x, y), Vec2F::new(w, h))
}

#[test]
fn full_scissor_preserves_fractional_root_and_rounds_inner_edges() {
    let view = rect(-10., -20., 40.1, 20.1);
    let apply = |clip| scissor_in_target(clip, view, 1.5, (61, 31), RenderTarget::full(61, 31));
    assert_eq!(apply(view), Some([0, 0, 61, 31]));
    assert_eq!(apply(rect(-9., -18., 5., 3.)), Some([2, 3, 7, 5]));
    assert_eq!(apply(rect(-15., -18., 60., 30.)), Some([0, 3, 61, 28]));
    assert_eq!(apply(rect(0., -10., 0.1, 5.)), None);
    assert_eq!(apply(RectF::EMPTY), None);
}

#[test]
fn embedded_scissor_intersects_frame_slot_host_and_attachment() {
    let view = rect(5., 7., 40., 20.);
    let target = RenderTarget::embedded(
        [10., 12.],
        [46, 30],
        [13, 10, u32::MAX, 16],
        Some([7, 15, 30, 40]),
    );
    let apply = |clip, t| scissor_in_target(clip, view, 1., (40, 20), t);
    assert_eq!(apply(view, target), Some([13, 15, 24, 11]));
    assert_eq!(apply(rect(9., 7., 10., 9.), target), Some([14, 15, 10, 6]));
    assert_eq!(apply(rect(5., 7., 3., 3.), target), None);
    assert_eq!(
        apply(
            view,
            RenderTarget {
                scissor: Some([37, 2, u32::MAX, u32::MAX]),
                ..target
            }
        ),
        Some([37, 12, 9, 14])
    );
    assert_eq!(
        apply(
            view,
            RenderTarget {
                scissor: Some([0, 0, 100, 11]),
                ..target
            }
        ),
        None
    );
    assert_eq!(
        apply(
            view,
            RenderTarget {
                slot: [0, 0, 0, 100],
                ..target
            }
        ),
        None
    );
    assert_eq!(
        apply(
            view,
            RenderTarget {
                origin: [f32::NAN, 0.],
                ..target
            }
        ),
        None
    );
    assert_eq!(
        apply(
            view,
            RenderTarget {
                origin: [-20., -2.],
                ..target
            }
        ),
        Some([13, 15, 7, 3])
    );
    assert_eq!(
        scissor_in_target(view, view, f32::INFINITY, (40, 20), target),
        None
    );
}

#[test]
fn plan_stages_visible_quads_in_order_and_only_merges_adjacent_runs() {
    use DrawBatch::{Clip, Grid, Shapes, Texture};
    let viewport = rect(0., 0., 8., 8.);
    let frame = GpuFrame {
        viewport,
        width: 8,
        height: 8,
        scale: 1.,
        clips: vec![viewport, RectF::EMPTY],
        shapes: vec![],
        grids: vec![],
        textures: vec![],
        draws: vec![
            Texture(2),
            Texture(0),
            Texture(2),
            Grid(0),
            Texture(0),
            Shapes(0..2),
            Texture(1),
            Clip(1),
            Texture(0),
            Grid(1),
            Shapes(2..4),
            Clip(0),
            Texture(1),
            Texture(2),
        ],
    };
    let target = RenderTarget::embedded([2., 1.], [20, 20], [3, 0, 8, 8], None);
    let mut draws = vec![PreparedDraw::Grid(1)];
    let mut quads = vec!['z'];
    let resolved = [(4, 'a'), (7, 'b'), (4, 'c')];
    let stats = plan_frame(&frame, target, &resolved, &mut draws, &mut quads);
    assert_eq!(quads, ['c', 'a', 'c', 'a', 'b', 'b', 'c']);
    let run = |group, instances| PreparedDraw::Textures { group, instances };
    let clip = PreparedDraw::Clip([3, 1, 7, 7]);
    assert_eq!(
        draws,
        [
            clip.clone(),
            run(4, 0..3),
            PreparedDraw::Grid(0),
            run(4, 3..4),
            PreparedDraw::Shapes(0..2),
            run(7, 4..5),
            clip,
            run(7, 5..6),
            run(4, 6..7),
        ]
    );
    assert_eq!(
        stats,
        FrameStats {
            draws: 7,
            shape_draws: 1,
            grid_draws: 1,
            texture_draws: 5,
            texture_quads: 7,
            bind_group_switches: 3
        }
    );
    let hidden = RenderTarget {
        scissor: Some([0, 0, 1, 1]),
        ..target
    };
    assert_eq!(
        plan_frame(&frame, hidden, &resolved, &mut draws, &mut quads),
        FrameStats::default()
    );
    assert!(draws.is_empty() && quads.is_empty());
}
