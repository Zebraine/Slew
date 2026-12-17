use logisim_editor::{
    PointF, RectF, Rgba8, Vec2F,
    scene::{DrawOp, Stroke},
};
use logisim_ui_gpui::{GpuiCanvasSink, dialogs::Preview, export};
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
        let sink = GpuiCanvasSink::new(scale);
        let viewport = rect(5., 6., 6., 4.);
        let png = export::png(&sink, viewport, &ops).unwrap();
        let preview = Preview::from_pixmap(export::render(&sink, viewport, &ops).unwrap()).unwrap();
        assert_eq!(preview.png.as_ref(), png);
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
