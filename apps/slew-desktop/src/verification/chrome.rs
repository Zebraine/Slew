use super::*;

impl TestWindow {
    /// Inspect just the dialog subtree. The workbench still has its own
    /// status footer and unrelated controls with some of the same names.
    pub(super) fn dialog_shell(&self, actions: &[&str]) {
        let nodes = self.rt.elements();
        let dialog = nodes
            .iter()
            .find(|n| n.key.as_deref() == Some("dialog"))
            .unwrap();
        assert_eq!(dialog.role, "dialog");
        let prefix = format!("{}/", dialog.path);
        let contents = || nodes.iter().filter(|n| n.path.starts_with(&prefix));
        let mut dismiss = contents().filter(|n| n.key.as_deref() == Some("dismiss"));
        let close = dismiss.next().unwrap();
        assert!(dismiss.next().is_none());
        assert_eq!(
            close.label.as_deref(),
            Some(self.rt.state.m.language().translate("Close"))
        );
        assert!(close.focusable && !close.inert && !close.disabled);
        assert!(
            contents()
                .any(|n| n.path.ends_with("/dismiss/caption") && n.text.as_deref() == Some("×"))
        );
        let [x, y, w, h] = close.rect;
        let rule = contents()
            .find(|n| n.key.as_deref() == Some("headerRule"))
            .unwrap();
        assert!(w == h && y + h < rule.rect[1]);
        assert_eq!(x + w, rule.rect[0] + rule.rect[2]);
        assert_eq!(
            contents()
                .filter(|n| n.rect[3] == 1. && n.rect[2] >= rule.rect[2] - 1.)
                .count(),
            1
        );
        assert!(!contents().any(|n| n.key.as_deref() == Some("footerRule")));
        let footer = contents().find(|n| n.key.as_deref() == Some("footer"));
        if actions.is_empty() {
            assert!(footer.is_none(), "{:?}", dialog.label);
            return;
        }
        let footer = footer.unwrap();
        assert!(
            footer.rect[1] > rule.rect[1]
                && footer.rect[1] + footer.rect[3] <= dialog.rect[1] + dialog.rect[3]
        );
        let buttons = contents()
            .filter(|n| {
                n.path.starts_with(&footer.path)
                    && (n.focusable || n.disabled)
                    && n.key.as_deref() != Some("caption")
            })
            .collect::<Vec<_>>();
        assert_eq!(
            buttons
                .iter()
                .filter_map(|n| n.key.as_deref())
                .collect::<Vec<_>>(),
            actions
        );
        for button in &buttons {
            let [left, top, width, height] = button.rect;
            assert!(top >= footer.rect[1] && top + height <= footer.rect[1] + footer.rect[3] + 0.5);
            assert!(left >= footer.rect[0] && left + width <= x + w + 0.5);
            self.compact_dialog_action(button.key.as_deref().unwrap());
        }
        let last = buttons.last().unwrap().rect;
        assert_eq!(last[0] + last[2], x + w);
    }
    pub(super) fn compact_dialog_action(&self, key: &str) {
        let nodes = self.rt.elements();
        let (index, button) = nodes
            .iter()
            .enumerate()
            .find(|(_, n)| n.path.contains("/overlay/dialog/") && n.key.as_deref() == Some(key))
            .unwrap();
        let label = nodes
            .iter()
            .find(|n| n.parent == Some(index) && n.key.as_deref() == Some("caption"))
            .unwrap();
        let t = ui::chrome(&self.rt.state);
        let expected = rune::text::measure(
            label.text.as_deref().unwrap(),
            &[],
            t.font(rune::tok::type_::LABEL),
            None,
        )
        .0 + 4. * t.gap;
        assert!(
            (button.rect[2] - expected).abs() < 2.,
            "{key} {:?} expected {expected}",
            button.rect
        );
    }

    fn bounds(&self, key: &str) -> [f32; 4] {
        self.rt
            .presented(key)
            .unwrap_or_else(|| panic!("missing {key}"))
            .0
    }
    fn resize(&mut self, width: f32, height: f32) {
        self.rt.set_viewport((width, height), 1.);
        self.frame(None);
        self.frame(None);
    }
    fn drag_by(&mut self, key: &str, dx: f32, dy: f32) {
        let (x, y) = self.rt.find(key).unwrap();
        self.rt.pointer_move(x, y);
        assert_eq!(
            self.rt.cursor(),
            if dx == 0. {
                rune::Cursor::ResizeRow
            } else {
                rune::Cursor::ResizeColumn
            }
        );
        self.rt.pointer_down(x, y);
        self.rt.pointer_move(x + dx * 0.5, y + dy * 0.5);
        self.frame(None);
        self.rt.pointer_move(x + dx, y + dy);
        self.frame(None);
        self.rt.pointer_up(x + dx, y + dy);
        self.frame(None);
    }
}

