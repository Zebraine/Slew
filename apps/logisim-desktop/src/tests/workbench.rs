//! Exercise actual GPUI hitboxes, layer occlusion and keyboard dispatch.
use gpui::{
    AppContext, Bounds, Modifiers, Pixels, Point, TestAppContext, VisualTestContext, WindowHandle,
    point, px, size,
};
use logisim_preferences::host::LayoutTab;
use logisim_ui::{CanvasModel, GpuiWorkspace};
use std::time::Duration;

struct Workbench {
    ui: VisualTestContext,
    window: WindowHandle<GpuiWorkspace>,
}
impl Workbench {
    fn new() -> Self {
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(1200.), px(820.)), |w, cx| {
            let model = cx.new(|_| CanvasModel::default());
            GpuiWorkspace::new(model, w, cx)
        });
        cx.run_until_parked();
        Self {
            ui: VisualTestContext::from_window(window.into(), &cx),
            window,
        }
    }
    fn bounds(&mut self, label: &'static str) -> Bounds<Pixels> {
        self.ui
            .debug_bounds(label)
            .unwrap_or_else(|| panic!("missing {label}"))
    }
    fn click_at(&mut self, pos: Point<Pixels>) {
        self.ui.simulate_mouse_move(pos, None, Modifiers::none());
        self.ui.simulate_click(pos, Modifiers::none());
    }
    fn click(&mut self, label: &'static str) {
        let at = self.bounds(label).center();
        self.click_at(at)
    }
    fn hover(&mut self, label: &'static str) {
        let at = self.bounds(label).center();
        self.ui.simulate_mouse_move(at, None, Modifiers::none())
    }
    fn wait(&mut self, ms: u64) {
        self.ui.executor().advance_clock(Duration::from_millis(ms));
        self.ui.run_until_parked()
    }
    fn search_settings(&mut self, term: &str) {
        self.ui.simulate_keystrokes(&format!("{}-f", primary()));
        self.ui.simulate_input(term);
    }
    fn space(&mut self) {
        // GPUI activates focused buttons on release. simulate_keystrokes only sends down.
        self.ui.simulate_keystrokes("space");
        self.ui.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("space").unwrap(),
        });
    }
    fn tab(&mut self) -> LayoutTab {
        self.window
            .update(&mut self.ui, |v, _, _| v.layout().tab)
            .unwrap()
    }
}
#[test]
fn bar_hitboxes_scrub_dwell_and_preserve_parent_when_returning() {
    let mut h = Workbench::new();
    let file = h.bounds("File");
    h.click_at(point(file.left() + px(1.), file.center().y));
    let frame = h.bounds("menu-0");
    h.click("File");
    assert!(h.ui.debug_bounds("menu-0").is_none());
    h.click_at(point(file.right() - px(1.), file.center().y));
    assert_eq!(frame, h.bounds("menu-0"));
    h.hover("Edit");
    assert!(h.ui.debug_bounds("Undo").is_some());
    h.hover("Simulate");
    h.hover("Tick frequency");
    h.wait(100);
    assert!(h.ui.debug_bounds("menu-1").is_none());
    h.wait(70);
    let parent = h.bounds("menu-0");
    assert_eq!(parent.right(), h.bounds("menu-1").left());
    h.ui.simulate_keystrokes("left");
    assert!(h.ui.debug_bounds("menu-1").is_none());
    h.ui.simulate_keystrokes("right");
    assert_eq!(parent.right(), h.bounds("menu-1").left());
    h.ui.simulate_keystrokes("escape");
    assert_eq!(parent, h.bounds("menu-0"));
    h.click("Grid");
    assert!(h.ui.debug_bounds("menu-0").is_none());
    let grid = |h: &mut Workbench| {
        h.window
            .update(&mut h.ui, |v, _, cx| v.settings(cx).show_grid)
            .unwrap()
    };
    assert!(grid(&mut h));
    h.click("Grid");
    assert!(!grid(&mut h));
}
#[test]
fn field_popup_gets_escape_before_settings_and_keeps_the_current_value() {
    let mut h = Workbench::new();
    h.click("File");
    h.click("Settings");
    h.click("Appearance");
    h.search_settings("interface scale");
    h.click("100%");
    assert!(h.ui.debug_bounds("150%").is_some());
    h.ui.simulate_keystrokes("end escape");
    assert!(h.ui.debug_bounds("menu-0").is_none());
    assert!(h.ui.debug_bounds("dialog").is_some());
    h.click("100%");
    h.ui.simulate_keystrokes("home enter");
    let scale = h
        .window
        .update(&mut h.ui, |v, _, cx| v.settings(cx).ui_scale.percent())
        .unwrap();
    assert_eq!(scale, 80);
    h.ui.simulate_keystrokes("escape");
    h.bounds("Color scheme");
    h.ui.simulate_keystrokes("escape");
    assert!(h.ui.debug_bounds("dialog").is_none());
}
#[test]
fn segment_arrows_retain_keyboard_focus_and_checkbox_space_toggles_grid() {
    let mut h = Workbench::new();
    h.ui.simulate_keystrokes("tab right");
    assert_eq!(h.tab(), LayoutTab::Components);
    h.ui.simulate_keystrokes("left");
    assert_eq!(h.tab(), LayoutTab::Circuits);
    h.ui.simulate_keystrokes("shift-tab");
    h.space();
    let grid = h
        .window
        .update(&mut h.ui, |v, _, cx| v.settings(cx).show_grid)
        .unwrap();
    assert!(!grid)
}

