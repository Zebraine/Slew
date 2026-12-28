//! Repaint the same UI and the same accepted simulation snapshot twice.
//! The independent reference always forces a full scene recording, batch
//! and texture resolution. Feed both atlases the same history: changing a
//! nearest-sampled quad's atlas placement alone can change half-texel ties.
use super::*;
use slew_app::workspace::Action;
use slew_editor::{FileAction, SignalPalette, SimulationAction, Vec2F};

#[derive(Debug, Default)]
struct Differences {
    count: usize,
    // Inclusive bounds in target pixels.
    bounds: Option<[u32; 4]>,
}

impl Differences {
    fn add(&mut self, x: u32, y: u32) {
        self.count += 1;
        let [l, t, r, b] = self.bounds.unwrap_or([x, y, x, y]);
        self.bounds = Some([l.min(x), t.min(y), r.max(x), b.max(y)]);
    }
}

impl TestWindow {
    fn evidence(&self) -> String {
        let s = &self.rt.state;
        let view = &s.m.editor.simulation.view;
        let footer: Vec<_> = self
            .rt
            .elements()
            .into_iter()
            .filter(|n| n.path.contains("/footer") && (n.key.is_some() || n.text.is_some()))
            .map(|n| (n.path, n.rect, n.text.or(n.label)))
            .collect();
        format!(
            "frame={} context={:?} document={} language={:?} revision={} ticks={} pending={} awaiting={} enabled={} automatic={} model={} viewport={:?} pointer={:?} hover={:?} footer={footer:?}\nprimary={}\nreference={}",
            s.frames,
            s.m.editor.session.context,
            s.m.document_revision(),
            s.m.language(),
            s.revision,
            view.ticks,
            view.pending,
            view.awaiting_snapshot,
            view.enabled,
            view.automatic_ticks,
            s.m.version,
            s.view,
            s.pointer.at,
            s.hover.tooltip,
            self.canvas.evidence(),
            self.reference_pass.as_ref().unwrap().canvas.evidence(),
        )
    }

    fn live_canvas(&mut self) {
        self.ui
            .set_retained_damage_policy(rune_render_core::damaged::RetainedDamagePolicy::Disabled);
        self.canvas = CanvasPass::default();
        self.off = paired_target(&self.gpu.device, self.off.width, self.off.height);
        let (wake, wakes) = std::sync::mpsc::sync_channel(1);
        assert!(
            self.rt
                .state
                .wake
                .set(std::sync::Arc::new(move || {
                    let _ = wake.try_send(());
                }))
                .is_ok()
        );
        self.reference_pass = Some(ReferencePass {
            canvas: CanvasPass {
                cold: true,
                ..Default::default()
            },
            off: paired_target(&self.gpu.device, self.off.width, self.off.height),
            wakes,
        });
        self.frame(None);
    }

    fn compare_cold(&self, case: &str) {
        let fast = self.pixels();
        let reference = self.reference_pass.as_ref().unwrap();
        let pass = &reference.canvas;
        assert_eq!(self.canvas.slots, pass.slots);
        assert_eq!(self.canvas.trace.key, pass.trace.key);
        assert_eq!(self.canvas.trace.target, pass.trace.target);
        let full = self.read_target(&reference.off);
        eprintln!(
            "{case} ticks={} {}",
            self.rt.state.m.editor.simulation.view.ticks,
            self.canvas.evidence()
        );
        self.compare_pixels(case, &fast, &full);
    }

    fn compare_pixels(&self, case: &str, fast: &image::RgbaImage, full: &image::RgbaImage) {
        if fast != full {
            assert_eq!(fast.dimensions(), full.dimensions());
            let [left, top, w, h] = self.canvas.trace.target.unwrap().slot;
            let scale = fast.height() as f32 / self.rt.viewport().1;
            let footer_top = self.rt.presented("footer").unwrap().0[1] * scale;
            let mut canvas = Differences::default();
            let mut footer = Differences::default();
            let mut chrome = Differences::default();
            let mut first = None;
            for (x, y, p) in fast.enumerate_pixels() {
                let q = full.get_pixel(x, y);
                if p != q {
                    first.get_or_insert((x, y, p, q));
                    if (left..left + w).contains(&x) && (top..top + h).contains(&y) {
                        canvas.add(x, y);
                    } else if y >= footer_top.round() as u32 {
                        footer.add(x, y);
                    } else {
                        chrome.add(x, y);
                    }
                }
            }
            panic!(
                "{case}: first={first:?} canvas={canvas:?} footer={footer:?} other_chrome={chrome:?}\n{}",
                self.evidence()
            );
        }
    }

