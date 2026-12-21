//! Repaint the same UI and the same accepted simulation snapshot twice.
//! The independent reference always forces a full scene recording, batch
//! and texture resolution. Feed both atlases the same history: changing a
//! nearest-sampled quad's atlas placement alone can change half-texel ties.
use super::*;
use slew_app::workspace::Action;
use slew_editor::{FileAction, SignalPalette, Vec2F};

impl TestWindow {
    fn live_canvas(&mut self) {
        self.ui
            .set_retained_damage_policy(rune_render_core::damaged::RetainedDamagePolicy::Disabled);
        self.canvas = CanvasPass::default();
        self.reference_pass = Some((
            CanvasPass {
                cold: true,
                ..Default::default()
            },
            Offscreen::new(&self.gpu.device, self.off.width, self.off.height),
        ));
        self.frame(None);
    }

    pub(super) fn render_reference(&mut self, size: (u32, u32)) {
        let (mut pass, mut off) = self.reference_pass.take().unwrap();
        pass.prepared = None;
        if (off.width, off.height) != size {
            off = Offscreen::new(&self.gpu.device, size.0, size.1);
        }
        std::mem::swap(&mut pass, &mut self.canvas);
        std::mem::swap(&mut off, &mut self.off);
        self.render_frame(None, size);
        assert!(self.canvas.plan.is_none());
        std::mem::swap(&mut pass, &mut self.canvas);
        std::mem::swap(&mut off, &mut self.off);
        self.reference_pass = Some((pass, off));
    }
    fn compare_cold(&mut self, case: &str) {
        let fast = self.pixels();
        let (pass, mut off) = self.reference_pass.take().unwrap();
        assert_eq!(self.canvas.slots, pass.slots);
        std::mem::swap(&mut off, &mut self.off);
        let full = self.pixels();
        std::mem::swap(&mut off, &mut self.off);
        self.reference_pass = Some((pass, off));
        if fast != full {
            let mut delta = fast
                .enumerate_pixels()
                .filter(|(x, y, p)| *p != full.get_pixel(*x, *y));
            let (x, y, p) = delta.next().unwrap();
            panic!(
                "{case}: {} differing pixels, first at ({x},{y}): {p:?} vs {:?}",
                delta.count() + 1,
                full.get_pixel(x, y)
            );
        }
    }

    fn compare_ticks(&mut self, case: &str) {
        let before = self.canvas.patches;
        for _ in 0..3 {
            let tick = self.rt.state.m.editor.simulation.view.ticks;
            self.until(|s| s.m.editor.simulation.view.ticks > tick);
            self.compare_cold(case);
        }
        assert!(
            self.canvas.patches > before,
            "{case}: no incremental frames"
        );
    }

    fn invalidate_canvas(&mut self, case: &str, change: impl FnOnce(&mut State)) {
        let before = self.canvas.patches;
        change(&mut self.rt.state);
        self.draw(None, (self.off.width, self.off.height));
        assert_eq!(self.canvas.patches, before, "{case}");
        self.compare_cold(case);
    }
}

#[test]
fn retained_pipeline_ticks() {
    let mut w = TestWindow::open(
        example(0)
            .parent()
            .unwrap()
            .join("../course/pipeline-interrupt.lrs")
            .canonicalize()
            .unwrap(),
    );
    w.live_canvas();
    bench::run(&mut w.rt.state);
    for z in [0.2, 0.5, 1.] {
        w.rt.state.zoom(Zoom::Fit);
        let center = w.rt.state.view.rect.center().to_vec();
        w.rt.state.view.camera.zoom_at(z, center);
        w.frame(None);
        w.compare_ticks(&format!("pipeline {z}"));
    }
    w.close();
}

#[test]
fn retained_counter_and_invalidation() {
    let mut w = TestWindow::new(0);
    w.live_canvas();
    bench::run(&mut w.rt.state);
    w.compare_ticks("counter");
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
    w.compare_ticks("custom signal colors");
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
    w.rt.state.sync(Trigger::Workspace);
    w.rt.set_viewport((1024., 740.), 1.25);
    w.off = Offscreen::new(&w.gpu.device, 1280, 925);
    w.frame(None);
    w.compare_cold("resize");
    w.canvas.gpu.as_mut().unwrap().2.clear_textures();
    w.reference_pass
        .as_mut()
        .unwrap()
        .0
        .gpu
        .as_mut()
        .unwrap()
        .2
        .clear_textures();
    w.compare_ticks("atlas reset");
    w.act(Action::File(FileAction::ExportImage));
    w.frame(None);
    assert_eq!(w.canvas.slots, 3);
    w.compare_cold("preview");
    w.key(Key::Escape, Mods::NONE);
    w.frame(None);
    assert_eq!(w.canvas.slots, 1);
    w.compare_cold("close preview");
    w.compare_ticks("resume");
    w.close();
}

#[test]
fn retained_lumen_displays() {
    let mut w = TestWindow::new(2);
    w.live_canvas();
    bench::run(&mut w.rt.state);
    w.until(|s| s.m.editor.simulation.view.ticks >= 12_000);
    w.compare_ticks("greeter");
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
    w.compare_ticks("keyboard and terminal");
    w.until(|s| display_revision(s) != greeter);
    w.compare_cold("display update");
    w.until(bench::sunset);
    w.compare_ticks("sunset");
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
        w.until(|s| {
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
