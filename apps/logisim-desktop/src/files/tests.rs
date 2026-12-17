mod backup;
mod behavior;
mod image;
mod loading;
mod memory;
mod plugin;
mod recovery;
mod restart;
mod settings;

use super::*;

use gpui::{
    Modifiers, Pixels, Point, TestAppContext, VisualTestContext, WindowHandle, point, prelude::*,
    px, size,
};
use logisim_sim::ProjectSimulator as Simulator;
use logisim_ui::GpuiWorkspace;

struct Harness {
    config_dir: crate::tests::support::Temp,
    preferences: crate::preferences::Preferences,
    ws: Workspace,
    files: Files,
    sim: Simulator,
    window: Option<(TestAppContext, WindowHandle<GpuiWorkspace>)>,
    size: (f32, f32),
}
impl Default for Harness {
    fn default() -> Self {
        let config = crate::tests::support::Temp::new();
        let mut ws = Workspace::default();
        let preferences =
            crate::preferences::Preferences::at(Some(config.path("preferences.json")), &mut ws);
        Self {
            config_dir: config,
            preferences,
            ws,
            files: Default::default(),
            sim: Default::default(),
            window: None,
            size: (1200., 820.),
        }
    }
}
impl Harness {
    // Lend the test's actual model to the window for input, background picker
    // completion and paint. This keeps direct transaction assertions headless.
    fn interact<R>(&mut self, input: impl FnOnce(&mut VisualTestContext) -> R) -> R {
        let (cx, handle) = self.window.get_or_insert_with(|| {
            let mut cx = TestAppContext::single();
            let handle = cx.open_window(size(px(self.size.0), px(self.size.1)), |w, cx| {
                let m = cx.new(|_| Workspace::default());
                GpuiWorkspace::new(m, w, cx)
            });
            (cx, handle)
        });
        self.sim
            .synchronize(self.ws.project(), self.ws.simulation_root());
        self.sim.advance(64);
        self.ws.set_simulation(crate::simulation::present_project(
            self.ws.circuit(),
            &self.sim,
            self.ws.simulation_path(),
        ));
        handle
            .update(cx, |v, w, cx| {
                v.set_document(self.files.present(&self.ws), cx);
                v.model.update(cx, |m, cx| {
                    std::mem::swap(m, &mut self.ws);
                    cx.notify()
                });
                v.set_loading(self.files.loading(), w, cx);
                if self.files.take_replacement() {
                    v.document_replaced(w, cx)
                }
                self.files.capture_canvas(v, cx);
                self.files.present_dialog(v, w, cx);
            })
            .unwrap();
        cx.run_until_parked();
        let mut visual = VisualTestContext::from_window((*handle).into(), cx);
        let result = input(&mut visual);
        cx.run_until_parked();
        handle
            .update(cx, |v, w, cx| {
                let req = v.take_requests(cx);
                v.model.update(cx, |m, cx| {
                    logisim_editor::i18n::with_language(m.language(), || {
                        if req.cancel_load {
                            self.files.cancel_load();
                        }
                        for response in req.responses {
                            self.files
                                .answer(response, m, &mut self.sim, &mut self.preferences)
                        }
                        for action in req.files {
                            self.files.request(action, m, &mut self.sim);
                        }
                    });
                    cx.notify()
                });
                self.files.capture_canvas(v, cx);
                self.files.present_dialog(v, w, cx);
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |v, _, cx| {
                v.model.update(cx, |m, _| std::mem::swap(m, &mut self.ws));
            })
            .unwrap();
        result
    }
    fn frame(&mut self) {
        self.interact(|_| {})
    }
    fn visible(&mut self, label: &'static str) -> bool {
        self.interact(|cx| cx.debug_bounds(label).is_some())
    }
    fn position(&mut self, label: &'static str) -> Point<Pixels> {
        self.interact(|cx| {
            cx.debug_bounds(label)
                .unwrap_or_else(|| panic!("missing {label}"))
                .center()
        })
    }
    fn click(&mut self, label: &'static str) {
        let at = self.position(label);
        self.click_at(at)
    }
    fn click_at(&mut self, at: Point<Pixels>) {
        self.interact(|cx| {
            cx.simulate_mouse_move(at, None, Modifiers::none());
            cx.simulate_click(at, Modifiers::none());
        })
    }
    fn key(&mut self, key: &str) {
        self.interact(|cx| cx.simulate_keystrokes(key))
    }
    fn text(&mut self, text: &str) {
        self.interact(|cx| cx.simulate_input(text))
    }
    fn primary(&mut self, key: &str) {
        let modifier = if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "ctrl"
        };
        self.key(&format!("{modifier}-{key}"));
    }
    fn filename(&mut self, text: &str) {
        self.primary("a");
        self.text(text)
    }
    fn in_window(&mut self, label: &'static str) -> bool {
        let p = self.position(label);
        p.x >= px(0.) && p.y >= px(0.) && p.x < px(self.size.0) && p.y < px(self.size.1)
    }
}