    // Wake on worker publication or the host maintenance deadline. Coalesce
    // intermediate views without presenting them to either canvas. Return the
    // first qualifying pair, with no trailing reuse or further acceptance.
    fn pump(&mut self, case: &str, ready: impl Fn(&State) -> bool) {
        let start = Instant::now();
        while !ready(&self.rt.state) {
            assert!(
                start.elapsed() < Duration::from_secs(90),
                "{case}: timeout {} {}",
                bench::display(&self.rt.state),
                self.evidence()
            );
            let _ = self
                .reference_pass
                .as_ref()
                .unwrap()
                .wakes
                .recv_timeout(slew_app::MAINTENANCE_INTERVAL);
            self.rt.frame(1. / 60.);
            if ready(&self.rt.state) {
                self.draw(None, (self.off.width, self.off.height));
                return;
            }
            self.rt.state.session.frame_opportunity()();
        }
    }

    fn settled(&mut self, case: &str, after: u64, tick: Option<u64>) {
        let s = &self.rt.state;
        let context = s.m.editor.session.context.clone();
        let document = s.m.document_revision();
        let language = s.m.language();
        self.pump(case, |s| {
            let v = &s.m.editor.simulation.view;
            s.revision > after
                && s.revision == s.session.snapshot_revision()
                && s.m.editor.session.context == context
                && s.m.document_revision() == document
                && s.m.language() == language
                && !v.awaiting_snapshot
                && v.enabled
                && !v.automatic_ticks
                && v.can_tick()
                && tick.is_none_or(|expected| v.ticks == expected)
                && v.wires.projection().is_some()
                && v.ports.projection().is_some()
        });
    }

    fn manual_clock(&mut self) {
        let s = &mut self.rt.state;
        let view = &s.m.editor.simulation.view;
        let mut after = 0;
        if view.automatic_ticks || !view.enabled || view.ticks != 0 {
            after = s.revision;
            let sim = &mut s.m.editor.simulation;
            if sim.view.automatic_ticks {
                sim.actions.push(SimulationAction::ToggleTicks);
            }
            if !sim.view.enabled {
                sim.actions.push(SimulationAction::ToggleEnabled);
            }
            sim.actions.push(SimulationAction::Reset);
            s.sync(Trigger::Workspace);
        }
        self.settled("initial manual clock", after, Some(0));
    }

    fn command(&mut self, action: SimulationAction) {
        let s = &mut self.rt.state;
        s.m.editor.simulation.actions.push(action);
        s.sync(Trigger::Workspace);
        // Mutable model access changes the foreground key. Install that
        // keyframe before a poll can deliver the requested edge.
        self.draw(None, (self.off.width, self.off.height));
        assert_eq!(self.canvas.trace.replay, Replay::KeyChanged);
        assert!(self.canvas.trace.changes.contains(&"model"));
        self.compare_cold("command");
    }

    fn accept_tick(&mut self, case: &str) {
        let before = self.canvas.cpu_patches;
        let s = &self.rt.state;
        self.settled(case, s.revision, Some(s.m.editor.simulation.view.ticks + 1));
        self.compare_cold(case);
        assert_eq!(
            self.canvas.trace.changes,
            ["snapshot"],
            "{}",
            self.evidence()
        );
        assert_eq!(
            self.canvas.trace.replay,
            Replay::Patched,
            "{}",
            self.evidence()
        );
        assert_eq!(self.canvas.cpu_patches, before + 1, "{}", self.evidence());
    }

