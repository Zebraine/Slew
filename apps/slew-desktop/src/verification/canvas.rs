use super::*;
use image::RgbaImage;
use slew_app::workspace::Action;
use slew_editor::{
    FileAction, Vec2F,
    scene::{DrawOp, RenderPolicy},
};

#[cfg(target_os = "linux")]
#[test]
fn motion_coalesces_without_losing_drag_release_or_wheel_samples() {
    use slew_editor::{geometry::ZoomEvent, pacing::Cadence};

    let mut w = TestWindow::new(0);
    let (x, y) = w.rt.find("canvas").unwrap();
    let (slot, _) = w.rt.presented("canvas").unwrap();
    let now = Instant::now();
    let motion = w.canvas.motion.clone();
    let s = &mut w.rt.state;
    s.m.presentation_origin = Some(now);
    for (hz, rate, expected) in [
        (240., MaxFrameRate::Vsync, 240.),
        (240., MaxFrameRate::Hz120, 120.),
        (240., MaxFrameRate::Hz60, 60.),
        (60., MaxFrameRate::Hz120, 60.),
    ] {
        s.interval = Some(Duration::from_secs_f64(1. / hz));
        s.m.settings.max_frame_rate = rate;
        motion.presented(s, Some(slot), now);
        let due = motion.deadline(Some((x, y))).unwrap();
        assert_eq!(due, now + Cadence::new(rate, s.interval).period());
        assert!(((due - now).as_secs_f64() * expected - 1.).abs() < 1e-6);
        assert_eq!(motion.deadline(Some((1., 1.))), None);
    }

    let [left, top] = s.slot;
    let mut expected = s.view.camera;
    s.m.settings.max_frame_rate = MaxFrameRate::Hz120;
    let present_drag = |w: &mut TestWindow, at| {
        w.frame(None);
        // A maintenance poll during a slow frame can clear the refresh interval
        // because the offscreen window has no monitor. Simulate 60 Hz at each sample.
        w.rt.state.interval = Some(Duration::from_secs_f64(1. / 60.));
        motion.presented(&w.rt.state, Some(slot), at);
    };
    w.rt.button_down(x, y, PointerButton::Middle);
    present_drag(&mut w, now);
    let mut rendered = 0;
    for n in 1..=40 {
        let point = (x + n as f32, y - n as f32);
        w.rt.pointer_move(point.0, point.1);
        let at = now + Duration::from_millis(n);
        if at >= motion.deadline(Some(point)).unwrap() {
            present_drag(&mut w, at);
            rendered += 1;
        }
    }
    assert_eq!(rendered, 2);
    w.rt.button_up(x + 43., y - 45., PointerButton::Middle);
    w.frame(None);
    expected.pan(Vec2F::new(43., -45.));
    assert_eq!(w.rt.state.view.camera.offset, expected.offset);
    assert!(!w.rt.state.pointer.captured());
    for (dx, dy) in [(0., 40.), (5., -25.), (32., 61.), (-24., 10.)] {
        w.rt.wheel_event(rune::WheelEvent::new(0., dy).at(x + dx, y));
        expected.scroll(
            ZoomEvent::Points(dy),
            Vec2F::new(x + dx - left, y - top),
            false,
        );
    }
    w.frame(None);
    let camera = w.rt.state.view.camera;
    assert!(
        (camera.zoom - expected.zoom).abs() < 1e-5,
        "{camera:?} vs {expected:?}"
    );
    assert!(
        (camera.offset - expected.offset).length() < 0.01,
        "{camera:?} vs {expected:?}"
    );
    w.close();
}