#[test]
fn performance_overlay_reports_live_metrics_and_passes_input_through() {
    let mut w = TestWindow::new(0);
    assert!(w.rt.state.performance.is_none());
    assert!(w.rt.presented("performance").is_none());
    w.key(Key::Function(12), Mods::NONE);
    let [left, top, width, height] = w.bounds("canvas");
    let [x, y, card_w, card_h] = w.bounds("performance");
    assert!(x > left && y > top && x + card_w <= left + width && y + card_h <= top + height);
    let metrics =
        w.rt.elements()
            .into_iter()
            .filter(|e| e.path.contains("performance/"))
            .map(|e| format!("{:?}", e.text))
            .collect::<String>();
    let canvas = &w.canvas.gpu.as_ref().unwrap().2;
    let (entries, bytes) = w.rt.state.symbols.borrow().usage();
    assert!(entries > 0 && bytes > 0 && canvas.instances() > 0);
    assert_eq!(canvas.cache_stats().atlas_pages, 1);
    assert!(metrics.contains("1 page   ·"));
    for value in [
        "FPS",
        "Prepare + encode",
        "MiB",
        "Dedicated textures",
        "Target",
        "Actual",
        "Components",
        "Wires",
        &format!("{} instances", canvas.instances()),
        &format!("{entries} entries"),
    ] {
        assert!(metrics.contains(value), "missing {value} in {metrics}");
    }
    let (x, y) = (x + card_w / 2., y + card_h / 2.);
    let camera = w.rt.state.view.camera;
    w.rt.pointer_move(x, y);
    w.rt.button_down(x, y, PointerButton::Middle);
    w.rt.pointer_move(x + 12., y + 9.);
    w.rt.button_up(x + 12., y + 9., PointerButton::Middle);
    w.frame(None);
    assert_ne!(w.rt.state.view.camera.offset, camera.offset);
    w.rt.wheel_event(rune::WheelEvent::new(0., 40.).at(x, y));
    w.frame(None);
    assert_ne!(w.rt.state.view.camera.zoom, camera.zoom);
    w.click("performanceToggle");
    assert!(w.rt.state.performance.is_none());
    assert!(w.rt.presented("performance").is_none());
    w.click("performanceToggle");
    assert!(w.rt.state.performance.is_some());
    w.key(Key::Function(12), Mods::NONE);
    assert!(w.rt.state.performance.is_none());

    use slew_editor::shortcuts::{Chord, Command};
    w.rt.state
        .m
        .settings
        .shortcuts
        .bind(
            Command::ToolWire,
            Chord::from_key("F12", false, false, false, false),
        )
        .unwrap();
    w.key(Key::Function(12), Mods::NONE);
    assert!(w.rt.state.performance.is_none());
    assert_eq!(w.rt.state.m.editor.tool, Tool::Wire);
    w.close();
}

#[test]
fn unlimited_menu_updates_the_toolbar_and_running_telemetry() {
    let mut w = TestWindow::new(0);
    w.click("simulationMenu");
    let index = slew_editor::simulation::frequency::PRESETS.len();
    let row = format!("menuRow-0-{index}");
    assert_eq!(
        w.rt.state.popup.as_ref().unwrap().levels[0].items[index].label,
        "Unlimited"
    );
    w.click(&row);
    assert!(w.rt.state.m.settings.tick_hz.is_unlimited());
    w.click("simulationMenu");
    assert!(w.rt.state.popup.as_ref().unwrap().levels[0].items[index].checked);
    w.key(Key::Escape, Mods::NONE);
    w.click("sim3");
    w.until(|s| s.m.editor.simulation.view.ticks > 0);
    let labels = w.rt.elements();
    assert!(
        labels
            .iter()
            .any(|e| e.text.as_deref() == Some("Unlimited ▾")),
        "missing Unlimited ▾"
    );
    assert!(
        !labels
            .iter()
            .any(|e| matches!(e.text.as_deref(), Some("0 Hz ▾" | "Target: 0 Hz")))
    );
    assert!(w.rt.presented("rates").is_none() && w.rt.presented("rate0").is_none());
    w.rest_on("simulationMenu");
    assert!(w.tip_text().contains("Target: Unlimited"));
    w.click("performanceToggle");
    assert!(w.rt.elements().iter().any(|e| {
        e.path.contains("performance/clock/")
            && e.text
                .as_deref()
                .is_some_and(|s| s.starts_with("Target: Unlimited"))
    }));
    w.close();
}

#[test]
fn chinese_settings_choices_dialogs_and_performance_chrome() {
    use slew_app::workspace::Action;
    let zh = Language::SimplifiedChinese;
    let verify = |w: &TestWindow, key: &str| {
        let translation = zh.translate(key);
        assert_ne!(translation, key);
        assert!(
            w.rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some(translation)),
            "missing {key}"
        );
    };
    let mut w = TestWindow::new(0);
    w.click("settings");
    w.click("category0");
    w.click("zh-CN");
    w.click("category2");
    for key in [
        "VSync",
        "Indigo",
        "Blue",
        "Teal",
        "Comfortable",
        "Compact",
        "Default",
        "High contrast",
        "Colorblind-safe",
    ] {
        verify(&w, key);
    }
    w.click("category3");
    for key in ["Default font family", "Bold", "Italic", "Auto", "Manual"] {
        verify(&w, key);
    }
    let slot = slew_editor::settings::registry::REGISTRY
        .iter()
        .position(|entry| entry.key == "editor.default_font_family")
        .unwrap();
    let key = format!("settingChoice{slot}");
    w.rt.update(|_, tx| tx.scroll_into_view_in("settingsList", &key));
    w.frame(None);
    w.click(&key);
    verify(&w, "System default");
    w.key(Key::Escape, Mods::NONE);
    w.click("category7");
    for key in ["File dialog", "Built-in", "System"] {
        verify(&w, key);
    }
    w.click("category5");
    verify(&w, "Set the automatic clock rate in Hz (0 = unlimited).");
    w.click("dismiss");
    w.click("simulationMenu");
    verify(&w, "Unlimited");
    w.key(Key::Escape, Mods::NONE);
    w.act(Action::CustomRate);
    w.dialog_shell(&["accept"]);
    verify(&w, "0 = Unlimited");
    w.click("dismiss");
    w.act(Action::About);
    w.dialog_shell(&[]);
    verify(&w, "Slew   /   Rune desktop");
    verify(&w, "Stable simulation   ·   Wasm ABI 5");
    w.click("dismiss");
    w.rest_on("performanceToggle");
    assert!(w.tip_text().contains(zh.translate("Performance Overlay")));
    w.click("performanceToggle");
    for key in [
        "UI",
        "Prepare + encode",
        "Atlas",
        "Dedicated textures",
        "Symbols",
        "Circuit",
    ] {
        verify(&w, key);
    }
    w.close();
}

