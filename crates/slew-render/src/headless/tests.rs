use super::*;
use slew_core::{Component, Kind, Point};

#[test]
fn measured_content_includes_labels_and_negative_wire_endpoints() {
    let mut project = Project::default();
    let circuit = &mut project.main_circuit_mut().circuit;
    circuit.add_wire(Point::new(-150, 0), Point::new(0, 0));
    let mut pin = Component::new(Kind::Pin, Point::ZERO);
    pin.label_facing = slew_core::Facing::East;
    pin.label = "a wide input label for the export".into();
    circuit.add_component(pin);
    let image = render_project_png(&project, None, &RenderOptions::default()).unwrap();
    assert!(image.viewport.left() <= -190.);
    assert!(image.viewport.right() > 180.);
    let decoded = image::load_from_memory(&image.png).unwrap().into_rgba8();
    assert_eq!(decoded.dimensions(), (image.width, image.height));
    assert!(decoded.pixels().any(|p| p != decoded.get_pixel(0, 0)));
}

#[test]
fn fixed_pixels_and_logical_crops_survive_fractional_scale() {
    let project = Project::default();
    let mut options = RenderOptions {
        scale: 1.3,
        width: Some(311),
        height: Some(177),
        ..Default::default()
    };
    let image = render_project_png(&project, None, &options).unwrap();
    assert_eq!(
        image::load_from_memory(&image.png)
            .unwrap()
            .into_rgba8()
            .dimensions(),
        (311, 177)
    );
    options.width = None;
    options.height = None;
    options.viewport = Some(RectF::from_min_size(
        PointF::new(-45., 73.),
        Vec2F::new(120., 100.),
    ));
    let image = render_project_png(&project, None, &options).unwrap();
    assert_eq!(Some(image.viewport), options.viewport);
    assert_eq!((image.width, image.height), (156, 130));
}

#[test]
fn invalid_frames_are_rejected_before_allocation() {
    let options = RenderOptions::default();
    for invalid in [
        RenderOptions {
            scale: f32::NAN,
            ..options.clone()
        },
        RenderOptions {
            scale: 8.01,
            ..options.clone()
        },
        RenderOptions {
            zoom: Some(0.),
            ..options.clone()
        },
        RenderOptions {
            padding: -1.,
            ..options.clone()
        },
        RenderOptions {
            viewport: Some(RectF::EMPTY),
            ..options.clone()
        },
        RenderOptions {
            width: Some(0),
            ..options.clone()
        },
        RenderOptions {
            width: Some(8192),
            height: Some(8192),
            ..options.clone()
        },
        RenderOptions {
            circuit: Some(54321),
            ..options
        },
    ] {
        assert!(render_project_png(&Project::default(), None, &invalid).is_err());
    }
}