#[test]
fn frame_rate_arrows_keep_focus_and_do_not_queue_simulation_commands() {
    use logisim_editor::MaxFrameRate::*;
    let mut h = Workbench::new();
    h.ui.simulate_keystrokes("f10");
    h.click("Settings");
    h.click("Appearance");
    let state = |h: &mut Workbench| {
        h.window
            .update(&mut h.ui, |v, _, cx| {
                let m = v.model.read(cx);
                assert!(m.editor.simulation.actions.is_empty());
                (
                    m.settings.max_frame_rate,
                    m.settings.tick_hz,
                    m.editor.session.revision(),
                )
            })
            .unwrap()
    };
    let (initial, tick, revision) = state(&mut h);
    assert_eq!(initial, Hz120);
    h.search_settings("max frame rate");
    h.ui.simulate_keystrokes("tab left");
    assert_eq!(state(&mut h), (Hz60, tick, revision));
    h.ui.simulate_keystrokes("right right");
    assert_eq!(state(&mut h), (Vsync, tick, revision));
}

#[test]
fn settings_switch_keeps_space_activation_when_reset_button_appears() {
    let mut h = Workbench::new();
    h.ui.simulate_keystrokes("f10");
    h.click("Settings");
    h.click("Appearance");
    h.search_settings("dark artwork outlines");
    h.ui.simulate_keystrokes("tab");
    let outlines = |h: &mut Workbench| {
        h.window
            .update(&mut h.ui, |v, _, cx| v.settings(cx).dark_artwork_contrast)
            .unwrap()
    };
    let initial = outlines(&mut h);
    h.space();
    assert_ne!(outlines(&mut h), initial);
    h.space();
    assert_eq!(outlines(&mut h), initial);
}

#[test]
fn a_closed_flyout_or_blurred_draft_cannot_keep_notifying() {
    let mut h = Workbench::new();
    let entity = h.window.root(&mut h.ui).unwrap();
    let updates = super::notifications(&h.ui, &entity);
    h.click("Simulate");
    h.hover("Tick frequency");
    h.ui.simulate_keystrokes("escape");
    h.wait(30);
    updates.set(0);
    h.wait(200);
    assert_eq!(updates.get(), 0);
    assert!(h.ui.debug_bounds("menu-1").is_none());
    h.window
        .update(&mut h.ui, |_, w, _| w.activate_window())
        .unwrap();
    h.ui.run_until_parked();
    h.click("Search");
    updates.set(0);
    h.wait(810);
    assert!(updates.get() > 0, "active caret should have blinked");
    h.ui.deactivate_window();
    updates.set(0);
    h.wait(2300);
    assert_eq!(updates.get(), 0);
}

#[test]
fn reduce_motion_shows_flyouts_immediately_and_keeps_a_solid_caret() {
    let mut h = Workbench::new();
    h.window
        .update(&mut h.ui, |v, w, cx| {
            w.activate_window();
            let mut settings = v.settings(cx);
            settings.reduce_motion = true;
            v.set_settings(settings, cx);
        })
        .unwrap();
    h.ui.run_until_parked();
    h.click("Simulate");
    h.hover("Tick frequency");
    h.bounds("menu-1");
    h.ui.simulate_keystrokes("escape escape");
    h.click("Search");
    let entity = h.window.root(&mut h.ui).unwrap();
    let updates = super::notifications(&h.ui, &entity);
    h.wait(2300);
    assert_eq!(updates.get(), 0);
}

#[test]
fn toolbar_zoom_and_status_fit_when_resizing_across_the_wrap_points() {
    let mut h = Workbench::new();
    for width in [420., 580., 676., 850., 1096., 1280.] {
        h.ui.simulate_resize(size(px(width), px(720.)));
        h.ui.run_until_parked();
        let zoom = h.bounds("toolbar-zoom");
        let status = h.bounds("toolbar-status");
        assert!(
            zoom.size.width >= px(112.) && zoom.right() <= px(width),
            "{width} {zoom:?}"
        );
        assert!(
            status.right() <= px(width) && status.size.width > px(20.),
            "{width} {status:?}"
        );
        assert!(!zoom.intersects(&status));
    }
}

#[test]
fn numeric_draft_survives_invalid_commit_and_can_be_undone_locally() {
    let mut h = Workbench::new();
    h.click("12");
    h.ui.simulate_keystrokes("up shift-up");
    h.bounds("23");
    h.ui.simulate_keystrokes("end");
    h.ui.simulate_input("x");
    h.ui.simulate_keystrokes("enter");
    h.bounds("23x");
    let primary = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    h.ui.simulate_keystrokes(&format!("{primary}-z"));
    h.bounds("23");
    h.ui.simulate_keystrokes(&format!("{primary}-shift-z"));
    h.bounds("23x");
    h.ui.simulate_keystrokes("escape");
    h.bounds("12");
}