    fn manual_ticks(&mut self, case: &str) {
        for _ in 0..4 {
            self.command(SimulationAction::Tick);
            self.accept_tick(case);
        }
    }

    fn automatic_samples(&mut self, case: &str) {
        for _ in 0..3 {
            let tick = self.rt.state.m.editor.simulation.view.ticks;
            let revision = self.rt.state.revision;
            let patches = self.canvas.cpu_patches;
            self.pump(case, |s| {
                let view = &s.m.editor.simulation.view;
                s.revision >= revision + 2 && view.clock_running() && view.ticks >= tick + 2
            });
            self.compare_cold(case);
            assert!(
                self.canvas.trace.changes.contains(&"snapshot"),
                "{}",
                self.evidence()
            );
            assert_eq!(
                self.canvas.cpu_patches - patches,
                usize::from(self.canvas.trace.replay == Replay::Patched)
            );
            assert_eq!(
                self.rt.state.m.editor.simulation.view.tick_hz,
                slew_editor::TickHz::new(32768).unwrap()
            );
            assert!(
                matches!(
                    self.canvas.trace.replay,
                    Replay::Patched
                        | Replay::InkOrLayoutChanged
                        | Replay::ProjectionChanged
                        | Replay::KeyChanged
                ),
                "{}",
                self.evidence()
            );
        }
    }

    fn invalidate_canvas(&mut self, case: &str, change: impl FnOnce(&mut State)) {
        let before = self.canvas.cpu_patches;
        change(&mut self.rt.state);
        self.draw(None, (self.off.width, self.off.height));
        assert_eq!(self.canvas.cpu_patches, before, "{case}");
        assert_eq!(
            self.canvas.trace.replay,
            Replay::KeyChanged,
            "{}",
            self.evidence()
        );
        self.compare_cold(case);
    }
}

fn pipeline() -> TestWindow {
    let mut w = TestWindow::open(
        example(0)
            .parent()
            .unwrap()
            .join("../course/pipeline-interrupt.lrs")
            .canonicalize()
            .unwrap(),
    );
    w.live_canvas();
    w
}

fn center_pipeline(w: &mut TestWindow, z: f32) {
    w.rt.state.zoom(Zoom::Fit);
    let center = w.rt.state.view.rect.center().to_vec();
    w.rt.state.view.camera.zoom_at(z, center);
    w.frame(None);
}

#[test]
fn retained_pipeline_ticks() {
    let mut w = pipeline();
    w.manual_clock();
    for z in [0.2, 0.5, 1.] {
        center_pipeline(&mut w, z);
        w.manual_ticks(&format!("pipeline {z}"));
    }
    // Reset replaces the projection even though only the snapshot changes
    // between the command-side keyframe and the first settled delivery.
    let revision = w.rt.state.revision;
    w.command(SimulationAction::Reset);
    let before = w.canvas.cpu_patches;
    let rebinds = w.canvas.gpu.as_ref().unwrap().2.rebinds;
    w.settled("reset", revision, Some(0));
    w.compare_cold("reset");
    assert_eq!(w.canvas.trace.changes, ["snapshot"]);
    assert_eq!(
        w.canvas.trace.replay,
        Replay::ProjectionChanged,
        "{}",
        w.evidence()
    );
    assert_eq!(w.canvas.cpu_patches, before);
    assert_eq!(w.canvas.gpu.as_ref().unwrap().2.rebinds, rebinds + 1);
    w.close();
}

#[test]
fn retained_pipeline_skipped_presentations() {
    let mut w = pipeline();
    bench::run(&mut w.rt.state);
    for z in [0.2, 0.5, 1.] {
        center_pipeline(&mut w, z);
        w.automatic_samples(&format!("automatic pipeline {z}"));
    }
    w.close();
}

