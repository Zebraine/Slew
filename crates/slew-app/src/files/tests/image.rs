use super::*;
use crate::files::image::Service;
use crate::{
    background::support::wait_until,
    dialogs::{
        DialogState, Event, ExportPreview, HostDialog,
        preview::{FrameMode, Op, Side},
    },
};
use slew_core::{Component, Kind, Point};
use slew_editor::{Camera, PointF, RectF, Vec2F, drawing::Viewport};
use slew_render::{
    export::{BackgroundMode, ExportError, StateProjection},
    text::Fonts,
};
use std::{fs, sync::Arc};

fn draft(m: &Workspace, zoom: f32) -> Box<ExportPreview> {
    let mut draft = ExportPreview::capture(
        m,
        Viewport {
            rect: RectF::from_min_size(PointF::ZERO, Vec2F::new(320., 200.)),
            camera: Camera {
                zoom,
                offset: Vec2F::ZERO,
            },
        },
        [640, 400],
        2.,
        1,
    );
    draft.resize_slot(Vec2F::new(240., 120.), 1.);
    Box::new(draft)
}

fn preview(d: &mut DialogState) -> &mut ExportPreview {
    let Some(HostDialog::ExportPreview(v)) = &mut d.host else {
        panic!("lost draft")
    };
    v
}

fn settle(d: &mut DialogState, jobs: &mut Service, fonts: &Fonts) {
    wait_until(|| {
        jobs.update(d, fonts);
        let v = preview(d);
        assert!(v.validate().is_ok(), "{:?}", v.message());
        v.ready()
    });
}

fn encode(
    d: &mut DialogState,
    jobs: &mut Service,
    fonts: &Fonts,
    m: &Workspace,
) -> (HostDialog, Response) {
    settle(d, jobs, fonts);
    let v = preview(d);
    v.apply(Op::ChoosePath, false, m, 1);
    let frozen = v.frame();
    v.edit_size(Side::Width, "4096");
    v.apply(Op::ChoosePath, false, m, 1);
    assert_eq!(v.frame(), frozen);
    assert!(!d.enabled(&Event::Preview(Op::ChoosePath)));
    wait_until(|| jobs.update(d, fonts));
    assert_eq!(d.responses.len(), 1);
    d.responses.pop().unwrap()
}