impl TestWindow {
    // A retained list omits the ink replaced by stamps. Record the CPU
    // scene independently so missing stamps still fail pixel parity.
    fn reference(&self, scale: f32, compact: bool) -> slew_render::SceneSink {
        let scene = slew_render::SceneSink::new(scale);
        let s = &self.rt.state;
        let input = s.pointer.sample(s.view.camera, s.view.rect);
        let settings = s.m.display_settings();
        slew_editor::i18n::with_language(settings.language, || {
            if s.art() {
                scene.appearance_with_policy(
                    &s.m.editor,
                    &s.m.appearance,
                    &settings,
                    &input,
                    RenderPolicy::matched(&settings, scale),
                );
            } else {
                let policy = if compact {
                    RenderPolicy::matched(&settings, scale)
                } else {
                    RenderPolicy::full(&settings)
                };
                scene.circuit_into(&scene, &s.m.editor, &settings, s.view, Some(&input), policy);
            }
        });
        scene
    }

    fn damage(&mut self, rects: &[[u32; 4]]) -> Result<rune::render::KeptDraw, &'static str> {
        self.rt.frame(1. / 60.);
        self.ui.arm_for_compositor(true);
        self.ui.arm_damage_culled(
            &self.gpu.device,
            &self.gpu.queue,
            self.rt.instances(),
            rects,
            self.rt.clear_color(),
            (self.off.width, self.off.height),
            OFFSCREEN_FORMAT,
            false,
        );
        self.draw(None, (self.off.width, self.off.height));
        self.ui.damage_drawn()
    }

    // Deliberately underestimate the damage. A changed effect must veto
    // reuse even when Rune only sees a small update in the toolbar.
    fn changed_effect(&mut self) {
        assert!(self.damage(&[[3, 3, 50, 40]]).is_err());
        assert_eq!(self.canvas.slots, 1);
        let changed = self.pixels();
        // Replay the same layout and animation time without polling again.
        self.draw(None, (self.off.width, self.off.height));
        self.compare_pixels("changed effect", &changed, &self.pixels());
    }

    pub(super) fn pixels(&self) -> RgbaImage {
        self.read_target(&self.off)
    }

    pub(super) fn read_target(&self, target: &Offscreen) -> RgbaImage {
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        target.copy(&mut encoder);
        self.ui.submit(&self.gpu.queue, encoder);
        RgbaImage::from_raw(target.width, target.height, target.read(&self.gpu.device)).unwrap()
    }

    fn compare_canvas(&self, name: &str, min_close: f64, max_mean: f64) {
        let picture = self.canvas.picture.as_ref().unwrap();
        let [x, y, width, height] = picture.slot.map(|v| v.round() as u32);
        let scene = self.reference(picture.scale, picture.compact);
        let ops = scene.take();
        let cpu = slew_render::cpu::render(&scene, self.rt.state.view.rect, &ops).unwrap();
        assert_eq!((cpu.width(), cpu.height()), (width, height));
        let gpu = image::imageops::crop_imm(&self.pixels(), x, y, width, height).to_image();
        let mut delta = RgbaImage::new(width, height);
        let mut exact = 0;
        let mut close = 0;
        let mut total = 0_u64;
        let mut max = 0;
        for ((a, b), d) in gpu.pixels().zip(cpu.pixels()).zip(delta.pixels_mut()) {
            let b = b.demultiply();
            let rgba = [b.red(), b.green(), b.blue(), b.alpha()];
            let diff: [u8; 4] = std::array::from_fn(|i| rgba[i].abs_diff(a[i]));
            let worst = *diff.iter().max().unwrap();
            exact += u32::from(worst == 0);
            close += u32::from(worst <= 4);
            max = max.max(worst);
            total += diff[..3].iter().map(|&v| u64::from(v)).sum::<u64>();
            d.0 = diff.map(|v| v.saturating_mul(4));
            d[3] = 255;
        }
        // A small peripheral could disappear without moving the aggregate
        // score much. Its nearest-sampled interior should be pixel exact.
        for op in &ops {
            let slew_editor::scene::DrawOp::Image(image) = op else {
                continue;
            };
            let bounds = slew_editor::RectF::from_points(image.corners[0], image.corners[2])
                .intersect(self.rt.state.view.rect);
            let mut checked = 0;
            for row in (bounds.min.y * picture.scale).ceil() as u32 + 1
                ..((bounds.max.y * picture.scale) as u32).saturating_sub(1)
            {
                for col in (bounds.min.x * picture.scale).ceil() as u32 + 1
                    ..((bounds.max.x * picture.scale) as u32).saturating_sub(1)
                {
                    assert_eq!(
                        delta.get_pixel(col, row).0,
                        [0, 0, 0, 255],
                        "raster {name} {col},{row}"
                    );
                    checked += 1;
                }
            }
            eprintln!(
                "{name} raster {}x{} exact interior pixels={checked}",
                image.image.width, image.image.height
            );
        }
        let n = f64::from(width * height);
        let percent = f64::from(close) * 100. / n;
        let mean = total as f64 / (3. * n);
        eprintln!(
            "parity {name} {width}x{height} zoom={} exact={:.4}% within4={percent:.4}% max={max} mean={mean:.5}",
            self.rt.state.view.camera.zoom,
            f64::from(exact) * 100. / n
        );
        if std::env::var_os("SLEW_NO_TEST_IMAGES").is_none() {
            let dir = "target/parity";
            fs::create_dir_all(dir).unwrap();
            gpu.save(format!("{dir}/{name}-gpu.png")).unwrap();
            cpu.save_png(format!("{dir}/{name}-cpu.png")).unwrap();
            delta.save(format!("{dir}/{name}-diff.png")).unwrap();
        }
        // Live glyph levels and analytic edge coverage differ from exact
        // tiny-skia rasterization, especially on dense subpixel geometry.
        assert!(
            percent >= min_close && mean < max_mean,
            "{name} {percent} {mean}"
        );
    }
}