#[test]
fn retained_live_footer_and_hover_controls() {
    let mut w = TestWindow::new(0);
    w.live_canvas();
    w.canvas.cold = true;
    bench::run(&mut w.rt.state);
    w.pump("live telemetry", |s| {
        let v = &s.m.editor.simulation.view;
        v.clock_running() && v.frames_per_second.is_some() && v.actual_tick_hz > 0.
    });
    assert!(w.rt.presented("rate2").is_some());
    w.compare_cold("cold/cold telemetry");
    let size = (w.off.width, w.off.height);
    let s = &mut w.rt.state;
    let at = s
        .view
        .screen(s.m.editor.session.circuit.components[0].position);
    s.pointer.at = Some(at);
    w.draw(None, size);
    w.compare_cold("cold/cold pointer sample without a UI poll");
    let [x, y] = w.rt.state.slot;
    w.rt.pointer_move(x + at.x, y + at.y);
    w.frame(None);
    assert!(w.rt.state.hover.tooltip.is_some(), "{}", w.evidence());
    assert!(w.rt.presented("tip").is_some(), "{}", w.evidence());
    w.compare_cold("cold/cold hover");
    let same = w.pixels();
    w.draw(None, size);
    w.compare_cold("cold/cold same input");
    w.compare_pixels("same input", &same, &w.pixels());
    w.canvas.cold = false;
    w.canvas.prepared = None;
    w.draw(None, size);
    w.compare_cold("retained/cold hover");
    w.draw(None, size);
    assert_eq!(w.canvas.trace.replay, Replay::Reused);
    w.compare_cold("retained/cold same input");
    w.automatic_samples("live hover");
    w.close();
}

#[test]
fn retained_counter_and_invalidation() {
    let mut w = TestWindow::new(0);
    w.live_canvas();
    w.manual_clock();
    w.manual_ticks("counter");
    w.invalidate_canvas("pan", |s| s.view.camera.pan(Vec2F::new(15., -19.)));
    w.invalidate_canvas("zoom", |s| bench::zoom(s, 1.));
    w.invalidate_canvas("hover", |s| {
        s.pointer.at = Some(
            s.view
                .screen(s.m.editor.session.circuit.components[0].position),
        );
    });
    let (x, y) = w.rt.find("canvas").unwrap();
    w.rt.button_down(x, y, PointerButton::Middle);
    w.rt.pointer_move(x + 17., y - 13.);
    w.frame(None);
    w.compare_cold("pan gesture");
    w.rt.button_up(x + 17., y - 13., PointerButton::Middle);
    w.frame(None);
    w.invalidate_canvas("wire net", |s| {
        let editor = &s.m.editor;
        let wire = editor
            .session
            .circuit
            .wires
            .iter()
            .filter(|w| {
                editor
                    .simulation
                    .view
                    .wires
                    .style(&w.id)
                    .is_some_and(|v| v.1)
            })
            .max_by_key(|w| w.a.x.abs_diff(w.b.x) + w.a.y.abs_diff(w.b.y))
            .unwrap();
        let id = wire.id;
        s.view.camera.zoom = 2.5;
        let midpoint = s.view.screen(wire.a).lerp(s.view.screen(wire.b), 0.5);
        s.view.camera.pan(s.view.rect.center() - midpoint);
        s.m.editor.session.selection.insert(id);
        s.m.editor.display.highlight_net = true;
        s.m.editor.display.show_wire_values = true;
    });
    // The probe can cover the badge. Its text must still be submitted
    // underneath the body in document order.
    let labelled = w.canvas.frame.textures.len();
    w.invalidate_canvas("bus badges", |s| {
        s.m.editor.display.show_wire_values = false
    });
    assert_eq!(labelled, w.canvas.frame.textures.len() + 1);
    w.invalidate_canvas("bus and markers", |s| {
        s.m.editor.display.show_wire_values = true;
        s.m.editor.display.show_connection_markers = false;
    });
    w.invalidate_canvas("language", |s| {
        s.m.settings.language = Language::SimplifiedChinese
    });
    w.invalidate_canvas("theme", |s| {
        s.m.settings.theme = ThemeMode::Dark;
        s.m.settings.signal_palette = SignalPalette::ColorblindSafe;
        s.m.settings.colors_mut().signal_high = Some([210, 120, 39]);
        s.m.editor.display.show_connection_markers = true;
    });
    let revision = w.rt.state.revision;
    w.rt.state.sync(Trigger::Workspace);
    w.settled("language", revision, None);
    w.manual_ticks("custom signal colors");
    w.invalidate_canvas("English", |s| s.m.settings.language = Language::English);
    w.invalidate_canvas("selection", |s| {
        let id = s.m.editor.session.circuit.components[0].id;
        s.m.editor.session.selection = [id].into();
    });
    w.invalidate_canvas("edit", |s| {
        let mut c = s.m.editor.session.circuit.components[0].clone();
        c.label = "Edited".into();
        s.m.editor.update_property(c);
    });
    let revision = w.rt.state.revision;
    w.rt.state.sync(Trigger::Workspace);
    w.settled("edit", revision, None);
    w.rt.set_viewport((1024., 740.), 1.25);
    w.off = paired_target(&w.gpu.device, 1280, 925);
    w.frame(None);
    w.compare_cold("resize");
    w.command(SimulationAction::Tick);
    let rebinds = w.canvas.gpu.as_ref().unwrap().2.rebinds;
    for pass in [
        &mut w.canvas,
        &mut w.reference_pass.as_mut().unwrap().canvas,
    ] {
        pass.gpu.as_mut().unwrap().2.clear_textures();
    }
    w.accept_tick("atlas reset");
    assert_eq!(w.canvas.gpu.as_ref().unwrap().2.rebinds, rebinds + 1);
    w.act(Action::File(FileAction::ExportImage));
    w.frame(None);
    assert_eq!(w.canvas.slots, 3);
    w.compare_cold("preview");
    w.key(Key::Escape, Mods::NONE);
    w.frame(None);
    assert_eq!(w.canvas.slots, 1);
    w.compare_cold("close preview");
    w.manual_ticks("resume");
    w.close();
}