#[test]
fn file_picker_scrolls_independently_of_its_path_and_footer() {
    use logisim_editor::{Density, Language, Settings, i18n::with_language};
    let dir = crate::tests::support::Temp::new();
    for i in 0..40 {
        std::fs::write(dir.path(&format!("circuit-{i:02}.circ")), "").unwrap();
    }
    for language in Language::ALL {
        for density in [Density::Comfortable, Density::Compact] {
            for size in [(720., 480.), (1200., 820.)] {
                let mut h = Harness {
                    size,
                    ..Default::default()
                };
                h.ws.apply_settings(Settings {
                    language,
                    density,
                    ..Default::default()
                });
                h.files.directory.clone_from(&dir.0);
                h.files.picker(Mode::Open);
                let first = h.position("circuit-00.circ");
                let footer = with_language(language, || tr("Cancel"));
                let cancel = h.position(footer);
                let bounds = h.interact(|cx| cx.debug_bounds("dialog").unwrap());
                assert!(
                    bounds.size.width <= px(size.0 * 0.94 + 1.)
                        && bounds.size.height <= px(size.1 * 0.92 + 1.)
                );
                assert!(bounds.contains(&cancel) && cancel.y > first.y);
                for _ in 0..5 {
                    h.interact(|cx| {
                        cx.simulate_mouse_move(first, None, Modifiers::none());
                        cx.simulate_event(gpui::ScrollEvent {
                            position: first,
                            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-550.))),
                            ..Default::default()
                        });
                    });
                }
                assert!(h.position("circuit-39.circ").y < cancel.y);
                assert_eq!(h.position(footer), cancel);
            }
        }
    }
}

#[test]
fn save_picker_filters_by_selected_type_and_rejects_a_conflicting_extension() {
    use logisim_editor::{Language, Settings, i18n::with_language};
    let dir = crate::tests::support::Temp::new();
    std::fs::write(dir.path("shown.LRS"), []).unwrap();
    std::fs::write(dir.path("other.circ"), b"original").unwrap();
    for language in Language::ALL {
        for size in [(720., 480.), (1200., 820.)] {
            let mut h = Harness {
                size,
                ..Default::default()
            };
            h.files.directory.clone_from(&dir.0);
            h.ws.apply_settings(Settings {
                language,
                ..Default::default()
            });
            h.files.request(FileAction::SaveAs, &mut h.ws, &mut h.sim);
            let t = |key| with_language(language, || tr(key));
            for key in [
                t("Logisim-rs Project (*.lrs)"),
                "Untitled.lrs",
                "shown.LRS",
                t("Save"),
                t("Cancel"),
            ] {
                assert!(h.in_window(key), "{key}");
            }
            assert!(!h.visible("other.circ"));
            h.filename("other.circ");
            h.click(t("Save"));
            assert!(h.visible(t("Choose a project file with the indicated extension.")));
            h.click(t("Legacy Logisim (*.circ)"));
            assert!(h.visible(t("For older tools. Saving stops and lists any data the legacy format cannot preserve.")));
            assert!(!h.visible("shown.LRS"));
            h.click(t("Cancel"));
            assert!(h.files.storage.path.is_none() && h.ws.recent().is_empty());
            assert_eq!(std::fs::read(dir.path("other.circ")).unwrap(), b"original");
        }
    }
}