#[test]
fn dense_canvas_reuses_bodies_and_invalidates_changed_ink() {
    use std::rc::Rc;
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/pipeline-interrupt.lrs")
        .canonicalize()
        .unwrap();
    let mut w = TestWindow::open(path);
    let picture = w.canvas.picture.as_ref().unwrap();
    let full = w.reference(picture.scale, true).take();
    assert!(picture.compact && picture.ops.len() < full.len());
    assert!(!picture.stamps.is_empty());
    let first = picture.stamps.clone();
    w.frame(None);
    let picture = w.canvas.picture.as_ref().unwrap();
    assert!(first == picture.stamps);
    assert!(
        w.canvas
            .frame
            .textures
            .iter()
            .any(|q| Rc::ptr_eq(&q.bitmap, &first[0].texture))
    );

    // Keep each prior handle alive so allocator address reuse cannot mask a miss.
    let mut previous = first[0].texture.clone();
    let mut check = |w: &mut TestWindow| {
        w.frame(None);
        let stamps = &w.canvas.picture.as_ref().unwrap().stamps;
        assert!(!stamps.iter().any(|s| Rc::ptr_eq(&s.texture, &previous)));
        previous = stamps[0].texture.clone();
    };
    w.rt.state.generation += 1;
    check(&mut w);
    w.rt.state.m.settings.theme = ThemeMode::Dark;
    check(&mut w);
    w.rt.state.m.settings.language = Language::SimplifiedChinese;
    check(&mut w);
    let contrast = &mut w.rt.state.m.editor.display.dark_artwork_contrast;
    *contrast = !*contrast;
    check(&mut w);
    w.rt.state.m.editor.session.circuit.components[0].position.x += 10;
    check(&mut w);
    w.rt.set_viewport(SIZE, 1.25);
    w.off = Offscreen::new(
        &w.gpu.device,
        (SIZE.0 * 1.25) as u32,
        (SIZE.1 * 1.25) as u32,
    );
    check(&mut w);
    w.rt.state.m.settings.language = Language::English;
    w.rt.state.m.editor.session.circuit.components[0].position.x -= 10;
    w.close();
}