#[test]
fn retained_lumen_displays() {
    let mut w = TestWindow::new(2);
    w.live_canvas();
    bench::run(&mut w.rt.state);
    w.pump("greeter", |s| s.m.editor.simulation.view.ticks >= 12_000);
    w.automatic_samples("greeter");
    let display_revision = |s: &State| {
        s.m.editor
            .simulation
            .view
            .plugin_rasters
            .values()
            .find(|img| img.width == 160)
            .unwrap()
            .revision
    };
    let greeter = display_revision(&w.rt.state);
    bench::demo(&mut w.rt.state);
    w.automatic_samples("keyboard and terminal");
    w.pump("display update", |s| display_revision(s) != greeter);
    w.compare_cold("display update");
    w.pump("sunset", bench::sunset);
    w.automatic_samples("sunset");
    w.close();
}

#[test]
fn retained_small_examples() {
    use slew_editor::SimulationAction::{PluginAction, SetInput};
    for (file, probe, expected) in [
        ("adder.lrs", "Sum", 8),
        ("register-file.lrs", "Read A", 0xdeadbeef_u32),
    ] {
        let mut w = TestWindow::open(example(0).with_file_name(file));
        w.live_canvas();
        let s = &mut w.rt.state;
        let id = |name: &str| {
            s.m.editor
                .session
                .circuit
                .components
                .iter()
                .find(|c| c.label == name)
                .unwrap()
                .id
        };
        let target = id(probe);
        let actions = if file == "adder.lrs" {
            [
                SetInput {
                    id: id("A"),
                    value: 5,
                },
                SetInput {
                    id: id("B"),
                    value: 3,
                },
            ]
        } else {
            [
                SetInput {
                    id: id("Read address A"),
                    value: 1,
                },
                PluginAction {
                    id: id("Register File"),
                    action: "write".into(),
                    argument: "1 DEADBEEF".into(),
                },
            ]
        };
        s.m.editor.simulation.actions.extend(actions);
        s.sync(Trigger::Workspace);
        // Record the command-side state before accepting the worker delivery.
        w.draw(None, (w.off.width, w.off.height));
        w.pump(file, |s| {
            s.m.editor
                .simulation
                .view
                .ports
                .get(&(target, 0))
                .is_some_and(|v| u32::from_str_radix(&v.binary, 2) == Ok(expected))
        });
        w.compare_cold(file);
        w.close();
    }
}