#[test]
fn theme_contrast_and_motion_across_all_schemes() {
    let mut w = TestWindow::new(0);
    w.rt.set_system_reduced_motion(false);
    w.click("settings");
    w.click("category2");
    let mut failures = Vec::new();
    for scheme in slew_editor::ColorScheme::ALL {
        for theme in [ThemeMode::Light, ThemeMode::Dark] {
            let reduce = theme == ThemeMode::Dark;
            w.rt.update(|s, _| {
                s.m.settings.theme = theme;
                s.m.settings.color_scheme = scheme;
                s.m.settings.reduce_motion = reduce;
            });
            w.frame(None);
            assert_eq!(w.rt.reduced_motion(), reduce);
            assert!(w.rt.presented("categoryRule").is_some());
            let t = ui::chrome(&w.rt.state);
            let mut check = |fg: rune::Color, bg: rune::Color, min: f32| {
                let (a, b) = (fg.luminance(), bg.luminance());
                let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                if contrast < min {
                    failures.push(format!(
                        "{scheme:?} {theme:?} {} on {} = {contrast:.2} < {min}",
                        fg.hex(),
                        bg.hex()
                    ));
                }
            };
            for surface in [t.bg, t.card, t.bar] {
                for fg in [t.text, t.text_secondary, t.accent_text, t.danger] {
                    check(fg, surface, 4.5);
                }
                check(t.control_border, surface, 3.);
                check(t.focus, surface, 3.);
                check(t.control_track, surface, 3.);
                check(surface.mix(t.text, t.disabled_opacity), surface, 3.);
                check(t.separator, surface, 1.1);
            }
            for accent in [t.indicator, t.press, t.pressed] {
                check(t.knob, accent, 4.5);
            }
            for bg in [t.hover, t.selected] {
                check(t.accent_text, bg, 4.5);
                check(t.text, bg, 4.5);
                check(t.focus, bg, 3.);
            }
            assert_eq!(t.control_fill, t.card);
            check(t.control_border, t.control_fill, 3.);
            check(t.text, t.control_fill, 4.5);
            assert_ne!(t.control_fill, t.hover);
            assert_ne!(t.control_fill, t.selected);
            check(t.card_border, t.bg, 1.5);
            assert_ne!(t.hover, t.selected);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    w.rt.set_system_reduced_motion(true);
    w.rt.update(|s, _| s.m.settings.reduce_motion = false);
    w.frame(None);
    assert!(w.rt.reduced_motion());
    w.click("dismiss");
    w.close();
}

#[test]
fn split_workspace_survives_resize_and_resets() {
    let mut w = TestWindow::new(0);
    w.resize(860., 700.);
    let [left, top, width, height] = w.bounds("project");
    let [ix, iy, iw, ih] = w.bounds("inspector");
    let [cx, cy, cw, ch] = w.bounds("canvas");
    assert!(left == ix && width == iw && iy >= top + height);
    assert!(cx >= left + width && top == cy && cw >= 450. && (cy + ch - iy - ih).abs() < 1.);
    for (d, x, y) in [(-500., 230., 0.25), (500., 380., 0.75)] {
        w.drag_by("columnSplitter", d, 0.);
        w.drag_by("rowSplitter", 0., d);
        let layout = w.rt.state.m.layout;
        assert_eq!((layout.sidebar_width, layout.split), (x, y));
        w.resize(660., 500.);
        assert!(w.bounds("canvas")[2] > 320.);
        assert!(w.bounds("toolbar")[3] > 60.);
        if x == 380. {
            let clamped = w.bounds("project")[2];
            w.drag_by("columnSplitter", -20., 0.);
            assert!((clamped - w.bounds("project")[2] - 20.).abs() <= 1.);
            w.drag_by("columnSplitter", 500., 0.);
        }
        w.resize(860., 700.);
        assert_eq!(layout, w.rt.state.m.layout);
        assert_eq!(w.bounds("project")[2], x);
    }
    let saved = w.rt.state.m.layout;
    w.click("settings");
    w.click("category8");
    w.click("resetLayout");
    assert_eq!(w.rt.state.m.layout, Default::default());
    w.click("undoLayout");
    assert_eq!(w.rt.state.m.layout, saved);
    w.click("dismiss");
    for key in ["columnSplitter", "rowSplitter"] {
        w.click(key);
        w.click(key);
    }
    let default = slew_app::workspace::WorkspaceLayout::default();
    assert_eq!(w.rt.state.m.layout.sidebar_width, default.sidebar_width);
    assert_eq!(w.rt.state.m.layout.split, default.split);
    w.close()
}

impl TestWindow {
    fn hover_key(&mut self, key: &str) {
        let (x, y) = self.rt.find(key).unwrap();
        self.rt.pointer_move(x, y);
        self.frame(None);
    }
    fn cursor(&self) -> Option<usize> {
        self.rt
            .state
            .popup
            .as_ref()
            .unwrap()
            .levels
            .last()
            .unwrap()
            .cursor
    }
    fn stack(&self, depth: usize) {
        assert_eq!(
            self.rt.state.popup.as_ref().map_or(0, |p| p.levels.len()),
            depth
        );
        let (width, height) = self.rt.viewport();
        for d in 0..depth {
            let key = if d == 0 {
                "popup".into()
            } else {
                format!("popup{d}")
            };
            let [x, y, w, h] = self.bounds(&key);
            assert!(
                x >= 0. && y >= 0. && w > 50. && h > 20. && x + w <= width && y + h <= height,
                "{key} {x} {y} {w} {h}"
            );
        }
    }
}

#[test]
fn recent_projects_keep_fitting_paths_and_prioritize_names_in_deep_directories() {
    let mut w = TestWindow::new(0);
    let cases = [
        ("demo/cpu.lrs", "demo/cpu.lrs"),
        ("lab/加法器.lrs", "lab/加法器.lrs"),
        (
            "/home/student/digital-logic/course/projects/chapter-four/cpu.v2.LRS",
            "cpu.v2",
        ),
        (
            "课程/数字逻辑与计算机组成/第一学期/多周期处理器/控制器.Lrs",
            "控制器",
        ),
    ];
    w.rt.state.m.recent = cases.iter().map(|(path, _)| path.to_string()).collect();
    w.click("menu0");
    w.click("menuRow-0-4");
    w.stack(2);
    let t = ui::chrome(&w.rt.state);
    let elements = w.rt.elements();
    for (i, (path, expected)) in cases.into_iter().enumerate() {
        let key = format!("menuRow-1-{i}");
        let row = elements
            .iter()
            .find(|e| e.key.as_deref() == Some(&key))
            .unwrap();
        assert_eq!(row.help.as_deref(), Some(path));
        assert_eq!(row.label.as_deref(), Some(path));
        let child = |key| {
            elements
                .iter()
                .find(|e| e.path == format!("{}/{key}", row.path))
        };
        let name = child("name").unwrap();
        assert_eq!(name.text.as_deref(), Some(expected));
        assert!(!name.text_cut, "{path}");
        assert_eq!(name.text_color, Some(t.text));
        if path == expected {
            assert!(child("directory").is_none());
        } else {
            let dir = child("directory").unwrap();
            assert_eq!(
                dir.text.as_deref(),
                path.rsplit_once('/').map(|(dir, _)| dir)
            );
            assert_eq!(dir.text_color, Some(t.text_secondary));
            assert!(dir.rect[0] > name.rect[0] + name.rect[2]);
            assert!(dir.rect[2] > 0. && dir.text_cut);
            assert!(dir.rect[0] + dir.rect[2] <= row.rect[0] + row.rect[2]);
        }
    }
    w.key(Key::Escape, Mods::NONE);
    w.key(Key::Escape, Mods::NONE);
    w.close();
}

#[test]
fn scrub_bar_hover_and_keyboard_menus() {
    let mut w = TestWindow::new(0);
    w.resize(860., 700.);
    w.click("catalogueSearch");
    w.click("menu0");
    w.stack(1);
    let [x, y, _, height] = w.bounds("menu0");
    assert!((w.bounds("popup")[0] - x).abs() < 1. && w.bounds("popup")[1] >= y + height);
    w.hover_key("menuRow-0-4");
    w.rt.frame(0.10);
    w.stack(1);
    w.rt.frame(0.07);
    w.stack(2);
    w.hover_key("menuRow-0-1");
    w.stack(1);
    w.hover_key("menu3");
    assert_eq!(w.rt.state.bar_index(), Some(3));
    w.stack(1);
    w.hover_key("menuRow-0-5");
    w.rt.frame(0.17);
    w.stack(2);
    w.key(Key::Escape, Mods::NONE);
    w.stack(1);
    for (k, i) in [
        (Key::Home, 0),
        (Key::Down, 1),
        (Key::Down, 3),
        (Key::Up, 1),
        (Key::End, 5),
    ] {
        w.key(k, Mods::NONE);
        assert_eq!(w.cursor(), Some(i));
    }
    for key in [Key::Right, Key::Enter, Key::Text(" ".into())] {
        w.key(key, Mods::NONE);
        w.stack(2);
        assert_eq!(w.cursor(), Some(0));
        w.key(Key::Left, Mods::NONE);
        w.stack(1);
    }
    w.key(Key::Home, Mods::NONE);
    w.key(Key::Right, Mods::NONE);
    assert_eq!(w.rt.state.bar_index(), Some(4));
    w.key(Key::Left, Mods::NONE);
    assert_eq!(w.rt.state.bar_index(), Some(3));
    w.stack(1);
    w.click("canvas");
    w.stack(0);
    assert!(w.rt.state.edit == Some(crate::state::Edit::Catalogue));
    let (cx, cy) = w.rt.find("canvas").unwrap();
    w.rt.secondary_down(cx, cy);
    w.rt.secondary_up(cx, cy);
    w.frame(None);
    w.stack(1);
    w.key(Key::Escape, Mods::NONE);
    w.stack(0);
    assert!(w.rt.state.edit == Some(crate::state::Edit::Catalogue));
    w.click("toolsMenu");
    w.stack(1);
    assert!((w.bounds("toolsMenu")[0] - w.bounds("popup")[0]).abs() < 1.);
    w.key(Key::Home, Mods::NONE);
    w.key(Key::Enter, Mods::NONE);
    w.stack(0);
    assert_eq!(w.rt.state.m.editor.tool, Tool::Place(slew_core::Kind::Text));
    w.click("simulationMenu");
    w.stack(1);
    w.hover_key("menuRow-0-5");
    w.rt.frame(0.17);
    w.stack(2);
    w.click("zoom3");
    w.stack(0);
    w.click("status");
    w.stack(1);
    w.key(Key::Down, Mods::NONE);
    assert_eq!(w.cursor(), Some(1));
    w.key(Key::Left, Mods::NONE);
    w.stack(0);
    w.close();
}

#[test]
fn deep_popup_flips_and_scrolls() {
    use slew_app::{menus::Item, workspace::Action};
    let mut w = TestWindow::new(0);
    w.resize(660., 470.);
    w.rt.set_system_reduced_motion(true);
    let mut items: Vec<_> = (0..40)
        .map(|i| Item::new(format!("entry {i}"), Action::Grid).enabled(i != 0))
        .collect();
    for _ in 0..2 {
        items = vec![Item::new("child", Action::Popup(items))]
    }
    w.rt.update(|s, _| s.act(Action::Popup(items), [650., 460.]));
    w.frame(None);
    w.hover_key("menuRow-0-0");
    w.stack(2);
    assert!(w.bounds("popup1")[0] < w.bounds("popup")[0]);
    w.hover_key("menuRow-1-0");
    w.stack(3);
    w.key(Key::Home, Mods::NONE);
    assert_eq!(w.cursor(), Some(1));
    w.key(Key::End, Mods::NONE);
    w.frame(None);
    assert_eq!(w.cursor(), Some(39));
    assert!(w.rt.state.popup.as_ref().unwrap().levels[2].scroll > 0.);
    let [_, y, _, h] = w.bounds("menuRow-2-39");
    assert!(y + h <= 470.);
    let grid = w.rt.state.m.settings.show_grid;
    w.key(Key::Text(" ".into()), Mods::NONE);
    w.stack(0);
    assert_ne!(grid, w.rt.state.m.settings.show_grid);
    w.close();
}

#[test]
fn flat_menus_and_catalogue_keep_full_width_rows_and_nested_symbols() {
    let mut w = TestWindow::new(1);
    let m = &mut w.rt.state.m;
    let circuit = format!("circuit{}", m.active_circuit());
    let mut upstream = slew_core::Project::single("Child", Default::default());
    upstream.main_circuit_mut().circuit.agent_ids.circuit = Some(20);
    m.editor
        .import_circuit_library(
            slew_core::CircuitLibrarySource {
                id: "cells".into(),
                name: "Library".into(),
                path: "cells.lrs".into(),
                fallback: String::new(),
                content_sha256: "1".repeat(64),
            },
            &upstream,
            &[],
        )
        .unwrap();
    let lib = &m.libraries[0].manifest;
    let group = format!("group{}", lib.id);
    let plugin = format!("plugin-{}-{}", lib.id, lib.tools[0].id);
    w.click("circuits");
    let element = |w: &TestWindow, key: &str| {
        w.rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key}"))
    };
    let flat = |w: &TestWindow, key: &str| {
        let e = element(w, key);
        assert!(
            e.focusable && e.label.is_some() && e.border_color.is_none(),
            "{key}"
        );
    };
    for i in 0..7 {
        let key = format!("menu{i}");
        flat(&w, &key);
        assert_eq!(element(&w, &key).fill.a, 0.);
    }
    assert!(element(&w, "settings").border_color.is_some());
    assert!(element(&w, "tool0").border_color.is_some());
    flat(&w, &circuit);
    assert_eq!(element(&w, &circuit).fill, ui::chrome(&w.rt.state).selected);
    flat(&w, "groupnative/cells");
    w.click("components");
    for (group, tool) in [("groupWiring", "kindPin"), (&group, &plugin)] {
        w.reveal_and_click(group);
        flat(&w, group);
        flat(&w, tool);
        let [gx, _, gw, _] = w.bounds(group);
        let [tx, _, tw, _] = w.bounds(tool);
        assert_eq!((gx, gw), (tx, tw));
        let [x, _, width, height] = w.bounds(&format!("{group}/disclosure/symbol"));
        assert_eq!((width, height), (20., 20.));
        assert!(w.bounds(&format!("{group}/disclosure/chevron"))[0] < x);
        assert!(w.bounds(&format!("{group}/entryTitle"))[0] >= x + width);
        let [left, _, width, height] = w.bounds(&format!("{tool}/symbol"));
        assert_eq!((width, height), (20., 20.));
        assert_eq!(left - x, 14.);
        w.reveal_and_click(group);
    }
    w.close();
}

#[test]
fn cached_symbols_follow_the_document_and_display() {
    use crate::symbols::Symbol;
    use std::rc::Rc;
    let mut w = TestWindow::new(1);
    let s = &w.rt.state;
    let builtin = Symbol::Builtin(slew_core::Kind::Pin);
    let circuit = Symbol::Circuit(s.m.active_circuit());
    let mut cache = s.symbols.borrow_mut();
    assert!(!s.m.libraries.is_empty());
    for symbol in [
        builtin,
        circuit,
        Symbol::Plugin(0, 0),
        Symbol::Icon(slew_editor::drawing::icons::Icon::Select),
    ] {
        let a = cache.image(s, symbol, false).unwrap();
        assert!(
            a.rgba()
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[3] != 0)
                .count()
                > 8
        );
        assert!(Rc::ptr_eq(&a, &cache.image(s, symbol, false).unwrap()));
    }
    let a = cache.image(s, builtin, false).unwrap();
    cache.begin(s, 2.);
    let b = cache.image(s, builtin, false).unwrap();
    assert_eq!(b.size().0, a.size().0 * 2);
    cache.begin(s, 1.);
    let a = cache.image(s, builtin, false).unwrap();
    drop(cache);
    let s = &mut w.rt.state;
    s.recenter();
    s.symbols.borrow_mut().begin(s, 1.);
    let b = s.symbols.borrow_mut().image(s, builtin, false).unwrap();
    assert!(!Rc::ptr_eq(&a, &b));
    let settings = s.m.settings.clone();
    s.m.settings.theme = ThemeMode::Dark;
    s.symbols.borrow_mut().begin(s, 1.);
    assert_ne!(
        b.rgba(),
        s.symbols
            .borrow_mut()
            .image(s, builtin, false)
            .unwrap()
            .rgba()
    );
    s.m.settings = settings;
    s.symbols.borrow_mut().begin(s, 1.);
    assert!(!Rc::ptr_eq(
        &b,
        &s.symbols.borrow_mut().image(s, builtin, false).unwrap()
    ));
    w.close();
}