#[test]
fn export_matches_live_compaction_and_recreates_its_own_gpu_resources() {
    use slew_render::text::RasterMode;
    let mut w = TestWindow::new(1);
    for z in [1., 0.75, 0.74, 0.2] {
        w.rt.state.zoom(Zoom::Set(z));
        w.frame(None);
        assert_eq!(w.canvas.picture.as_ref().unwrap().compact, z < 0.75);
    }
    w.act(Action::File(FileAction::ExportImage));
    w.image_ready();
    assert_eq!(w.canvas.slots, 3);
    assert!(w.canvas.picture.is_none());
    let s = &w.rt.state;
    let v = w.image();
    let frame = v.frame().unwrap();
    let record = |policy| v.scene().record(frame, policy, s.fonts.clone()).unwrap();
    let (scene, ops) = record(RenderPolicy::full(&s.m.display_settings()));
    let (_, matched) = record(v.policy);
    assert_eq!(
        v.policy,
        RenderPolicy::matched(&s.m.display_settings(), s.device_scale).clean()
    );
    assert!(
        matched
            .iter()
            .all(|op| !matches!(op, DrawOp::Text(t) if t.font.size < 3.))
    );
    let mut batcher = GpuBatcher::new();
    for mode in [RasterMode::Exact, RasterMode::Live] {
        let full = batcher
            .record(&scene, frame.viewport().rect, &ops, mode)
            .unwrap();
        let compact = batcher
            .record(&scene, frame.viewport().rect, &matched, mode)
            .unwrap();
        assert!(full.textures.len() > compact.textures.len());
    }
    assert!(w.canvas.preview.is_some());
    w.canvas.release_gpu();
    assert!(w.canvas.preview.is_none());
    w.frame(None);
    assert!(w.canvas.preview.is_some());
    w.key(Key::Escape, Mods::NONE);
    assert!(w.canvas.preview.is_none());
    w.close();
}

#[test]
fn embedded_counter_and_selection() {
    let mut w = TestWindow::new(0);
    w.compare_canvas("counter", 99., 0.2);
    w.click("tool1");
    let s = &w.rt.state;
    let c =
        s.m.editor
            .session
            .circuit
            .components
            .iter()
            .find(|c| c.kind == slew_core::Kind::Counter)
            .unwrap();
    let id = c.id;
    let (a, b) = c.grid_bounds();
    let p = s
        .view
        .screen(slew_core::Point::new((a.x + b.x) / 2, (a.y + b.y) / 2));
    let (x, y) = (s.slot[0] + p.x, s.slot[1] + p.y);
    w.rt.pointer_down(x, y);
    w.rt.pointer_up(x, y);
    w.frame(None);
    assert!(w.rt.state.m.editor.session.selection.contains(&id));
    w.rt.pointer_down(x - 100., y - 90.);
    w.rt.pointer_move(x + 50., y + 40.);
    w.changed_effect();
    assert!(w.rt.state.m.editor.marquee().is_some());
    w.compare_canvas("marquee", 99., 0.2);
    w.rt.pointer_up(x + 50., y + 40.);
    w.changed_effect();
    assert!(w.rt.state.m.editor.session.selection.contains(&id));
    w.compare_canvas("selection", 99., 0.2);
    w.click("tool2");
    let (x, y) = w.rt.find("canvas").unwrap();
    w.rt.pointer_down(x, y);
    w.rt.pointer_move(x + 85., y + 33.);
    w.changed_effect();
    let s = &w.rt.state;
    assert!(
        s.m.editor
            .preview_wire(&s.pointer.sample(s.view.camera, s.view.rect))
            .is_some()
    );
    w.compare_canvas("wire", 99., 0.2);
    w.rt.pointer_up(0., 0.);
    w.key(Key::Escape, Mods::NONE);
    w.close();
}