use logisim_core::{Component, Kind, Point as GridPoint};
use logisim_editor::shortcuts::Command;

fn primary() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    }
}
impl Workbench {
    fn with_editor<T>(&mut self, f: impl FnOnce(&mut logisim_editor::Editor) -> T) -> T {
        let result = self
            .window
            .update(&mut self.ui, |v, _, cx| {
                v.model.update(cx, |m, cx| {
                    let value = f(&mut m.editor);
                    m.editor.sync_after_frame();
                    cx.notify();
                    value
                })
            })
            .unwrap();
        self.ui.run_until_parked();
        result
    }
    fn select(&mut self, component: Component) {
        self.with_editor(|e| {
            let id = e.session.circuit.add_component(component);
            e.session.selection = std::collections::BTreeSet::from([id]);
            e.sync_project()
        });
    }
    fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        self.ui
            .simulate_mouse_down(from, gpui::MouseButton::Left, Modifiers::none());
        self.ui
            .simulate_mouse_move(to, Some(gpui::MouseButton::Left), Modifiers::none());
        self.ui
            .simulate_mouse_up(to, gpui::MouseButton::Left, Modifiers::none());
    }
    fn settings(&mut self) -> logisim_editor::Settings {
        self.window
            .update(&mut self.ui, |v, _, cx| v.settings(cx))
            .unwrap()
    }
}
#[test]
fn resize_drags_do_not_destroy_high_words_or_edge_cells() {
    for kind in [Kind::Rom, Kind::Ram, Kind::PlaRom, Kind::Splitter] {
        let mut h = Workbench::new();
        h.ui.simulate_resize(size(px(1200.), px(1450.)));
        let mut c = Component::new(kind, GridPoint::ZERO);
        let labels: &[&str] = match kind {
            Kind::Rom | Kind::Ram => {
                c.memory.address_bits = 24;
                c.bits = 32;
                c.memory.contents.set(0xffffff, 0xdeadbeef);
                &["field-Address bits", "field-Data bits"]
            }
            Kind::Splitter => {
                c.bits = 32;
                c.splitter.distribute(32, false);
                c.splitter.mapping[31] = None;
                &["field-Data bits"]
            }
            _ => {
                c.pla.resize(32, 32, 32);
                c.pla.set_input(31, 31, logisim_core::PlaInput::Inverted);
                c.pla.set_output(31, 31, true);
                &["field-Input bits", "field-AND terms", "field-Output bits"]
            }
        };
        h.select(c);
        let before = h.with_editor(|e| e.session.circuit.clone());
        for label in labels {
            let field = h.bounds(label);
            let start = point(
                field.left() + field.size.width * 0.45,
                field.bottom() - px(7.),
            );
            let end = point(field.right() + px(4.), start.y);
            h.ui.simulate_mouse_down(start, gpui::MouseButton::Left, Modifiers::none());
            h.ui.simulate_mouse_move(
                point(field.left(), start.y),
                Some(gpui::MouseButton::Left),
                Modifiers::none(),
            );
            assert_eq!(h.with_editor(|e| e.session.circuit.clone()), before);
            h.ui.simulate_mouse_move(end, Some(gpui::MouseButton::Left), Modifiers::none());
            h.ui.simulate_mouse_up(end, gpui::MouseButton::Left, Modifiers::none());
            assert_eq!(h.with_editor(|e| e.session.circuit.clone()), before);
            assert!(!h.with_editor(|e| e.can_undo()));
            h.drag(start, point(field.left(), start.y));
            assert_ne!(
                h.with_editor(|e| e.session.circuit.clone()),
                before,
                "{kind:?} {label}"
            );
            h.with_editor(|e| e.undo());
            assert_eq!(h.with_editor(|e| e.session.circuit.clone()), before);
            assert!(!h.with_editor(|e| e.can_undo()));
        }
    }
}