impl TestWindow {
    fn drop_at(&mut self, key: &str, at: (f32, f32), escape: bool) {
        self.hover_key(key);
        assert_eq!(self.rt.cursor(), rune::Cursor::Grab);
        let (x, y) = self.rt.find(key).unwrap();
        self.rt.pointer_down(x, y);
        self.rt.pointer_move(x + 2., y);
        self.frame(None);
        assert!(self.rt.presented("dragGhost").is_none());
        self.rt.pointer_move(at.0, at.1);
        self.frame(None);
        assert!(self.rt.presented("dragGhost").is_some());
        assert_eq!(self.rt.cursor(), rune::Cursor::Grabbing);
        if escape {
            self.key(Key::Escape, Mods::NONE);
        }
        self.rt.pointer_up(at.0, at.1);
        self.frame(None);
        assert!(self.rt.state.placement.is_none() && self.rt.presented("dragGhost").is_none());
    }
}
#[test]
fn catalogue_threshold_drop_undo_and_cancel() {
    use slew_app::workspace::Action;
    use slew_editor::shortcuts::Command;
    let mut w = TestWindow::new(0);
    w.click("components");
    w.click("groupWiring");
    let start = w.rt.state.m.editor.session.revision();
    let original = w.rt.state.m.editor.session.circuit.clone();
    let pos = (910., 512.);
    let s = &w.rt.state;
    let [x, y] = s.slot;
    let snap = s.m.editor.snap(
        s.view
            .camera
            .world_at(slew_editor::Vec2F::new(pos.0 - x, pos.1 - y)),
        7. / s.view.camera.zoom,
    );
    let art = w.rt.state.m.editor.tool;
    w.drop_at("kindPin", (180., 390.), false);
    w.drop_at("kindPin", pos, true);
    assert_eq!(w.rt.state.m.editor.tool, art);
    assert_eq!(w.rt.state.m.editor.session.revision(), start);
    w.drop_at("kindPin", pos, false);
    let session = &w.rt.state.m.editor.session;
    assert_eq!(
        session.circuit.components.len(),
        original.components.len() + 1
    );
    let placed = session
        .circuit
        .component(*session.selection.first().unwrap())
        .unwrap();
    assert_eq!((placed.kind, placed.position), (slew_core::Kind::Pin, snap));
    w.act(Action::Command(Command::Undo));
    assert_eq!(w.rt.state.m.editor.session.circuit, original);
    w.click("kindPin");
    assert_eq!(w.rt.state.m.editor.tool, Tool::Place(slew_core::Kind::Pin));
    w.close()
}