#[test]
fn embedded_pipeline_and_appearance() {
    let mut w = TestWindow::new(1);
    bench::zoom(&mut w.rt.state, 0.5);
    w.changed_effect();
    w.compare_canvas("pipeline", 97., 1.);
    // Edit the source symbol directly, since the pipeline snapshot is read-only.
    w.close();
    let mut w = TestWindow::open(example(0).with_file_name("library").join("course-core.lrs"));
    let id = w.rt.state.m.project().named("◆ALU").unwrap().id;
    w.act(Action::Open(id, true));
    w.until(|s| s.art() && !s.fit);
    w.compare_canvas("alu", 98., 1.);
    w.act(Action::Draw(slew_editor::appearance::Tool::Polyline));
    let (x, y) = w.rt.find("canvas").unwrap();
    w.rt.pointer_down(x, y);
    w.rt.pointer_up(x, y);
    w.rt.pointer_move(x + 75., y + 45.);
    w.changed_effect();
    w.key(Key::Escape, Mods::NONE);
    w.close();
}

#[test]
fn embedded_lumen_greeter() {
    let mut w = TestWindow::new(2);
    bench::run(&mut w.rt.state);
    w.until(|s| s.m.editor.simulation.view.ticks >= 12_000);
    assert!(
        w.rt.state
            .m
            .editor
            .simulation
            .view
            .plugin_rasters
            .values()
            .any(|r| r.width == 480 && r.pixels.as_chunks::<4>().0.iter().any(|p| p[0] > 128))
    );
    // Center both live peripherals at an integral device pixel scale.
    let s = &mut w.rt.state;
    s.view.camera.zoom = 1.;
    let center = s.view.screen(slew_core::Point::new(2320, 640));
    s.view.camera.pan(s.view.rect.center() - center);
    w.changed_effect();
    let picture = w.canvas.picture.as_ref().unwrap();
    for width in [160, 480] {
        assert!(picture.ops.iter().any(|op| {
            matches!(op, slew_editor::scene::DrawOp::Image(i)
                if i.image.width == width && i.corners[2].x - i.corners[0].x > 32.)
        }));
    }
    w.compare_canvas("greeter", 96., 1.25);
    w.close();
}

#[test]
fn fractional_backing_and_input() {
    use crate::symbols::Symbol;
    let mut w = TestWindow::new(0);
    for scale in [1.25, 1.5, 2.] {
        w.rt.set_viewport(SIZE, scale);
        w.off = Offscreen::new(
            &w.gpu.device,
            (SIZE.0 * scale) as u32,
            (SIZE.1 * scale) as u32,
        );
        w.frame(None);
        w.frame(None);
        let s = &w.rt.state;
        let picture = w.canvas.picture.as_ref().unwrap();
        assert_eq!(picture.scale, scale);
        let (bounds, _) = w.rt.presented("canvas").unwrap();
        for (a, b) in picture.slot.into_iter().zip(bounds) {
            assert!((a - b * scale).abs() < 1.);
        }
        let mut cache = s.symbols.borrow_mut();
        for symbol in [
            Symbol::Builtin(slew_core::Kind::Pin),
            Symbol::Circuit(s.m.active_circuit()),
        ] {
            let image = cache.image(s, symbol, false).unwrap();
            let size = match symbol {
                Symbol::Circuit(_) => slew_editor::drawing::thumbnails::SIZE,
                _ => Vec2F::splat(20.),
            };
            assert_eq!(
                image.size(),
                (
                    (size.x * scale).ceil() as u32,
                    (size.y * scale).ceil() as u32
                )
            );
        }
        drop(cache);
        w.compare_canvas(&format!("counter-{scale}"), 97., 0.4);
        w.click("tool1");
        let s = &w.rt.state;
        let clock =
            s.m.editor
                .session
                .circuit
                .components
                .iter()
                .find(|c| c.kind == slew_core::Kind::Clock)
                .unwrap();
        let id = clock.id;
        let p = s.view.screen(clock.position);
        let device = |v: f32| (v * scale).round() / scale;
        let (x, y) = (device(bounds[0] + p.x - 10.), device(bounds[1] + p.y));
        w.rt.pointer_move(x, y);
        w.rt.pointer_down(x, y);
        w.rt.pointer_up(x, y);
        w.frame(None);
        assert_eq!(Form::target(&w.rt.state.m).unwrap().id, id);
        w.click("menu0");
        let ([x, y, _, h], _) = w.rt.presented("menu0").unwrap();
        let ([px, py, _, _], _) = w.rt.presented("popup").unwrap();
        assert!((px - x).abs() < 12. && (y + h - py).abs() < 12.);
        w.key(Key::Escape, Mods::NONE);
        w.click("catalogueSearch");
        w.key(Key::Text("scale".into()), Mods::NONE);
        w.key(
            Key::Left,
            Mods {
                shift: true,
                ..Mods::NONE
            },
        );
        let s = &mut w.rt.state;
        let field = s.fields.model(s.edit.unwrap()).unwrap();
        assert!(field.focused && field.selected() == "e");
        w.key(Key::Escape, Mods::NONE);
        w.click("tool0");
        w.rt.pointer_move(0., 0.);
    }
    w.close();
}