#[test]
fn shortcuts_filter_jump_cancel_and_swap() {
    let mut h = Workbench::new();
    h.click("File");
    h.click("Settings");
    h.ui.simulate_keystrokes("down down");
    h.bounds("mismatch");
    h.ui.simulate_keystrokes(&format!("{}-f", primary()));
    h.ui.simulate_input("file.save");
    h.click("record-file.save");
    h.ui.simulate_keystrokes(&format!("{}-n", primary()));
    h.click("Jump to conflict");
    h.bounds("record-file.new");
    h.click("record-file.save");
    h.ui.simulate_keystrokes("escape");
    h.bounds("dialog");
    h.click("record-file.save");
    h.ui.simulate_keystrokes(&format!("{}-n", primary()));
    h.click("Swap");
    let keys = h.settings().shortcuts;
    assert_eq!(keys.get(Command::New), Command::Save.default_chord());
    assert_eq!(keys.get(Command::Save), Command::New.default_chord());
}
#[test]
fn inspector_tab_bit_strip_and_color_popover_use_a_single_commit() {
    let mut h = Workbench::new();
    h.ui.simulate_resize(size(px(1200.), px(2120.)));
    let mut c = Component::new(Kind::Parity(logisim_core::Parity::Odd), GridPoint::ZERO);
    c.parity.inputs = 32;
    c.color = [18, 18, 18];
    h.select(c);
    h.click("bit-31");
    assert_eq!(
        h.with_editor(|e| e.session.circuit.components[0].parity.negated),
        1 << 31
    );
    h.click("121212");
    h.ui.simulate_keystrokes(&format!("{}-a", primary()));
    h.ui.simulate_input("#12ABzz");
    h.ui.simulate_keystrokes("enter");
    h.bounds("Enter 6 hex digits");
    h.ui.simulate_keystrokes(&format!("{}-a", primary()));
    h.ui.simulate_input("#12AB34");
    h.ui.simulate_keystrokes("tab");
    assert_eq!(
        h.with_editor(|e| e.session.circuit.components[0].color),
        [18, 171, 52]
    );
    h.ui.simulate_keystrokes("shift-tab");
    h.ui.simulate_input("123456");
    h.bounds("123456");
    h.ui.simulate_keystrokes("escape");
    let swatch = h.bounds("swatch");
    h.click("swatch");
    assert!(h.bounds("color-popover").left() >= swatch.right() - px(1.));
    h.click("channel-0");
    h.ui.simulate_keystrokes("escape");
    assert_eq!(
        h.with_editor(|e| e.session.circuit.components[0].color),
        [18, 171, 52]
    );
    h.click("swatch");
    h.click("channel-1");
    h.click("Apply");
    assert_ne!(
        h.with_editor(|e| e.session.circuit.components[0].color),
        [18, 171, 52]
    );
    h.with_editor(|e| e.undo());
    assert_eq!(
        h.with_editor(|e| e.session.circuit.components[0].color),
        [18, 171, 52]
    );
}
#[test]
fn rename_and_remove_cancel_keep_parent_and_camera() {
    let mut h = Workbench::new();
    h.select(Component::new(Kind::Pin, GridPoint::ZERO));
    let target = h.with_editor(|e| e.session.project.add("Child".into()).unwrap());
    let state = |h: &mut Workbench| {
        h.window
            .update(&mut h.ui, |v, _, cx| {
                let e = &v.model.read(cx).editor;
                (
                    e.session.context.clone(),
                    e.tool,
                    e.session.selection.clone(),
                    v.viewport(cx).camera.zoom,
                    v.viewport(cx).camera.offset,
                )
            })
            .unwrap()
    };
    let before = state(&mut h);
    h.click("Child");
    h.ui.simulate_keystrokes("f2");
    h.bounds("rename-row");
    h.ui.simulate_input("Other");
    h.ui.simulate_keystrokes("escape");
    assert_eq!(state(&mut h), before);
    h.click("Child");
    h.ui.simulate_keystrokes("delete");
    h.bounds("Remove circuit");
    h.ui.simulate_keystrokes("enter");
    assert_eq!(state(&mut h), before);
    h.click("Child");
    h.ui.simulate_keystrokes("f2");
    h.ui.simulate_input("Renamed");
    h.ui.simulate_keystrokes("enter");
    assert_eq!(
        h.with_editor(|e| e.session.project.circuit(target).unwrap().name.clone()),
        "Renamed"
    );
    assert_eq!(state(&mut h), before);
}
#[test]
fn catalogue_drag_and_splitter_double_click() {
    let mut h = Workbench::new();
    for label in ["sidebar-split", "sidebar-width"] {
        let at = h.bounds(label).center();
        h.drag(at, at + point(px(30.), px(30.)));
        let at = h.bounds(label).center();
        h.ui.simulate_event(gpui::MouseDownEvent {
            position: at,
            button: gpui::MouseButton::Left,
            modifiers: Default::default(),
            click_count: 2,
            first_mouse: false,
        });
        h.ui.simulate_mouse_up(at, gpui::MouseButton::Left, Modifiers::none());
        assert_eq!(
            h.window.update(&mut h.ui, |v, _, _| v.layout()).unwrap(),
            logisim_preferences::host::WorkspaceLayout::default()
        )
    }
    h.click("Components");
    h.click("Search");
    h.ui.simulate_input("odd parity");
    h.ui.simulate_keystrokes("down enter");
    assert!(
        h.with_editor(|e| matches!(e.tool, logisim_editor::editor::Tool::Place(Kind::Parity(_))))
    );
    h.ui.simulate_keystrokes("escape");
    let start = h.bounds("Odd Parity").center();
    h.drag(start, point(px(644.), px(329.)));
    let c = h.with_editor(|e| e.session.circuit.components[0].clone());
    assert!(matches!(c.kind, Kind::Parity(_)));
    assert_eq!(c.position.x % 10, 0);
    assert_eq!(c.position.y % 10, 0);
    h.with_editor(|e| e.undo());
    assert!(h.with_editor(|e| e.session.circuit.components.is_empty()))
}