#[test]
fn place_circuit_and_plugin_without_opening_the_source() {
    use slew_app::workspace::Action;
    use slew_core::Kind;
    use slew_editor::shortcuts::Command;
    let mut w = TestWindow::new(1);
    let m = &w.rt.state.m;
    let active = m.active_circuit();
    let target = m
        .project()
        .circuits
        .iter()
        .find(|c| !c.is_read_only() && m.project().can_instantiate(active, c.id))
        .unwrap()
        .id;
    let plugin = &m.libraries[0].manifest;
    let group = format!("group{}", plugin.id);
    let key = format!("plugin-{}-{}", plugin.id, plugin.tools[0].id);
    let circuit = format!("circuit{target}");
    for (key, kind) in [(circuit, Kind::Subcircuit(target)), (key, Kind::Plugin)] {
        if kind == Kind::Plugin {
            w.click("components");
            w.reveal_and_click(&group);
        }
        w.rt.update(|_, tx| tx.scroll_center_unless_visible_in_instant("sidebar", &key));
        w.frame(None);
        w.drop_at(&key, (980., 720.), false);
        let m = &w.rt.state.m;
        assert_eq!(m.active_circuit(), active);
        let session = &m.editor.session;
        assert_eq!(
            session
                .circuit
                .component(*session.selection.first().unwrap())
                .unwrap()
                .kind,
            kind
        );
        w.act(Action::Command(Command::Undo));
        assert!(!w.rt.state.doc.dirty);
    }
    w.close()
}