#[test]
fn full_redraw_reuses_only_the_same_prepared_canvas() {
    let mut w = TestWindow::new(0);
    w.ui.set_retained_damage_policy(rune_render_core::damaged::RetainedDamagePolicy::Disabled);
    w.reset_comparison();
    w.frame(None);
    let before = w.pixels();
    let size = (w.off.width, w.off.height);
    assert_eq!(w.canvas.work, [1; 3]);
    w.draw(None, size);
    assert_eq!(w.canvas.slots, 1);
    assert_eq!(w.canvas.work, [1; 3]);
    w.compare_pixels("reuse", &before, &w.pixels());
    w.frame(None);
    assert_eq!(w.canvas.work, [1; 3]);

    w.rt.update(|s, _| s.switch_bar(0, false));
    w.frame(None);
    assert_eq!(w.canvas.work, [1; 3]);
    w.rt.update(|s, _| {
        s.popup = None;
        s.toggle_performance();
    });
    w.frame(None);
    assert_eq!(w.canvas.work, [1; 3]);
    w.rt.update(|s, _| s.toggle_performance());
    w.rt.set_viewport((960., 600.), 1.5);
    w.frame(None);
    assert_eq!(w.canvas.work, [2; 3]);
    w.rt.set_viewport(SIZE, 1.);
    w.frame(None);
    assert_eq!(w.canvas.work, [3; 3]);

    let changed = |w: &mut TestWindow| {
        let expected = w.canvas.work.map(|n| n + 1);
        w.draw(None, size);
        assert_eq!(w.canvas.work, expected);
        w.draw(None, size);
        assert_eq!(w.canvas.work, expected);
    };
    w.rt.state.view.camera.pan(Vec2F::new(37., 19.));
    changed(&mut w);
    assert!(w.pixels() != before);
    w.rt.state.view.camera.zoom *= 1.25;
    changed(&mut w);
    w.rt.state.pointer.at = Some(slew_editor::PointF::new(41., 80.));
    changed(&mut w);
    w.rt.state.pointer.mods.shift = true;
    changed(&mut w);
    w.rt.state.pointer.space = true;
    changed(&mut w);
    w.rt.state.m.editor.tool = Tool::Select;
    changed(&mut w);
    let id = w.rt.state.m.editor.session.circuit.components[0].id;
    w.rt.state.m.editor.session.selection.insert(id);
    changed(&mut w);
    w.rt.state.m.settings.theme = ThemeMode::Dark;
    changed(&mut w);
    let revision = w.rt.state.revision;
    w.rt.state
        .m
        .editor
        .simulation
        .actions
        .push(slew_editor::SimulationAction::Tick);
    w.rt.state.sync(Trigger::Workspace);
    w.draw(None, size);
    let prior = w.canvas.work;
    w.until(|s| s.revision > revision);
    assert!(w.canvas.work.iter().zip(prior).all(|(&n, old)| n > old));
    w.rt.state.recenter();
    changed(&mut w);
    w.canvas.release_gpu();
    changed(&mut w);

    w.act(Action::File(FileAction::ExportImage));
    w.frame(None);
    assert_eq!(w.canvas.slots, 3);
    assert!(w.canvas.prepared.is_some());
    // The preview owns a second atlas. Framing gestures need no additional
    // workbench recording, batching or uploads behind the modal.
    let prior = w.canvas.work;
    w.click("in");
    assert_eq!(w.canvas.work, prior);
    assert!(w.canvas.preview.is_some());
    let frame = w.image().frame();
    w.canvas.release_gpu();
    assert!(w.canvas.preview.is_none());
    w.frame(None);
    w.image_ready();
    assert!(w.canvas.preview.is_some());
    assert_eq!(w.image().frame(), frame);
    w.key(Key::Escape, Mods::NONE);
    w.frame(None);
    assert!(w.canvas.preview.is_none());
    assert_eq!(w.canvas.slots, 1);
    assert!(w.canvas.prepared.is_some());
    w.close();
}