#[test]
fn png_bytes_follow_one_proof_through_policy_edits_and_atomic_write() {
    let mut h = Harness::default();
    let m = &mut h.ws;
    m.settings.show_grid = false;
    m.settings.show_origin_marker = false;
    let c = &mut m.editor.session.circuit;
    let led = c.add_component(Component::new(Kind::Led, Point::new(70, 40)));
    let mut label = Component::new(Kind::Text, Point::new(200, 100));
    label.font.size = 10;
    label.label = "Small label".into();
    c.add_component(label);
    let wire = c.add_wire(Point::new(20, 80), Point::new(300, 80)).unwrap();
    m.editor.session.selection.insert(wire);
    m.editor.simulation.view.wires.insert(
        wire,
        Arc::new(slew_editor::SignalView {
            text: "1".into(),
            binary: "1".into(),
            tone: slew_editor::SignalTone::High,
        }),
    );
    m.editor.display.show_wire_values = true;
    m.editor.simulation.view.indicators.insert(led, [true; 8]);
    m.editor.simulation.view.ticks = 146;
    let mut d = DialogState::default();
    let fonts = Fonts::default();
    let mut jobs = Service::new(|| {}).unwrap();
    let operations = [
        Op::Background(BackgroundMode::Transparent),
        Op::Detail(true),
        Op::CleanOutput,
        Op::StateMode(StateProjection::Neutral),
    ];
    let mut previous = None;
    for i in 0..=operations.len() {
        let mut v = draft(m, 0.1);
        // Use a large enough proof for the suppressed reference label to
        // leave visible ink in Full detail.
        v.edit_size(Side::Width, "1280");
        for op in &operations[..i] {
            v.apply(*op, false, m, 1);
        }
        h.files.request(FileAction::ExportImage, m, &mut h.sim);
        d.present_host(HostDialog::ExportPreview(v));
        let (host, reply) = encode(&mut d, &mut jobs, &fonts, m);
        let HostDialog::ExportPreview(v) = &host else {
            panic!()
        };
        let proof = v.proof.clone().unwrap();
        h.files
            .answer((host, reply), m, &mut h.sim, &mut h.preferences);
        let Some(Dialog::ImagePicker { preview, .. }) = &h.files.dialog else {
            panic!()
        };
        assert_eq!(preview.tick, 146);
        assert!(Arc::ptr_eq(preview.proof.as_ref().unwrap(), &proof));
        let path = h.config_dir.path(&format!("frame{i}.png"));
        let picker = h.files.dialog.take().unwrap();
        h.files
            .respond_to_image(picker, Response::Pick(path.clone()), &h.preferences, "main");
        let decoded = ::image::open(path).unwrap().into_rgba8();
        assert_eq!(decoded.dimensions(), (1280, 800));
        assert_eq!(decoded[(1279, 799)][3], if i == 0 { 255 } else { 0 });
        for (pixel, raw) in decoded.pixels().zip(proof.pixels().pixels()) {
            let c = raw.demultiply();
            assert_eq!(pixel.0, [c.red(), c.green(), c.blue(), c.alpha()]);
        }
        if let Some(old) = previous.replace(decoded) {
            assert!(
                previous.as_ref().unwrap() != &old,
                "no change after {:?}",
                operations[i - 1]
            );
        }
        assert!(matches!(
            h.files.dialog,
            Some(Dialog::ImageMessage {
                title: "Image exported",
                ..
            })
        ));
        let message = h.files.dialog.take().unwrap();
        h.files
            .respond_to_image(message, Response::Cancel, &h.preferences, "main");
    }
    assert!(m.editor.session.selection.contains(&wire));
    assert!(m.recent().is_empty() && !m.editor.can_undo());
}

#[test]
fn stale_results_cancelled_inspection_and_refresh_never_replace_a_newer_request() {
    let mut m = Workspace::default();
    let mut d = DialogState::default();
    let fonts = Fonts::default();
    let mut jobs = Service::new(|| {}).unwrap();
    d.present_host(HostDialog::ExportPreview(draft(&m, 1.)));
    jobs.update(&mut d, &fonts);
    preview(&mut d).edit_size(Side::Width, "320");
    jobs.update(&mut d, &fonts);
    preview(&mut d).edit_size(Side::Width, "oops");
    assert!(!jobs.update(&mut d, &fonts));
    assert!(!d.enabled(&Event::Preview(Op::ChoosePath)));
    d.present_host(HostDialog::ExportPreview(draft(&m, 1.)));
    settle(&mut d, &mut jobs, &fonts);
    let v = preview(&mut d);
    let proof = v.proof.clone().unwrap();
    let frame = v.frame();
    v.apply(Op::Inspect, false, &m, 1);
    settle(&mut d, &mut jobs, &fonts);
    let v = preview(&mut d);
    assert_eq!(v.display().unwrap().dimensions(), (240, 120));
    let before = v.sample();
    v.apply(Op::Pan(-1, 0), false, &m, 1);
    assert_ne!(before, v.sample());
    v.resize_slot(Vec2F::new(100., 100.), 2.);
    settle(&mut d, &mut jobs, &fonts);
    let v = preview(&mut d);
    assert_eq!(v.frame(), frame);
    assert!(Arc::ptr_eq(&proof, v.proof.as_ref().unwrap()));
    let display = v.display().unwrap();
    let sample = display.sample;
    assert_eq!(
        display.pixels,
        proof
            .crop(sample.crop.unwrap(), sample.size)
            .unwrap()
            .data()
    );
    m.editor.simulation.view.ticks = 7;
    assert_eq!(v.tick, 0);
    v.apply(Op::Refresh, false, &m, 2);
    assert_eq!(v.tick, 7);
    assert!(!v.ready());
    jobs.update(&mut d, &fonts);
    d.respond(Response::Cancel);
    jobs.update(&mut d, &fonts);
    jobs.shutdown();
    assert!(d.host.is_none() && d.responses.len() == 1);
}