impl TestWindow {
    fn tip_text(&self) -> String {
        self.rt
            .elements()
            .into_iter()
            .find(|n| n.key.as_deref() == Some("tipText"))
            .and_then(|n| n.text)
            .expect("tooltip text")
    }
    fn rest_on(&mut self, key: &str) {
        self.hover_key(key);
        for _ in 0..24 {
            self.frame(None);
            if self.rt.presented("tip").is_some() {
                return;
            }
        }
        panic!("no tip on {key}");
    }
}

#[test]
fn measured_multiline_hints_flip_and_refresh() {
    let mut w = TestWindow::new(0);
    w.rest_on("tool0");
    let short = w.bounds("tip");
    assert!(w.tip_text().contains("Poke"));
    w.rest_on("sim1");
    assert!(w.tip_text().contains("signals settle when you resume."));
    let [x, _, width, height] = w.bounds("tip");
    assert!(height > short[3] && width > short[2] && x + width < 1440.);
    w.rt.pointer_move(1428., 855.);
    w.frame(None);
    let message = "Very long component identifier with Unicode 中文 and a signal value\nSecond line of the description, wrapped at its measured width\n0b1111011110111101111011110111101111011110111101111011110111101111";
    w.rt.update(|s, _| s.hover.tooltip = Some(message.into()));
    w.frame(None);
    let [x, y, width, height] = w.bounds("tip");
    assert!(
        x + width <= 1428. && y + height < 855. && width <= 390. && height > 64.,
        "{x} {y} {width} {height}"
    );
    assert_eq!(w.tip_text(), message);
    w.frame(Some("edge-tooltip"));
    bench::run(&mut w.rt.state);
    w.until(|s| s.m.editor.simulation.view.ticks > 1);
    assert!(w.rt.presented("rates").is_none());
    w.rest_on("status");
    let first = w.tip_text();
    let tick = w.rt.state.m.editor.simulation.view.ticks;
    w.until(|s| s.m.editor.simulation.view.ticks > tick);
    assert_ne!(w.tip_text(), first);
    assert!(w.tip_text().contains("Target:") && w.tip_text().contains("Actual:"));
    w.rest_on("simulationMenu");
    assert!(w.tip_text().contains("Successful clock ticks"));
    w.frame(Some("telemetry-tooltip"));
    w.close()
}