#[test]
fn simulation_settings_keep_live_controls_without_runtime_selectors() {
    use logisim_editor::SimulationAction;
    let mut h = Workbench::new();
    h.with_editor(|e| e.simulation.view.enabled = true);
    h.click("File");
    h.click("Settings");
    h.click("Simulation");
    for label in [
        "Tick frequency",
        "Presets",
        "Live",
        "Ready",
        "Automatic ticks",
        "No clock in this circuit",
    ] {
        h.bounds(label);
    }
    for label in [
        "Wasm plugin engine",
        "Restart now",
        "Simulation mode",
        "Stable state",
        "Event propagation",
    ] {
        assert!(h.ui.debug_bounds(label).is_none());
    }
    h.click("Automatic ticks");
    h.with_editor(|e| {
        assert!(e.simulation.actions.is_empty());
        e.simulation.view.has_clocks = true;
    });
    assert!(h.ui.debug_bounds("No clock in this circuit").is_none());
    h.click("Automatic ticks");
    h.with_editor(|e| assert_eq!(e.simulation.actions, [SimulationAction::ToggleTicks]));
    for term in [
        "plugins.wasm_engine",
        "simulation.mode",
        "Simulation mode",
        "Event propagation",
        "仿真模式",
    ] {
        h.ui.simulate_keystrokes(&format!("{}-f", primary()));
        h.ui.simulate_input(term);
        h.bounds("0 results");
        h.ui.simulate_keystrokes("escape");
    }
    h.ui.simulate_keystrokes(&format!("{}-f", primary()));
    h.ui.simulate_input("自动时钟");
    h.bounds("Live");
    h.bounds("Tick frequency");
}

#[test]
fn advanced_settings_show_the_copyable_path_directly_below_configuration() {
    let mut h = Workbench::new();
    h.window
        .update(&mut h.ui, |v, _, cx| {
            v.model.update(cx, |m, cx| {
                m.host.config_path = Some("/config/preferences.json".into());
                cx.notify();
            });
        })
        .unwrap();
    h.click("File");
    h.click("Settings");
    h.click("Advanced");
    let heading = h.bounds("Configuration");
    let copy = h.bounds("Copy path");
    // Plain text children have no GPUI selector. Check there is no intervening version row.
    assert!(copy.top() - heading.bottom() < heading.size.height);
    assert!(h.ui.debug_bounds("Configuration version 17").is_none());
    for label in [
        "/config/preferences.json",
        "Export settings…",
        "Import settings…",
        "Reset all",
    ] {
        h.bounds(label);
    }
    h.click("Copy path");
    h.bounds("Copied");
}

#[test]
fn paused_step_shortcut_dispatches_one_event_step() {
    let mut h = Workbench::new();
    h.with_editor(|e| {
        e.simulation.view.enabled = false;
        e.simulation.view.pending = 2;
    });
    h.ui.simulate_keystrokes(&format!("{}-i", primary()));
    h.with_editor(|e| {
        assert_eq!(
            e.simulation.actions,
            [logisim_editor::SimulationAction::Step]
        )
    });
}

#[test]
fn compact_settings_category_search_and_layout_reset() {
    let mut h = Workbench::new();
    h.ui.simulate_resize(size(px(620.), px(584.)));
    h.ui.run_until_parked();
    h.click("File");
    h.click("Settings");
    h.click("settings-category");
    h.click("Appearance");
    h.bounds("mismatch");
    h.ui.simulate_keystrokes(&format!("{}-f", primary()));
    let term = logisim_editor::Language::SimplifiedChinese.translate("Plugin fallback directory");
    h.ui.simulate_input(term);
    h.bounds("Plugin fallback directory");
    h.ui.simulate_keystrokes("escape");
    h.bounds("mismatch");
    h.ui.simulate_keystrokes("escape");
    let get = |h: &mut Workbench| h.window.update(&mut h.ui, |v, _, _| v.layout()).unwrap();
    let mut custom = get(&mut h);
    custom.sidebar_width = 355.;
    custom.split = 0.64;
    h.window
        .update(&mut h.ui, |v, _, cx| v.set_layout(custom, cx))
        .unwrap();
    h.click("File");
    h.click("Settings");
    h.ui.simulate_keystrokes(&format!("{}-f", primary()));
    h.ui.simulate_input("reset workspace layout");
    h.click("Reset workspace layout");
    assert_ne!(get(&mut h), custom);
    h.click("Undo layout reset");
    assert_eq!(get(&mut h), custom);
}

