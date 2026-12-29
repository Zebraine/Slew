use slew_editor::{
    PointF, RectF, Rgba8, Vec2F,
    scene::{DrawOp, Stroke},
};
use slew_render::{SceneSink, cpu as export};
#[test]
fn export_scissors_the_scene_at_the_scaled_viewport_origin_without_resampling() {
    let rect = |x, y, w, h| RectF::from_min_size(PointF::new(x, y), Vec2F::new(w, h));
    let ops = [DrawOp::Rect {
        rect: rect(5., 6., 2., 2.),
        radius: 0.,
        fill: Rgba8::new(255, 0, 0, 128),
        stroke: Stroke::default(),
    }];
    for scale in [1., 1.5, 2.] {
        let sink = SceneSink::new(scale);
        let viewport = rect(5., 6., 6., 4.);
        let png = export::png(&sink, viewport, &ops).unwrap();
        let pixels = image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!(
            pixels.dimensions(),
            ((6. * scale) as u32, (4. * scale) as u32)
        );
        assert_eq!(pixels[(0, 0)].0, [255, 0, 0, 128]);
        assert_eq!(pixels[((2. * scale) as u32, 0)].0, [0; 4]);
        assert!(export::render(&sink, RectF::EMPTY, &ops).is_err());
        assert!(export::render(&sink, rect(0., 0., 8192., 8192.), &ops).is_err());
    }
}

#[test]
fn physical_frame_does_not_round_fractional_logical_size_twice() {
    use slew_editor::{Editor, Settings, appearance::AppearanceEditor};
    use slew_render::export::{BackgroundMode, ExportFrame, ExportScene, OutputSize};
    let editor: Editor = Editor::default();
    let capture = ExportScene::capture(&editor, &AppearanceEditor::default(), Settings::default());
    let size = OutputSize::new(1001, 577).unwrap();
    let frame = ExportFrame::contain([42., -5.], [741., 306.], 0.74, size).unwrap();
    let mut policy = capture.matched(1.25);
    policy.background = BackgroundMode::Transparent;
    policy.show_grid = false;
    policy.show_origin = false;
    let proof = capture.render(frame, policy, Default::default()).unwrap();
    let image = image::load_from_memory(&proof.png().unwrap())
        .unwrap()
        .into_rgba8();
    assert_eq!(image.dimensions(), size.dimensions());
    assert_eq!(image[(1000, 576)].0, [0; 4]);
    assert_eq!(proof.pixels().data(), image.as_raw());
}