#[test]
fn compositor_damage_tracks_effects() {
    let mut w = TestWindow::new(0);
    // Start with an already loaded project, as on a warm native launch.
    w.reset_comparison();
    w.frame(None);
    let stats = w.canvas.gpu.as_ref().unwrap().2.cache_stats();
    assert_eq!(stats.generation, w.rt.state.generation);
    let chrome = &[[3, 3, 50, 40]];
    let before = w.pixels();
    for _ in 0..3 {
        let _ = w.damage(chrome);
    }
    assert_eq!(w.damage(chrome), Ok(rune::render::KeptDraw::Partial));
    assert_eq!(w.canvas.slots, 0);
    w.compare_pixels("chrome damage", &before, &w.pixels());
    let canvas = &[[379, 116, 170, 150], [660, 340, 80, 110]];
    assert_eq!(w.damage(canvas), Ok(rune::render::KeptDraw::Partial));
    assert_eq!(w.canvas.slots, 1);
    w.compare_pixels("canvas damage", &before, &w.pixels());
    w.rt.state.view.camera.pan(Vec2F::new(37., 19.));
    assert!(w.damage(chrome).is_err());
    let moved = w.pixels();
    assert!(moved != before);
    w.frame(None);
    w.compare_pixels("pan damage", &moved, &w.pixels());
    // A tick can change only the simulator's snapshot without touching
    // document generation, layout or the effect slot itself.
    let revision = w.rt.state.revision;
    w.rt.state
        .m
        .editor
        .simulation
        .actions
        .push(slew_editor::SimulationAction::Tick);
    w.rt.state.sync(Trigger::Workspace);
    let start = Instant::now();
    while w.rt.state.revision == revision {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(5));
        let result = w.damage(chrome);
        if w.rt.state.revision != revision {
            assert!(result.is_err());
            assert_eq!(w.canvas.slots, 1);
        }
    }
    let tick = w.pixels();
    w.frame(None);
    w.compare_pixels("tick damage", &tick, &w.pixels());
    assert!(tick != moved);
    let (x, y) = w.rt.find("columnSplitter").unwrap();
    w.rt.pointer_move(x, y);
    w.rt.pointer_down(x, y);
    w.rt.pointer_move(x - 45., y);
    w.changed_effect();
    w.rt.pointer_up(x - 45., y);
    w.frame(None);
    w.act(Action::File(FileAction::ExportImage));
    w.image_ready();
    assert_eq!(w.canvas.slots, 3);
    assert!(w.damage(chrome).is_err());
    assert_eq!(w.canvas.slots, 3);
    let preview = w.pixels();
    w.draw(None, (w.off.width, w.off.height));
    w.compare_pixels("preview damage", &preview, &w.pixels());
    w.rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::NONE,
    });
    w.changed_effect();
    assert!(w.rt.state.panels.host.is_none());
    w.close();
}