impl Workbench {
    fn data_dialog(&mut self, kind: Kind) -> logisim_core::Id {
        let id = self.with_editor(|e| {
            let mut c = Component::new(kind, GridPoint::ZERO);
            c.memory.address_bits = 8;
            c.bits = 8;
            let id = e.session.circuit.add_component(c);
            e.sync_project();
            id
        });
        self.open_dialog(if kind == Kind::PlaRom {
            logisim_ui::Dialog::Pla { placing: false, id }
        } else {
            logisim_ui::Dialog::Memory { placing: false, id }
        });
        id
    }
    fn open_dialog(&mut self, d: logisim_ui::Dialog) {
        self.window
            .update(&mut self.ui, |v, w, cx| v.open_dialog(d, w, cx))
            .unwrap();
        self.ui.run_until_parked()
    }
    fn replace_text(&mut self, text: &str) {
        self.ui.simulate_keystrokes(&format!("{}-a", primary()));
        self.ui.simulate_input(text);
    }
}
#[test]
fn memory_escape_preserves_range_and_invalid_address_blocks_writes() {
    let mut h = Workbench::new();
    let id = h.data_dialog(Kind::Rom);
    h.ui.simulate_keystrokes("right tab f2");
    h.ui.simulate_input("A5");
    h.ui.simulate_keystrokes("tab");
    h.replace_text("05");
    h.ui.simulate_keystrokes("tab");
    h.replace_text("100");
    h.bounds("Address must be hexadecimal within 8 bits.");
    h.ui.simulate_keystrokes("escape");
    h.bounds("Write A5 at 02 · Fill 02–05 (4 words)");
    h.click("Fill range");
    h.with_editor(|e| {
        let mem = &e.session.circuit.component(id).unwrap().memory.contents;
        assert_eq!(
            (mem.get(1), mem.get(2), mem.get(5), mem.get(6)),
            (0, 165, 165, 0)
        );
    });
}
#[test]
fn ram_clear_requires_second_explicit_action() {
    let mut h = Workbench::new();
    let id = h.data_dialog(Kind::Ram);
    h.bounds("RAM snapshot unavailable");
    h.click("Clear contents");
    h.bounds("Clear all live RAM words? This cannot be undone.");
    h.ui.simulate_keystrokes("escape");
    h.with_editor(|e| assert!(e.simulation.actions.is_empty()));
    h.click("Clear contents");
    h.ui.simulate_keystrokes("enter");
    h.with_editor(|e| assert!(e.simulation.actions.is_empty()));
    h.click("Clear contents");
    h.ui.simulate_keystrokes("tab enter");
    h.with_editor(|e| {
        assert_eq!(
            e.simulation.actions,
            [logisim_editor::SimulationAction::FillMemory {
                id,
                start: 0,
                end: 256,
                value: 0
            }]
        )
    });
}
#[test]
fn pla_undo_clear_discard_and_stale_target_preserve_table() {
    let mut h = Workbench::new();
    let id = h.data_dialog(Kind::PlaRom);
    h.ui.simulate_keystrokes("1");
    h.click("Clear contents");
    h.click("Undo clear");
    h.ui.simulate_keystrokes("escape");
    h.bounds("Discard the edited PLA table?");
    h.ui.simulate_keystrokes("escape");
    h.click_at(point(px(10.), px(10.)));
    h.click("Keep editing");
    h.with_editor(|e| e.pla_target = None);
    h.ui.simulate_keystrokes(&format!("{}-enter", primary()));
    h.bounds("Cannot apply this table. The PLA target changed or is invalid.");
    h.ui.simulate_keystrokes("escape");
    h.click("Discard");
    h.with_editor(|e| {
        assert_eq!(
            e.session.circuit.component(id).unwrap().pla.input(0, 0),
            logisim_core::PlaInput::Disconnected
        )
    });
}
#[test]
fn expression_chord_applies_the_active_field() {
    let mut h = Workbench::new();
    h.open_dialog(logisim_ui::Dialog::Generator);
    h.click("Expression");
    h.click("0");
    h.replace_text("A ^ B");
    h.bounds("5 / 16384 UTF-8 bytes");
    h.ui.simulate_keystrokes(&format!("{}-enter", primary()));
    h.window
        .update(&mut h.ui, |v, _, _| {
            let g = v.generator().unwrap();
            assert!(!g.pending());
            assert_ne!(g.applied, "0")
        })
        .unwrap();
}