#[test]
fn issue_rows_show_full_hints_and_frame_schematic_targets() {
    use slew_app::workspace::Action;
    use slew_editor::{SimulationIssue, Vec2F, bounds};
    let mut w = TestWindow::new(0);
    let circuit = &w.rt.state.m.editor.session.circuit;
    let component = &circuit.components[0];
    let wire = circuit.wires[0];
    let expected = bounds::bounds(component).union(slew_editor::RectF::from_points(
        bounds::pos(wire.a),
        bounds::pos(wire.b),
    ));
    let targets = std::collections::BTreeSet::from([component.id, wire.id]);
    let messages = [Language::English, Language::SimplifiedChinese]
        .map(|language| language.translate("Simulation issues ({})").repeat(12));
    w.rt.update(|s, _| {
        s.m.editor.simulation.view.issues = messages
            .iter()
            .map(|message| SimulationIssue {
                message: message.clone(),
                targets: targets.clone(),
            })
            .collect();
    });
    w.click("diagnostics");
    let height = ui::chrome(&w.rt.state).row;
    let nodes = w.rt.elements();
    assert!(
        !nodes
            .iter()
            .any(|n| n.key.as_deref() == Some("revealIssues"))
    );
    assert!(
        !nodes
            .iter()
            .any(|n| n.path.contains("/inspector/section-4"))
    );
    for message in &messages {
        let rows: Vec<_> = nodes
            .iter()
            .filter(|n| n.label.as_ref() == Some(message))
            .collect();
        assert_eq!(rows.len(), 1);
        for row in rows {
            assert!(row.path.contains("/issueList/"));
            assert!((row.rect[3] - height).abs() < 1.);
            let label = nodes
                .iter()
                .find(|n| n.path == format!("{}/message", row.path))
                .unwrap();
            assert!(label.rect[3] <= height && label.rect[2] < row.rect[2]);
        }
    }
    w.rest_on("issue1");
    assert_eq!(w.tip_text(), messages[1]);
    w.act(Action::Tool(Tool::Poke));
    w.rt.state.view.camera.zoom = 0.75;
    w.rt.state.view.camera.pan(Vec2F::splat(-9000.));
    w.click("issue0");
    w.frame(None);
    assert_eq!(w.rt.state.view.camera.zoom, 0.75);
    assert_eq!(w.rt.state.m.editor.tool, Tool::Poke);
    assert!(
        w.rt.state
            .view
            .screen_vec(expected.center().to_vec())
            .distance(w.rt.state.view.rect.center())
            < 1.
    );
    w.act(Action::Mode(true));
    assert!(w.rt.state.art());
    w.rt.state.view.camera.zoom = 0.75;
    w.rt.state.view.camera.pan(Vec2F::splat(-9000.));
    w.click("issue0");
    w.frame(None);
    let s = &w.rt.state;
    assert!(!s.art());
    assert_eq!(s.m.editor.tool, Tool::Poke);
    assert_eq!(s.m.editor.session.selection, targets);
    let view = s.view;
    assert_eq!(view.camera.zoom, 0.75);
    assert!(
        view.screen_vec(expected.center().to_vec())
            .distance(view.rect.center())
            < 1.
    );
    for ids in [Default::default(), [u64::MAX].into()] {
        w.act(Action::Issue(ids));
        assert_eq!(w.rt.state.view.camera.offset, view.camera.offset);
        assert_eq!(w.rt.state.view.camera.zoom, view.camera.zoom);
        assert_eq!(w.rt.state.m.editor.session.selection, targets);
        assert_eq!(w.rt.state.m.editor.tool, Tool::Poke);
    }
    w.close()
}