#[test]
fn frame_underlay_matches_clean_png_after_retained_canvas_edits() {
    use slew_core::{Component, Kind, Point};
    use slew_render::export::{ExportFrame, ExportScene, OutputSize};
    let mut w = TestWindow::with_state(State::new(None, None));
    w.frame(None);
    let s = &mut w.rt.state;
    s.view.camera = slew_editor::Camera {
        offset: Vec2F::ZERO,
        zoom: 1.,
    };
    s.m.settings.show_grid = false;
    let e = &mut s.m.editor;
    e.set_tool(Tool::Select);
    let c = &mut e.session.circuit;
    c.add_component(Component::new(Kind::Pin, Point::new(190, 160)));
    c.add_wire(Point::new(50, 200), Point::new(360, 200));
    let mut frame = Component::new(Kind::Frame, Point::new(100, 100));
    frame.label = "Addresses".into();
    let id = c.add_component(frame);
    e.sync_project();
    w.rt.invalidate();
    w.frame(None);
    let mut fills = Vec::new();
    for (alpha, x, width, color, label) in [
        (41, 100, 200, [23, 88, 203], "Addresses"),
        (0, 100, 200, [23, 88, 203], "Addresses"),
        (255, 110, 230, [254, 192, 67], "Changed"),
    ] {
        let e = &mut w.rt.state.m.editor;
        let mut f = e.session.circuit.component(id).unwrap().clone();
        f.frame.fill_alpha = alpha;
        f.position.x = x;
        f.frame.width = width;
        f.color = color;
        f.label = label.into();
        e.update_property(f);
        e.commit_properties();
        w.rt.invalidate();
        w.frame(None);
        w.frame(None);
        w.compare_canvas("frame", 99., 0.3);
        assert!(!w.canvas.picture.as_ref().unwrap().stamps.is_empty());
        let s = &w.rt.state;
        let [left, top, width, height] = w
            .canvas
            .picture
            .as_ref()
            .unwrap()
            .slot
            .map(|v| v.round() as u32);
        let gpu = w.pixels();
        let scene = ExportScene::capture(&s.m.editor, &s.m.appearance, s.m.display_settings());
        let output = OutputSize::new(width, height).unwrap();
        let capture = ExportFrame::capture(s.view, output).unwrap();
        let proof = scene
            .render(capture, scene.matched(1.).clean(), s.fonts.clone())
            .unwrap();
        let png = image::load_from_memory(&proof.png().unwrap())
            .unwrap()
            .into_rgba8();
        let pixel = |x, y| gpu.get_pixel(left + x, top + y).0;
        for (x, y) in [(210, 135), (190, 160), (x as u32, 170), (x as u32 + 2, 90)] {
            let a = pixel(x, y);
            let b = png.get_pixel(x, y).0;
            assert!(
                a.iter().zip(b).all(|(u, v)| u.abs_diff(v) <= 5),
                "{alpha} at {x},{y}: {a:?} vs {b:?}"
            );
        }
        assert_ne!(pixel(220, 200), pixel(220, 190));
        assert_ne!(pixel(190, 160), pixel(210, 135));
        let x = x as u32;
        let title = (x + 2..x + 42).flat_map(|i| (85..95).map(move |j| (i, j)));
        assert!(title.clone().any(|(i, j)| pixel(i, j)[..3] == color));
        assert!(title.clone().any(|(i, j)| {
            let ink = pixel(i, j);
            if alpha == 255 {
                ink[0] < 80
            } else {
                ink[0] > 190
            }
        }));
        fills.push(pixel(210, 135));
    }
    assert_ne!(fills[0], fills[1]);
    assert_eq!(&fills[2][..3], &[254, 192, 67]);
    w.close();
}
