use super::*;
use egui::{Color32, Context, Pos2, pos2, vec2};
use logisim_editor::{
    Font, FontFamily, PointF, Rgba8,
    scene::{RecordingCanvasSink, Rotation},
};

#[test]
fn recorded_clips_intersect_and_restore_the_parent_on_replay() {
    let outer = Rect::from_min_max(pos2(20., 40.), pos2(100., 120.));
    let inner = Rect::from_min_max(pos2(10., 60.), pos2(80., 160.));
    let mut out = Context::default().run_ui(Default::default(), |ui| {
        let sink = EguiCanvasSink::new(ui.painter());
        let recording = RecordingCanvasSink::default();
        let marker = DrawOp::Circle {
            center: PointF::new(50., 80.),
            radius: 2.,
            fill: Rgba8::WHITE,
            stroke: Stroke::default(),
        };
        recording.emit(DrawOp::PushClip(logical_rect(outer)));
        recording.emit(DrawOp::PushClip(logical_rect(inner)));
        recording.emit(marker.clone());
        recording.emit(DrawOp::PopClip);
        recording.emit(marker.clone());
        recording.emit(DrawOp::PopClip);
        recording.emit(marker);
        recording.replay(&sink);
    });
    let clips: Vec<_> = out
        .shapes
        .iter()
        .filter(|s| matches!(s.shape, Shape::Circle(_)))
        .map(|s| s.clip_rect)
        .collect();
    assert_eq!(clips.len(), 3);
    assert_eq!(clips[0], outer.intersect(inner));
    assert_eq!(clips[1], outer);
    assert!(clips[2].contains_rect(inner.union(outer)));
    out.textures_delta.clear();
}

#[test]
fn recorded_rotated_bold_ink_matches_unclipped_backend_shapes() {
    let ctx = Context::default();
    crate::fonts::install_serif(&ctx);
    for rotation in [
        Rotation::Zero,
        Rotation::Clockwise,
        Rotation::Half,
        Rotation::CounterClockwise,
    ] {
        let mut measured = RectF::EMPTY;
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let clip = Rect::from_min_size(Pos2::ZERO, vec2(4., 4.));
            let painter = ui.painter().with_clip_rect(clip);
            let sink = EguiCanvasSink::new(&painter);
            let recording = RecordingCanvasSink::with_metrics(&sink);
            let mut text = TextOp::new(
                PointF::new(200., 120.),
                Align::Center,
                "Serif 文本\nItalic",
                Font {
                    family: FontFamily::Serif,
                    size: 24.,
                    italic: true,
                    bold: true,
                },
                Rgba8::WHITE,
            );
            text.rotation = rotation;
            text.bold_offset = 1.;
            recording.emit(DrawOp::Text(text));
            measured = recording.bounds();
            recording.replay(&sink);
        });
        let mut ink = Rect::NOTHING;
        let mut count = 0;
        for shape in &out.shapes {
            if let Shape::Text(t) = &shape.shape {
                assert_eq!(t.angle, rotation.radians());
                assert_eq!(t.fallback_color, Color32::WHITE);
                assert!(t.galley.job.sections[0].format.italics);
                assert!(!shape.clip_rect.intersects(t.visual_bounding_rect()));
                ink = ink.union(t.visual_bounding_rect());
                count += 1;
            }
        }
        assert_eq!(count, 2);
        assert!(ink.is_positive());
        assert_eq!(logical_rect(ink), measured);
        out.textures_delta.clear();
    }
}