#[test]
fn ticking_reuses_chrome_and_refreshes_selected_signals() {
    use slew_app::workspace::Action;
    let mut w = TestWindow::new(0);
    w.rt.verify_memos(rune::memo::MemoVerifyMode::STRICT);
    bench::run(&mut w.rt.state);
    w.until(|s| s.m.editor.simulation.view.ticks > 1);
    let counts = |w: &TestWindow| w.rt.core().commit.memo_counts();
    // Evict just this subtree to distinguish a real footer memo from its
    // individual controls. The next tick must rebuild them together.
    let misses = counts(&w).1;
    let core = w.rt.core_mut();
    core.commit
        .evict_memo_prefix("footer", &mut core.tree, &mut core.scene);
    let ticks = w.rt.state.m.editor.simulation.view.ticks;
    w.until(|s| s.m.editor.simulation.view.ticks > ticks);
    assert!(counts(&w).1 >= misses + 5);
    // Cross a real tick without crossing the telemetry sampling deadline.
    let rates = |w: &TestWindow| w.rt.state.m.editor.simulation.view.telemetry();
    let (hits, next, rebuilt) = (0..4)
        .find_map(|_| {
            let before = rates(&w);
            let (hits, misses) = counts(&w);
            let ticks = w.rt.state.m.editor.simulation.view.ticks;
            w.until(|s| s.m.editor.simulation.view.ticks > ticks);
            if before != rates(&w) {
                return None;
            }
            let (next, rebuilt) = counts(&w);
            // All five chrome subtrees, including the whole footer, must hit.
            assert!(next >= hits + 5, "hits {hits} -> {next}");
            assert_eq!(rebuilt, misses);
            Some((hits, next, rebuilt))
        })
        .expect("a steady tick with unchanged telemetry");
    let nodes = w.rt.elements();
    let cached = nodes
        .iter()
        .filter(|el| {
            el.path.split('/').any(|k| {
                matches!(
                    k,
                    "menubar" | "toolbar" | "project" | "inspector" | "footer"
                )
            })
        })
        .count();
    eprintln!(
        "steady tick: {cached}/{} nodes in stable memos, {} hits",
        nodes.len(),
        next - hits
    );
    assert!(cached * 10 > nodes.len() * 9);
    assert!(
        !nodes
            .iter()
            .any(|el| el.path.ends_with("/ticks") || el.path.ends_with("/brand"))
    );
    let id =
        w.rt.state
            .m
            .editor
            .session
            .circuit
            .components
            .iter()
            .find(|c| c.kind == slew_core::Kind::Clock)
            .unwrap()
            .id;
    w.act(Action::Issue([id].into()));
    assert!(counts(&w).1 > rebuilt);
    assert!(!w.rt.elements().iter().any(|el| {
        el.path.contains("/inspector/")
            && (el.path.contains("section-0")
                || el
                    .text
                    .as_deref()
                    .is_some_and(|s| s.starts_with("Signal: ")))
    }));
    let wire_id =
        w.rt.state
            .m
            .editor
            .session
            .circuit
            .wires
            .iter()
            .find(|wire| {
                w.rt.state
                    .m
                    .editor
                    .simulation
                    .view
                    .wires
                    .contains_key(&wire.id)
            })
            .unwrap()
            .id;
    w.act(Action::Issue([wire_id].into()));
    let snapshot = w.rt.state.revision;
    let misses = counts(&w).1;
    w.until(|s| s.revision > snapshot);
    assert!(counts(&w).1 > misses);
    let signal = &w.rt.state.m.editor.simulation.view.wires[&wire_id];
    let expected = format!("Signal: {} · {}", signal.text, signal.binary);
    assert!(
        w.rt.elements()
            .iter()
            .any(|el| el.path.contains("/inspector/")
                && el.text.as_deref() == Some(expected.as_str()))
    );
    w.rt.update(|s, _| s.m.settings.language = Language::SimplifiedChinese);
    w.frame(None);
    assert!(w.rt.a11y_json().contains("设置"));
    assert!(w.rt.stale_memo_reuses().is_empty());
    w.close();
}

#[test]
fn dismiss_cancels_hover_and_file_menu_keeps_native_workflows() {
    let mut w = TestWindow::new(0);
    w.click("menu0");
    let tree = w.rt.a11y_json();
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
        assert!(tree.contains(label), "{label}");
    }
    for label in ["Open .lrs…", "Convert to .lrs…", "Print…"] {
        assert!(!tree.contains(label));
    }
    w.hover_key("menuRow-0-4");
    w.stack(1);
    w.key(Key::Escape, Mods::NONE);
    w.rt.frame(0.250);
    w.stack(0);
    w.rt.update(|s, _| s.m.settings.reduce_motion = true);
    w.click("menu0");
    w.hover_key("menuRow-0-4");
    w.stack(2);
    w.key(Key::Escape, Mods::NONE);
    w.stack(1);
    w.key(Key::Escape, Mods::NONE);
    w.close();
}

#[test]
fn segmented_tabs_keep_arrow_focus_and_footer_controls_do_not_overlap() {
    let mut w = TestWindow::new(0);
    w.rt.update(|_, tx| tx.focus("circuits", true));
    w.frame(None);
    for (key, focus, tab) in [
        (
            Key::Right,
            "components",
            slew_app::workspace::LayoutTab::Components,
        ),
        (
            Key::Left,
            "circuits",
            slew_app::workspace::LayoutTab::Circuits,
        ),
    ] {
        w.key(key, Mods::NONE);
        assert_eq!(w.rt.state.m.layout.tab, tab);
        w.rt.update(|_, tx| assert_eq!(tx.focused(), Some(focus)));
    }
    for key in ["showGrid", "sim3"] {
        let [_, _, width, height] = w.bounds(key);
        assert_eq!((width, height), (20., 20.));
    }
    let grid = w.rt.state.m.settings.show_grid;
    w.rt.update(|_, tx| tx.focus("showGrid", true));
    w.frame(None);
    w.key(Key::Text(" ".into()), Mods::NONE);
    assert_ne!(w.rt.state.m.settings.show_grid, grid);
    for width in [420., 580., 676., 850., 1096., 1280.] {
        w.resize(width, 720.);
        let [x, _, status, _] = w.bounds("status");
        let [left, _, _, _] = w.bounds("zoomLabel");
        let [right, _, button, _] = w.bounds("zoom3");
        assert!(
            status > 20. && x + status <= left && right + button <= width + 1.,
            "{width}"
        );
    }
    w.close();
}