use logisim_ui::dialogs::{Format, HostDialog, Mode, Picker, Response};
impl Workbench {
    fn present(&mut self, dialog: HostDialog) {
        self.window
            .update(&mut self.ui, |v, w, cx| v.present_host(dialog, w, cx))
            .unwrap();
        self.ui.run_until_parked()
    }
    fn responses(&mut self) -> Vec<Response> {
        self.window
            .update(&mut self.ui, |v, _, cx| {
                v.take_requests(cx)
                    .responses
                    .into_iter()
                    .map(|(_, r)| r)
                    .collect()
            })
            .unwrap()
    }
    fn directory(&mut self) -> std::path::PathBuf {
        self.window
            .update(&mut self.ui, |v, _, _| {
                v.host_dialog().unwrap().picker().unwrap().directory.clone()
            })
            .unwrap()
    }
}
#[test]
fn recovery_and_host_keys_never_discard_implicitly() {
    use logisim_editor::{RecoveryView, SnapshotState};
    let mut h = Workbench::new();
    h.present(HostDialog::Recovery(RecoveryView {
        state: SnapshotState::Available {
            source: None,
            saved_at: 1,
        },
        ..Default::default()
    }));
    h.ui.simulate_keystrokes("escape escape tab shift-tab enter");
    assert_eq!(h.responses(), [Response::Recover]);
    h.present(HostDialog::Recovery(RecoveryView {
        state: SnapshotState::Damaged,
        ..Default::default()
    }));
    h.ui.simulate_keystrokes("escape escape enter");
    assert!(h.responses().is_empty());
    h.ui.simulate_keystrokes("right space");
    assert_eq!(h.responses(), [Response::Discard]);
    h.present(HostDialog::Unsaved);
    h.ui.simulate_keystrokes("left right enter");
    assert_eq!(h.responses(), [Response::Cancel]);
    h.present(HostDialog::Replace("dir/file.lrs".into()));
    h.ui.simulate_keystrokes("shift-tab enter");
    assert_eq!(h.responses(), [Response::Replace]);
}
#[test]
fn file_menu_exposes_the_project_and_image_workflows() {
    let mut h = Workbench::new();
    h.click("File");
    let menu = h.bounds("menu-0");
    for label in [
        "New",
        "Open…",
        "Save",
        "Save As…",
        "Recent Projects",
        "Export Image…",
        "Settings",
        "Exit",
    ] {
        assert!(menu.contains(&h.bounds(label).center()), "{label}");
    }
    for retired in ["Open .lrs…", "Convert to .lrs…", "Export .circ…", "Print…"] {
        assert!(h.ui.debug_bounds(retired).is_none(), "{retired}");
    }
}

#[test]
fn export_camera_matches_canvas_drag_wheel_pinch_and_appearance() {
    use logisim_editor::{Camera, FileAction, Vec2F, geometry::ZoomEvent};
    let mut h = Workbench::new();
    h.ui.simulate_keystrokes(&format!("{}-shift-e", primary()));
    let initial = Camera {
        zoom: 1.5,
        offset: Vec2F::new(120., 110.),
    };
    h.window
        .update(&mut h.ui, |v, w, cx| {
            assert!(v.model.read(cx).editor.session.context.appearance_mode);
            v.appearance.update(cx, |a, cx| a.set_camera(initial, cx));
            let mut settings = v.settings(cx);
            settings.invert_wheel_zoom = true;
            settings.show_grid = false;
            settings.show_origin_marker = false;
            v.set_settings(settings, cx);
            assert!(v.present_file(FileAction::ExportImage, Default::default(), "", w, cx));
        })
        .unwrap();
    h.ui.run_until_parked();
    let camera = |h: &mut Workbench| {
        h.window
            .update(&mut h.ui, |v, _, cx| {
                let Some(HostDialog::ExportPreview(p)) = v.host_dialog() else {
                    panic!("expected preview")
                };
                assert_eq!(v.viewport(cx).camera.offset, initial.offset);
                assert_eq!(v.viewport(cx).camera.zoom, initial.zoom);
                p.viewport().camera
            })
            .unwrap()
    };
    assert_eq!(camera(&mut h).offset, initial.offset);
    let frame = h.bounds("export-frame");
    let anchor = Vec2F::new(85., 75.);
    let at = frame.origin + point(px(anchor.x), px(anchor.y));
    let mut expected = initial;
    for button in [gpui::MouseButton::Middle, gpui::MouseButton::Left] {
        let to = at + point(px(23.), px(-12.));
        h.ui.simulate_mouse_down(at, button, Modifiers::none());
        h.ui.simulate_mouse_move(to, Some(button), Modifiers::none());
        h.ui.simulate_mouse_up(to, button, Modifiers::none());
        expected.pan(Vec2F::new(23., -12.));
        assert_eq!(camera(&mut h).offset, expected.offset);
    }
    h.ui.simulate_mouse_move(at, None, Modifiers::none());
    h.ui.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(40.))),
        ..Default::default()
    });
    expected.scroll(ZoomEvent::Points(40.), anchor, true);
    assert_eq!(camera(&mut h).zoom, expected.zoom);
    h.ui.simulate_event(gpui::PinchEvent {
        position: at,
        delta: 0.5,
        ..Default::default()
    });
    expected.scroll(ZoomEvent::Pinch(1.5), anchor, true);
    assert_eq!(camera(&mut h).offset, expected.offset);
    h.click("100%");
    assert_eq!(camera(&mut h).zoom, 1.);
    h.click("Fit");
    h.click("Match view");
    assert_eq!(camera(&mut h).offset, initial.offset);
    assert_eq!(camera(&mut h).zoom, initial.zoom);
    h.click("Choose Path…");
    let Response::Captured(Ok(png)) = h.responses().pop().unwrap() else {
        panic!("missing PNG")
    };
    let image = image::load_from_memory(&png).unwrap().into_rgba8();
    let background = image[(0, 0)];
    assert!(
        image.pixels().any(|p| *p != background),
        "appearance artwork"
    );
}