#[test]
fn sanitized_filename_and_changed_destination_restore_the_entire_draft() {
    let mut h = Harness::default();
    let mut d = DialogState::default();
    let mut jobs = Service::new(|| {}).unwrap();
    let fonts = Fonts::default();
    let mut v = draft(&h.ws, 1.);
    v.apply(Op::FrameMode(FrameMode::Fit), false, &h.ws, 1);
    v.apply(Op::CleanOutput, false, &h.ws, 1);
    d.present_host(HostDialog::ExportPreview(v));
    let (host, reply) = encode(&mut d, &mut jobs, &fonts, &h.ws);
    let HostDialog::ExportPreview(v) = host else {
        panic!()
    };
    let (frame, policy) = (v.frame(), v.policy);
    assert_eq!(v.mode, FrameMode::Fit);
    let mut answer = |dialog, response| {
        h.files
            .respond_to_image(dialog, response, &h.preferences, " ../a:b? ");
        h.files.dialog.take().unwrap()
    };
    let picker = answer(Dialog::ExportPreview(Some(v)), reply);
    assert!(matches!(&picker,Dialog::ImagePicker{picker,..} if picker.filename==".._a_b_.png"));
    let path = h.config_dir.path("conflict.png");
    fs::write(&path, b"before").unwrap();
    let replace = answer(picker, Response::Pick(path.clone()));
    fs::write(&path, b"externally changed").unwrap();
    let Dialog::ExportPreview(Some(restored)) = answer(replace, Response::Replace) else {
        panic!()
    };
    assert_eq!(restored.frame(), frame);
    assert_eq!(restored.policy, policy);
    assert!(restored.message().unwrap().contains("changed"));
    assert!(restored.ready());
    assert_eq!(fs::read(path).unwrap(), b"externally changed");
    assert!(!h.files.suspends_simulation() && !h.files.present(&h.ws).dirty);
}

#[test]
fn render_and_encode_errors_keep_the_editable_draft_and_allow_retry() {
    let mut m = Workspace::default();
    let mut label = Component::new(Kind::Text, Point::new(160, 100));
    label.font.size = 16;
    label.label = "W".into();
    m.editor.session.circuit.add_component(label);
    let mut v = draft(&m, 1.);
    v.edit_zoom("6400");
    let mut d = DialogState::default();
    let mut jobs = Service::new(|| {}).unwrap();
    let fonts = Fonts::default();
    d.present_host(HostDialog::ExportPreview(v));
    wait_until(|| jobs.update(&mut d, &fonts));
    let v = preview(&mut d);
    assert_eq!(v.failure.as_deref(), Some(&ExportError::LabelBudget));
    assert!(v.message().unwrap().contains("Zoom out"));
    assert!(!d.enabled(&Event::Preview(Op::ChoosePath)));
    assert!(d.responses.is_empty());

    preview(&mut d).edit_zoom("100");
    settle(&mut d, &mut jobs, &fonts);
    let v = preview(&mut d);
    let proof = v.proof.clone().unwrap();
    let frame = v.frame();
    v.apply(Op::ChoosePath, false, &m, 1);
    assert!(v.encoding());
    // The in-memory encoder has no external sink to make fail on demand.
    // Deliver the typed error at the worker completion boundary.
    v.failed(ExportError::Encode("test failure".into()));
    assert!(v.ready());
    assert!(v.message().unwrap().contains("test failure"));
    assert_eq!(v.frame(), frame);
    assert!(Arc::ptr_eq(v.proof.as_ref().unwrap(), &proof));
    assert!(d.responses.is_empty());
    let (_, reply) = encode(&mut d, &mut jobs, &fonts, &m);
    let Response::Captured(encoded) = reply else {
        panic!()
    };
    assert_eq!(encoded.png, proof.png().unwrap());
}
