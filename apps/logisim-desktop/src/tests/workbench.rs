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
fn settings_switch_keeps_space_activation_when_reset_button_appears() {
    let mut h = Workbench::new();
    h.ui.simulate_keystrokes("f10");
    h.click("Settings");
    h.click("Appearance");
    h.ui.simulate_keystrokes("tab tab tab");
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
    h.click("Search · Ctrl+F");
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
    h.click("Search · Ctrl+F");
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