#[test]
fn oversized_or_invalid_export_disables_path_selection() {
    let mut h = Workbench::new();
    h.ui.simulate_resize(size(px(1550.), px(1200.)));
    h.window
        .update(&mut h.ui, |v, w, cx| {
            let mut settings = v.settings(cx);
            settings.ui_scale = logisim_editor::UiScale::P150;
            v.set_settings(settings, cx);
            v.present_host(HostDialog::ExportPreview(v.export_preview(cx)), w, cx);
        })
        .unwrap();
    h.ui.run_until_parked();
    h.click("export-scale");
    h.replace_text("8");
    h.bounds("Reduce the scale. Limit of 32,768 px per side and 33,554,432 pixels total.");
    h.click("Choose Path…");
    assert!(h.responses().is_empty());
    h.click("export-scale");
    h.replace_text("NaN");
    h.bounds("Enter an export scale from 0.25 to 8.");
    h.click("Choose Path…");
    assert!(h.responses().is_empty());
    h.click("1×");
    h.click("export-zoom");
    h.replace_text("0");
    h.bounds("Enter a view zoom from 20% to 400%.");
    h.click("Choose Path…");
    assert!(h.responses().is_empty());
}

#[test]
fn picker_folder_double_click_history_and_raw_path_guard() {
    let mut h = Workbench::new();
    let temp = crate::tests::support::Temp::new();
    let root = temp.path("root");
    let child = root.join("folder");
    std::fs::create_dir_all(&child).unwrap();
    h.present(HostDialog::Picker(Picker::new(
        Mode::Save(Format::Lrs),
        root.clone(),
        "a.lrs",
    )));
    h.click("entry/folder");
    assert_eq!(h.directory(), root);
    let position = h.bounds("entry/folder").center();
    h.ui.simulate_event(gpui::MouseDownEvent {
        position,
        button: gpui::MouseButton::Left,
        modifiers: Default::default(),
        click_count: 2,
        first_mouse: false,
    });
    h.ui.simulate_event(gpui::MouseUpEvent {
        position,
        button: gpui::MouseButton::Left,
        modifiers: Default::default(),
        click_count: 2,
    });
    h.ui.run_until_parked();
    assert_eq!(h.directory(), child);
    h.click("crumb/root");
    assert_eq!(h.directory(), root);
    h.click("Back");
    assert_eq!(h.directory(), child);
    h.click("Forward");
    assert_eq!(h.directory(), root);
    h.ui.simulate_keystrokes("down enter");
    assert_eq!(h.directory(), child);
    h.ui.simulate_keystrokes(&format!("{}-l", primary()));
    h.replace_text(root.to_str().unwrap());
    h.click("Save");
    assert!(h.responses().is_empty());
    h.ui.simulate_keystrokes("escape");
    assert_eq!(h.directory(), child);
    h.ui.simulate_keystrokes(&format!("{}-l", primary()));
    h.replace_text(root.to_str().unwrap());
    h.ui.simulate_keystrokes("enter");
    assert_eq!(h.directory(), root);
    h.click("Save");
    assert_eq!(h.responses(), [Response::Pick(root.join("a.lrs"))]);
}

#[test]
fn generator_add_rename_and_keyboard_edit_last_virtual_row() {
    let mut h = Workbench::new();
    h.window
        .update(&mut h.ui, |v, _, cx| {
            let mut settings = v.settings(cx);
            settings.truth_table = true;
            v.set_settings(settings, cx);
        })
        .unwrap();
    h.open_dialog(logisim_ui::Dialog::Generator);
    h.click("B");
    h.ui.simulate_keystrokes("f2");
    h.replace_text("Base");
    h.ui.simulate_keystrokes("enter");
    h.bounds("Base");
    for i in 0..10 {
        h.ui.simulate_keystrokes("tab");
        h.ui.simulate_input(&format!("I{i}"));
        h.ui.simulate_keystrokes("enter");
    }
    h.click("representation-false");
    h.wait(100);
    h.ui.simulate_keystrokes("end 1");
    h.wait(100);
    h.bounds("4095");
    h.window
        .update(&mut h.ui, |v, _, _| {
            let a = &v.generator().unwrap().analysis;
            assert_eq!(a.rows(), 4096);
            assert_eq!(a.inputs()[1], "Base");
            assert_eq!(
                a.outputs()[0].values()[4095],
                logisim_core::generation::Cell::One
            );
        })
        .unwrap();
}
#[test]
fn unverified_paths_are_distinct_from_failed_checks() {
    let mut h = Workbench::new();
    h.present(HostDialog::Plugins(vec![logisim_ui::dialogs::PluginRow {
        source: logisim_core::plugin::PluginSource {
            plugin: "course".into(),
            version: "4".into(),
            path: "old.wasm".into(),
            fallback: String::new(),
        },
        location: "bad.wasm".into(),
        error: Some("invalid".into()),
        fallback: None,
        changed: false,
    }]));
    h.click("Next error");
    h.replace_text("candidate.wasm");
    h.bounds("Location changed; Check or Confirm to validate.");
    h.click("Check all");
    assert_eq!(h.responses(), [Response::CheckAll]);
}
