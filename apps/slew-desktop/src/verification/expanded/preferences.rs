#![forbid(unsafe_code)]
use super::*;
use slew_editor::{ColorScheme, Density, UiScale};

struct Profile(PathBuf);
impl Profile {
    fn new(name: &str) -> Self {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
            "target/test-profiles/{name}-{}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn window(&self) -> TestWindow {
        let mut m = slew_app::WorkspaceState::default();
        let prefs = slew_app::Preferences::at(Some(self.0.join("preferences.json")), &mut m);
        let host = crate::window::Host::new(prefs.initial_window(&m), &[], false);
        let mut w = TestWindow::with_state(State::start(None, None, m, prefs, host));
        w.until(|s| !s.session.loading() && !s.m.editor.simulation.view.awaiting_snapshot);
        w
    }
}
impl Drop for Profile {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl TestWindow {
    fn pref(&mut self, key: &str) {
        self.reveal("settingsList", key);
        self.click(key)
    }
    fn chord(&mut self, k: char) {
        self.key(
            Key::Command(k),
            Mods {
                cmd: true,
                ctrl: true,
                ..Mods::NONE
            },
        );
    }
}

fn check_row_hits(w: &TestWindow, key: &str) {
    let [x, y, width, height] = w.rt.presented(key).unwrap().0;
    for edge in [x + 3., x + width - 3.] {
        let hit =
            w.rt.element_at_with(edge, y + height / 2., rune::Pick::new().interactive(true))
                .unwrap();
        assert_eq!(hit.key(), Some(key));
    }
}

#[test]
fn settings_shell_keeps_close_and_search_in_the_fixed_header() {
    let mut w = TestWindow::new(0);
    for language in Language::ALL {
        w.act(A::Dialog(D::Settings));
        for (viewport, ui_scale, density, theme) in [
            (
                (1280., 800.),
                UiScale::P100,
                Density::Comfortable,
                ThemeMode::Light,
            ),
            (
                (1600., 1000.),
                UiScale::P80,
                Density::Compact,
                ThemeMode::Dark,
            ),
            (
                (720., 480.),
                UiScale::P150,
                Density::Comfortable,
                ThemeMode::Dark,
            ),
        ] {
            w.rt.update(|s, _| {
                s.m.apply_settings(slew_editor::Settings {
                    language,
                    ui_scale,
                    density,
                    theme,
                    reduce_motion: true,
                    ..Default::default()
                });
            });
            w.rt.set_viewport(viewport, 1.);
            w.frame(None);
            let nodes = w.rt.elements();
            let node = |key: &str| {
                nodes
                    .iter()
                    .find(|n| n.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("missing {key}"))
            };
            let dialog = node("dialog");
            assert_eq!(dialog.role, "dialog");
            assert_eq!(
                dialog.label.as_deref(),
                Some(language.translate("Settings"))
            );
            let [x, y, width, height] = dialog.rect;
            assert!(x >= 16. && y >= 20.);
            assert_eq!([2. * x + width, 2. * y + height], [viewport.0, viewport.1]);
            let [left, top, inner, header] = node("settingsHeader").rect;
            let close = node("dismiss");
            let [cx, cy, cw, ch] = close.rect;
            assert_eq!(close.label.as_deref(), Some(language.translate("Close")));
            assert_eq!(close.help, close.label);
            assert!(close.focusable && !close.disabled && !close.inert);
            assert!(nodes.iter().any(|n| n.path.ends_with("/dismiss/caption") && n.text.as_deref() == Some("×")));
            assert_eq!(close.visible, close.rect);
            assert!(cw == ch && cw >= ui::chrome(&w.rt.state).row.max(32.));
            assert!(cy >= top && cy + ch <= top + header && top > y);
            assert_eq!(cx + cw, left + inner);
            let [sx, sy, sw, sh] = node("search").rect;
            assert!(sw == 212. && sx + sw < cx && sy >= top && sy + sh <= top + header);
            let rules: Vec<_> = nodes
                .iter()
                .filter(|n| {
                    n.path.starts_with(&format!("{}/", dialog.path))
                        && n.rect[3] == 1.
                        && n.rect[2] >= inner - 1.
                })
                .collect();
            assert_eq!(rules.len(), 1);
            assert_eq!(rules[0].key.as_deref(), Some("headerRule"));
            assert_eq!(rules[0].fill, ui::chrome(&w.rt.state).separator);
            let [rx, ry, rw, _] = rules[0].rect;
            assert_eq!([rx, rw], [left, inner]);
            let body = node("settingsBody");
            assert!(top + header < ry && ry + 1. < body.rect[1]);
            assert!(body.rect[3] > 0. && body.rect[1] + body.rect[3] < y + height);
            assert!(!body.scroll_axes[1]);
            assert!(node("categories").scroll_axes[1] && node("settingsList").scroll_axes[1]);
            assert!(!nodes.iter().any(|n| n.path.starts_with(&dialog.path) && n.key.as_deref() == Some("footer")));
            check_row_hits(&w, "category0");
            let [rail_x, _, rail_width, _] = node("categories").rect;
            for i in 0..slew_editor::settings::registry::Category::ALL.len() {
                let item = node(&format!("category{i}"));
                assert!(item.focusable && !item.inert);
                assert_eq!([item.rect[0], item.rect[2]], [rail_x, rail_width]);
            }
        }
        w.chord('f');
        assert!(w.rt.state.edit == Some(Edit::Search));
        w.key(Key::Text("Clear recent".into()), Mods::NONE);
        assert!(w.rt.presented("clearRecent").is_some());
        w.click("dismiss");
        assert!(!w.rt.state.blocked());
    }
    w.close();
}

fn disabled(w: &TestWindow, key: &str) -> bool {
    w.rt.elements()
        .iter()
        .find(|n| n.key.as_deref() == Some(key))
        .unwrap()
        .disabled
}

// Use a scaled UI so the two windows produce different card widths under the
// Standard cap. Compare the actual interactive box, including its padding.
fn compact_actions(w: &mut TestWindow, card: &str, keys: &[&str]) {
    let measure = |w: &mut TestWindow, viewport| {
        w.rt.set_viewport(viewport, 1.);
        w.frame(None);
        let t = ui::chrome(&w.rt.state);
        let nodes = w.rt.elements();
        let parent = nodes
            .iter()
            .find(|n| n.path.ends_with(&format!("/settingsList/{card}")))
            .unwrap_or_else(|| panic!("missing {card}"));
        let [left, _, card_width, _] = parent.rect;
        let prefix = format!("{}/", parent.path);
        let widths: Vec<_> = keys
            .iter()
            .map(|&key| {
                let (index, button) = nodes
                    .iter()
                    .enumerate()
                    .find(|(_, n)| n.path.starts_with(&prefix) && n.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("missing {card}/{key}"));
                let caption = nodes
                    .iter()
                    .find(|n| n.parent == Some(index) && n.key.as_deref() == Some("caption"))
                    .unwrap();
                let text = caption.text.as_deref().unwrap();
                let expected =
                    rune::text::measure(text, &[], t.font(rune::tok::type_::LABEL), None).0
                        + 4. * t.gap;
                let [x, _, width, _] = button.rect;
                assert!(button.focusable || button.disabled, "{card}/{key}");
                assert!(
                    (width - expected).abs() < 2.,
                    "{card}/{key}: {width} vs {expected}"
                );
                assert!(
                    x >= left && x + width <= left + card_width + 0.5 && width < 0.65 * card_width,
                    "{card}/{key}: {:?} in {:?}",
                    button.rect,
                    parent.rect
                );
                if matches!(key, "increment" | "decrement") || key.starts_with("default") {
                    assert_ne!(button.label, caption.text);
                }
                width
            })
            .collect();
        (card_width, widths)
    };
    let (narrow, first) = measure(w, (1000., 760.));
    let (wide, second) = measure(w, (1440., 900.));
    assert!(wide > narrow + 100., "{card} {narrow} -> {wide}");
    assert_eq!(first, second, "{card}");
}

#[test]
fn settings_card_actions_keep_intrinsic_hits_in_categories_and_search() {
    use slew_app::dialogs::settings::Confirm;
    use slew_editor::settings::registry::Category;
    let profile = Profile::new("action-bounds");
    let mut w = profile.window();
    w.click("settings");
    let path = format!("/projects/{}/example.lrs", "directory/".repeat(14));
    w.rt.update(|s, _| {
        s.m.settings.ui_scale = UiScale::P150;
        s.m.settings.reduce_motion = true;
        s.m.host.libraries.directories = vec![path.clone()];
        s.m.host.config_error = Some("Cannot read the configuration file.".into());
        s.panels.settings.layout = Some(Default::default());
    });
    let show = |w: &mut TestWindow, category, query: &str| {
        w.rt.update(|s, _| {
            s.panels.settings.set_category(category);
            s.panels.settings.search(query);
        });
    };
    show(&mut w, Category::Workspace, "");
    compact_actions(&mut w, "recent", &["clearRecent"]);
    assert!(disabled(&w, "clearRecent"));
    show(&mut w, Category::Files, "");
    compact_actions(&mut w, "recovery", &["clearRecovery"]);
    assert!(disabled(&w, "clearRecovery"));
    autosave(&mut w);
    w.rt.update(|s, _| s.m.recent = vec![path.clone()]);
    for language in Language::ALL {
        w.rt.update(|s, _| s.m.settings.language = language);
        let query = |text| match language {
            Language::English => "",
            Language::SimplifiedChinese => language.translate(text),
        };
        show(&mut w, Category::Advanced, query("Workspace layout"));
        compact_actions(&mut w, "workspaceLayout", &["resetLayout", "undoLayout"]);
        w.rt.set_viewport((720., 480.), 1.);
        w.reveal("settingsList", "workspaceLayout");
        let [x, y, width, height] = w.rt.presented("workspaceLayout").unwrap().0;
        for key in ["resetLayout", "undoLayout"] {
            let [left, top, button_w, button_h] = w.rt.presented(key).unwrap().0;
            assert!(x < left && left + button_w < x + width);
            assert!(y < top && top + button_h < y + height);
            check_row_hits(&w, key);
        }
        compact_actions(&mut w, "configError", &["retry"]);
        show(&mut w, Category::Advanced, query("Configuration"));
        compact_actions(
            &mut w,
            "configuration",
            &[
                "copy",
                "importSettings",
                "exportSettings",
                "restoreSettings",
            ],
        );
        show(
            &mut w,
            Category::Advanced,
            query("Plugin fallback directory"),
        );
        compact_actions(
            &mut w,
            "pluginFallback",
            &["chooseFallback", "clearFallback"],
        );
        assert!(disabled(&w, "clearFallback"));
        show(&mut w, Category::Libraries, query("Add Directory…"));
        compact_actions(&mut w, "libraryPaths", &["copy", "remove", "addLibraryDir"]);
        show(&mut w, Category::Workspace, query("Clear recent"));
        compact_actions(&mut w, "recent", &["clearRecent"]);
        assert!(!disabled(&w, "clearRecent"));
        let nodes = w.rt.elements();
        let entry = nodes
            .iter()
            .find(|n| n.key.as_deref() == Some("recent0"))
            .unwrap();
        let card = &nodes[entry.parent.unwrap()];
        assert_eq!(entry.help.as_ref(), Some(&path));
        assert!(entry.focusable && !entry.inert && !entry.disabled);
        assert_eq!(entry.rect[2], card.rect[2] - card.inset[0] - card.inset[2]);
        w.reveal("settingsList", "recent0");
        check_row_hits(&w, "recent0");
        for (category, card, key, label, confirm) in [
            (
                Category::Shortcuts,
                "shortcutActions",
                "restoreBindings",
                "Reset all shortcuts",
                Confirm::Shortcuts,
            ),
            (
                Category::Advanced,
                "configuration",
                "restoreSettings",
                "Reset all settings",
                Confirm::Defaults,
            ),
            (
                Category::Files,
                "recovery",
                "clearRecovery",
                "Clear recovery",
                Confirm::Recovery,
            ),
        ] {
            show(&mut w, category, query(label));
            compact_actions(&mut w, card, &[key]);
            assert!(!disabled(&w, key), "{key}");
            w.pref(key);
            assert!(w.rt.state.panels.settings.confirm == Some(confirm));
            compact_actions(&mut w, card, &["keepSettings", "confirmSettings"]);
            assert!(
                w.rt.elements()
                    .iter()
                    .any(|n| n.key.as_deref() == Some("confirmSettings")
                        && n.label.as_deref() == Some(language.translate(label)))
            );
            w.key(Key::Escape, Mods::NONE);
            assert!(w.rt.state.panels.settings.confirm.is_none());
            assert_eq!(w.rt.state.panels.settings.query, query(label));
        }
    }
    w.rt.update(|s, _| s.m.settings.language = Language::English);
    show(&mut w, Category::Simulation, "");
    compact_actions(
        &mut w,
        "simulation.tick_hz",
        &["decrement", "increment", "preset1"],
    );
    show(&mut w, Category::Appearance, "");
    compact_actions(
        &mut w,
        "appearance.custom_colors",
        &["resetColors", "reset-accent"],
    );
    let index = slew_editor::settings::registry::REGISTRY
        .iter()
        .position(|e| e.key == "appearance.ui_scale")
        .unwrap();
    compact_actions(&mut w, "appearance.ui_scale", &[&format!("default{index}")]);
    let [_, _, palette, _] = w.rt.presented("paletteRow0").unwrap().0;
    for scheme in ColorScheme::ALL {
        let [_, _, tile, _] =
            w.rt.presented(&format!("scheme{}", scheme.name()))
                .unwrap()
                .0;
        assert!(tile <= palette / 3. + 1.);
    }
    w.click("dismiss");
    w.close();
}

#[test]
fn settings_checkboxes_stay_square_and_toggle_from_labels() {
    use slew_editor::settings::registry::REGISTRY;
    let mut w = TestWindow::new(0);
    w.click("settings");
    w.click("category3");
    let i = REGISTRY
        .iter()
        .position(|e| e.key == "editor.show_grid")
        .unwrap();
    for key in [
        format!("toggle{i}"),
        "bold".into(),
        "italic".into(),
        "automaticTicks".into(),
    ] {
        if key == "automaticTicks" {
            w.click("category5");
        }
        w.reveal("settingsList", &key);
        let ([_, _, width, height], _) = w.rt.presented(&key).unwrap();
        assert_eq!((width, height), (20., 20.), "{key}");
        if key == format!("toggle{i}") {
            let reset = format!("default{i}");
            assert!(w.rt.presented(&reset).is_none());
            let ([left, top, card_width, card_height], _) =
                w.rt.presented("editor.show_grid").unwrap();
            let (x, y) = w.rt.find(&key).unwrap();
            assert!(x > left + card_width * 0.8);
            assert!((y - top - card_height / 2.).abs() <= 1.);
            w.click(&key);
            assert!(!w.rt.state.m.settings.show_grid);
            w.click(&reset);
            assert!(w.rt.state.m.settings.show_grid);
            assert!(w.rt.presented(&reset).is_none());
        }
        if key == "bold" {
            let initial = w.rt.state.m.settings.default_font_bold;
            w.click("boldRow/caption");
            assert_ne!(w.rt.state.m.settings.default_font_bold, initial);
            w.click("bold");
            assert_eq!(w.rt.state.m.settings.default_font_bold, initial);
        }
    }
    w.click("dismiss");
    w.close();
}

#[test]
fn settings_colors_and_metrics() {
    let mut w = TestWindow::new(0);
    w.click("settings");
    w.click("category2");
    for scheme in ColorScheme::ALL {
        w.pref(&format!("scheme{}", scheme.name()));
        assert_eq!(w.rt.state.m.settings.color_scheme, scheme);
        let p = slew_editor::ResolvedTheme::from(&w.rt.state.m.settings);
        assert_eq!(p.palette.mode, ThemeMode::Light);
    }
    w.pref("schemeDefault");
    w.pref("accent2");
    assert_eq!(w.rt.state.m.settings.accent, slew_editor::Accent::Teal);
    w.reveal("settingsList", "theme-canvas");
    w.replace("theme-canvas", "#123456");
    w.key(Key::Enter, Mods::NONE);
    assert_eq!(
        w.rt.state.m.settings.custom_colors.light.canvas,
        Some([18, 52, 86])
    );
    w.pref("dark");
    w.pref("pick-signal_high");
    w.reveal("settingsList", "signal_high-0");
    let ([x, y, width, _], _) = w.rt.presented("signal_high-0").unwrap();
    w.rt.pointer_down(x + 10., y + 8.);
    w.rt.pointer_move(x + width - 2., y + 8.);
    w.frame(None);
    assert_eq!(
        w.rt.state
            .m
            .display_settings()
            .custom_colors
            .dark
            .signal_high
            .unwrap()[0],
        255
    );
    assert_eq!(w.rt.state.m.settings.custom_colors.dark.signal_high, None);
    w.rt.pointer_up(x + width - 2., y + 8.);
    w.frame(None);
    assert_eq!(
        w.rt.state
            .m
            .settings
            .custom_colors
            .dark
            .signal_high
            .unwrap()[0],
        255
    );
    w.pref("reset-signal_high");
    assert_eq!(w.rt.state.m.settings.custom_colors.dark.signal_high, None);
    w.reveal("settingsList", "theme-accent");
    w.replace("theme-accent", "BDFACE");
    w.key(Key::Enter, Mods::NONE);
    assert_eq!(
        w.rt.state.m.settings.custom_colors.dark.accent,
        Some([189, 250, 206])
    );
    w.pref("resetColors");
    assert_eq!(w.rt.state.m.settings.custom_colors.dark, Default::default());
    assert_eq!(
        w.rt.state.m.settings.custom_colors.light.canvas,
        Some([18, 52, 86])
    );
    let metrics = |w: &TestWindow| {
        [
            w.rt.presented("menubar").unwrap().0[3],
            w.rt.presented("sidebar").unwrap().0[2],
            w.rt.presented("menu1").unwrap().0[3],
        ]
    };
    let normal = metrics(&w);
    w.pref("density1");
    assert_eq!(w.rt.state.m.settings.density, Density::Compact);
    let compact = metrics(&w);
    assert!(compact.iter().zip(normal).all(|(x, y)| *x < y));
    w.pref("scale125");
    assert_eq!(w.rt.state.m.settings.ui_scale, UiScale::P125);
    assert!(metrics(&w).iter().zip(compact).all(|(x, y)| *x > y));
    w.click("category0");
    w.pref("zh-CN");
    assert_eq!(w.rt.state.m.language(), Language::SimplifiedChinese);
    w.pref("en");
    let general = w.rt.state.panels.settings.category;
    w.key(Key::Down, Mods::NONE);
    assert_ne!(w.rt.state.panels.settings.category, general);
    w.key(Key::Up, Mods::NONE);
    assert_eq!(w.rt.state.panels.settings.category, general);
    w.chord('f');
    assert!(w.rt.state.edit == Some(Edit::Search));
    w.key(Key::Text("zznonexistent".into()), Mods::NONE);
    assert_eq!(w.rt.state.panels.settings.query, "zznonexistent");
    assert!(w.rt.presented("noResults").is_some());
    w.key(Key::Escape, Mods::NONE);
    assert!(w.rt.state.panels.settings.query.is_empty());
    w.click("dismiss");
    w.close();
}
#[test]
fn shortcut_conflicts() {
    let mut w = TestWindow::new(0);
    w.rt.update(|s, _| {
        s.m.settings.ui_scale = UiScale::P150;
        s.m.settings.reduce_motion = true;
    });
    w.click("settings");
    w.click("category4");
    w.visible_in("settingsList", "restoreBindings");
    w.click("restoreBindings");
    w.click("keepSettings");
    let default = w.rt.state.m.settings.shortcuts;
    let conflict = |w: &mut TestWindow| {
        w.pref("record-file.save");
        w.chord('n');
        assert!(w.rt.presented("conflict").is_some());
    };
    conflict(&mut w);
    compact_actions(
        &mut w,
        "bind-file.save",
        &["cancelCapture", "swap", "reassign", "jump"],
    );
    w.click("cancelCapture");
    assert_eq!(w.rt.state.m.settings.shortcuts, default);
    conflict(&mut w);
    w.click("jump");
    w.visible_in("settingsList", "bind-file.new");
    assert_eq!(w.rt.state.panels.settings.bindings.highlight, Some(C::New));
    conflict(&mut w);
    w.click("swap");
    assert_eq!(
        w.rt.state.m.settings.shortcuts,
        default.swapped(C::Save, C::New).unwrap()
    );
    compact_actions(
        &mut w,
        "bind-file.save",
        &["record-file.save", "restore-file.save"],
    );
    w.pref("restore-file.save");
    w.click("swap");
    assert_eq!(w.rt.state.m.settings.shortcuts, default);
    conflict(&mut w);
    w.click("reassign");
    assert_eq!(w.rt.state.panels.settings.bindings.capture, Some(C::New));
    w.chord('j');
    let keys = w.rt.state.m.settings.shortcuts;
    assert_eq!(keys.get(C::Save), default.get(C::New));
    assert_eq!(keys.get(C::New).label(false), "Ctrl+J");
    w.pref("restore-file.save");
    w.pref("restore-file.new");
    assert_eq!(w.rt.state.m.settings.shortcuts, default);
    w.click("dismiss");
    w.close();
}
#[test]
fn settings_actions_are_searchable_in_their_own_cards() {
    let mut w = TestWindow::new(0);
    w.click("settings");
    let nodes = w.rt.elements();
    let tabs = nodes.iter().filter(|n| {
        n.path
            .rsplit_once('/')
            .is_some_and(|(parent, _)| parent.ends_with("/categories"))
    });
    assert_eq!(
        tabs.count(),
        slew_editor::settings::registry::Category::ALL.len()
    );
    for (query, card, action) in [
        ("Reset workspace layout", "workspaceLayout", "resetLayout"),
        ("Reset all settings", "configuration", "restoreSettings"),
        ("Import settings…", "configuration", "importSettings"),
        ("Export settings…", "configuration", "exportSettings"),
        ("Clear recovery", "recovery", "clearRecovery"),
        ("Reset all shortcuts", "shortcutActions", "restoreBindings"),
    ] {
        w.replace("search", Language::SimplifiedChinese.translate(query));
        w.visible_in("settingsList", action);
        assert!(
            w.rt.elements()
                .iter()
                .any(|n| n.path.contains(&format!("/settingsList/{card}/"))
                    && n.key.as_deref() == Some(action))
        );
    }
    w.click("restoreBindings");
    w.click("confirmSettings");
    assert!(w.rt.state.panels.settings.confirm.is_none());
    w.click("dismiss");
    w.close();
}

#[test]
fn plugin_repositories_are_host_only_searchable_and_validated() {
    use slew_editor::settings::registry::Category;
    let profile = Profile::new("plugin-repositories");
    let mut w = profile.window();
    let clipboard = rune::clipboard::memory();
    w.rt.use_clipboard(&clipboard);
    w.click("settings");
    w.rt.update(|s, _| {
        s.m.settings.ui_scale = UiScale::P150;
        s.m.settings.reduce_motion = true;
        s.panels.settings.set_category(Category::Libraries);
    });
    let card = "libraries.repositories";
    let official = "Zebraine/slew-plugins";
    let custom = "maker/test-tools@v1.0";
    compact_actions(&mut w, card, &["addRepository", "resetRepositories"]);
    assert_eq!(w.rt.state.m.host.libraries.repositories, [official]);
    assert!(disabled(&w, "resetRepositories"));
    assert!(w.rt.presented("addOfficialRepository").is_none());
    w.pref("copyRepository");
    assert_eq!(
        clipboard.text().as_deref().map(String::as_str),
        Some(official)
    );
    for language in Language::ALL {
        w.rt.update(|s, _| s.m.settings.language = language);
        for q in [card, "plugin repositories", "插件仓库"] {
            w.replace("search", q);
            compact_actions(
                &mut w,
                card,
                &[
                    "copyRepository",
                    "removeRepository",
                    "addRepository",
                    "resetRepositories",
                ],
            );
        }
        for (reference, error) in [
            (
                "http://bad.test/index",
                "Enter owner/repo, owner/repo@tag or an HTTPS manifest URL.",
            ),
            (
                "https://github.com/Zebraine/slew-plugins/releases/latest/download/slew-plugins.json",
                "This repository is already saved.",
            ),
        ] {
            w.replace("newRepository", reference);
            w.click("addRepository");
            assert!(w.rt.a11y_json().contains(language.translate(error)));
            assert_eq!(w.rt.state.m.host.libraries.repositories, [official]);
        }
    }
    w.replace("newRepository", custom);
    w.key(Key::Enter, Mods::NONE);
    assert_eq!(w.rt.state.m.host.libraries.repositories, [official, custom]);
    assert!(!disabled(&w, "resetRepositories"));
    assert!(w.rt.state.panels.settings.repository.is_empty());
    w.pref("removeRepository");
    assert_eq!(w.rt.state.m.host.libraries.repositories, [custom]);
    assert!(!disabled(&w, "resetRepositories"));
    w.pref("resetRepositories");
    assert_eq!(w.rt.state.m.host.libraries.repositories, [official]);
    assert!(disabled(&w, "resetRepositories"));
    w.pref("removeRepository");
    assert!(w.rt.state.m.host.libraries.repositories.is_empty());
    assert!(!disabled(&w, "resetRepositories"));
    w.pref("resetRepositories");
    w.rt.update(|s, _| {
        s.m.host
            .libraries
            .repositories
            .extend((1..15).map(|i| format!("owner/repo{i}")))
    });
    w.replace("newRepository", "https://plugins.test/slew-plugins.json");
    w.click("addRepository");
    w.replace("newRepository", custom);
    w.click("addRepository");
    assert!(w.rt.a11y_json().contains(
        Language::SimplifiedChinese.translate("You can save up to 16 plugin repositories.")
    ));
    let saved = w.rt.state.m.host.libraries.repositories.clone();
    assert_eq!(saved.len(), 16);
    w.click("dismiss");
    w.close();
    let mut reopened = profile.window();
    assert_eq!(reopened.rt.state.m.host.libraries.repositories, saved);
    reopened.close();
}

#[test]
fn settings_transfer() {
    let profile = Profile::new("settings");
    let mut w = profile.window();
    w.use_builtin_picker();
    w.click("settings");
    w.click("category2");
    w.pref("dark");
    w.pref("schemeNord");
    let saved = w.rt.state.m.settings.clone();
    w.rt.state
        .m
        .host
        .libraries
        .repositories
        .push("maker/tools".into());
    let path = profile.0.join("export.json");
    w.click("category8");
    w.pref("exportSettings");
    w.picker_ready();
    w.submit_path(&path);
    assert!(matches!(
        w.rt.state.panels.host,
        Some(H::SettingsMessage {
            title: "Settings exported",
            ..
        })
    ));
    let exported = fs::read_to_string(&path).unwrap();
    assert!(!exported.contains("repositories") && !exported.contains("maker/tools"));
    w.rt.state
        .m
        .host
        .libraries
        .repositories
        .push("other/tools".into());
    w.click("dismiss");
    w.click("category2");
    w.pref("light");
    w.click("category8");
    assert_ne!(saved, w.rt.state.m.settings);
    w.pref("importSettings");
    w.picker_ready();
    w.submit_path(&path);
    assert!(matches!(
        w.rt.state.panels.host,
        Some(H::ImportSettings { .. })
    ));
    w.click("import");
    assert!(matches!(
        w.rt.state.panels.host,
        Some(H::SettingsMessage {
            title: "Settings imported",
            ..
        })
    ));
    assert_eq!(w.rt.state.m.settings, saved);
    assert_eq!(
        w.rt.state.m.host.libraries.repositories,
        ["Zebraine/slew-plugins", "maker/tools", "other/tools"]
    );
    w.click("dismiss");
    let data = fs::read_to_string(&path).unwrap();
    for bad in [
        "bad json".to_owned(),
        data.replacen('{', r#"{"unknown":4,"#, 1),
    ] {
        fs::write(&path, bad).unwrap();
        w.pref("importSettings");
        w.picker_ready();
        w.submit_path(&path);
        assert!(matches!(
            w.rt.state.panels.host,
            Some(H::SettingsMessage {
                title: "Settings file error",
                ..
            })
        ));
        w.click("dismiss");
        assert_eq!(w.rt.state.m.settings, saved);
    }
    w.click("dismiss");
    w.close();
}

fn autosave(w: &mut TestWindow) {
    let s = &mut w.rt.state;
    s.m.editor
        .edit_project(CircuitCommand::Add, "Checkpoint".into())
        .unwrap();
    s.m.settings.files.autosave = true;
    s.m.settings.files.autosave_minutes = 1;
    s.sync(Trigger::Workspace);
    assert!(s.doc.dirty);
    let now = Instant::now();
    for sec in [0, 61] {
        s.session.refresh(
            &mut s.m,
            Some(s.session.window()),
            now + Duration::from_secs(sec),
            s.frames,
            s.doc.dirty,
        );
    }
    s.revision = s.session.snapshot_revision();
    assert!(s.m.host.recovery.can_clear(), "{:?}", s.m.host.recovery);
}
#[test]
fn recovery_dismiss_exits_and_preserves_the_pair_for_the_next_window() {
    let profile = Profile::new("recovery-close");
    let dir = profile.0.join("recovery");
    {
        let mut window = profile.window();
        autosave(&mut window);
    }
    let bytes = || ["current.lrs", "current.json"].map(|file| fs::read(dir.join(file)).unwrap());
    let before = bytes();
    let mut w = profile.window();
    w.dialog_shell(&["discard", "recover"]);
    assert!(w.rt.presented("exitHelp").is_some());
    w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("recover")));
    w.key(Key::Escape, Mods::NONE);
    assert!(!w.rt.state.session.closed());
    w.click("dismiss");
    assert!(w.rt.state.session.closed() && w.rt.state.session.loader_stopped());
    assert_eq!(bytes(), before);
    let mut next = profile.window();
    next.click("recover");
    next.until(|s| !s.session.loading());
    assert!(next.rt.state.doc.dirty && next.rt.state.m.project().named("Checkpoint").is_some());
    assert!(next.rt.state.m.host.recovery.owned);
    next.close();
}

#[test]
fn recovery_guards_and_settings_clear() {
    use slew_app::dialogs::host_controls::Stop;
    for recover in [true, false] {
        let profile = Profile::new(if recover { "recover" } else { "discard" });
        let snapshot = profile.0.join("recovery/current.lrs");
        {
            let mut w = profile.window();
            autosave(&mut w);
            assert!(snapshot.is_file());
            // Simulate loss of the session without a user-approved close.
        }
        let mut w = profile.window();
        assert!(matches!(w.rt.state.panels.host, Some(H::Recovery(_))));
        w.key(Key::Escape, Mods::NONE);
        assert!(snapshot.exists() && matches!(w.rt.state.panels.host, Some(H::Recovery(_))));
        assert!(w.rt.state.panels.ring.active == Some(Stop::Respond(R::Recover)));
        if recover {
            w.key(Key::Enter, Mods::NONE);
        } else {
            w.key(
                Key::Tab,
                Mods {
                    shift: true,
                    ..Mods::NONE
                },
            );
            assert!(w.rt.state.panels.ring.active == Some(Stop::Respond(R::Discard)));
            w.key(Key::Enter, Mods::NONE);
            assert!(snapshot.exists() && matches!(w.rt.state.panels.host, Some(H::Recovery(_))));
            w.key(Key::Text(" ".into()), Mods::NONE);
        }
        w.until(|s| !s.session.loading());
        assert_eq!(
            w.rt.state.m.project().named("Checkpoint").is_some(),
            recover
        );
        assert_eq!(w.rt.state.doc.dirty, recover);
        if !recover {
            assert!(!snapshot.exists());
        }
        w.close();
    }
    let profile = Profile::new("refresh");
    {
        let mut w = profile.window();
        autosave(&mut w);
        w.click("settings");
        w.click("category2");
        fs::remove_file(profile.0.join("recovery/current.lrs")).unwrap();
        w.replace("search", "recovery snapshot");
        assert!(w.rt.state.recovery_settings_open());
        assert!(!matches!(
            w.rt.state.m.host.recovery.state,
            slew_editor::SnapshotState::Available { .. }
        ));
        w.click("dismiss");
        w.close();
    }
    let profile = Profile::new("clear");
    let mut w = profile.window();
    autosave(&mut w);
    w.click("settings");
    w.click("category7");
    w.reveal("settingsList", "recovery");
    w.visible_in("settingsList", "recovery");
    w.pref("clearRecovery");
    w.pref("keepSettings");
    assert!(w.rt.state.m.host.recovery.can_clear());
    w.pref("clearRecovery");
    w.pref("confirmSettings");
    assert!(!w.rt.state.m.host.recovery.can_clear());
    assert!(!profile.0.join("recovery/current.lrs").exists());
    assert!(!w.rt.state.m.settings.files.autosave);
    w.click("dismiss");
    w.close();
}

#[test]
fn layout_reset_preserves_the_window_and_panels_for_undo_and_reopen() {
    let profile = Profile::new("layout");
    let mut w = profile.window();
    let saved = slew_app::WindowState {
        width: 988.,
        height: 655.,
        maximized: true,
        ..Default::default()
    };
    w.rt.state.host.current = saved;
    w.rt.state.shell.layout = Some(slew_app::workspace::WorkspaceLayout {
        sidebar_width: 353.,
        split: 0.61,
        ..Default::default()
    });
    w.rt.state.sync(Trigger::Workspace);
    let panels = w.rt.state.m.layout;
    w.rt.set_viewport((620., 584.), 1.);
    w.frame(None);
    w.click("settings");
    w.click("category2");
    let category = w.rt.state.panels.settings.category;
    w.chord('f');
    w.key(
        Key::Text(
            Language::SimplifiedChinese
                .translate("Plugin fallback directory")
                .into(),
        ),
        Mods::NONE,
    );
    w.visible_in("settingsList", "pluginFallback");
    w.key(Key::Escape, Mods::NONE);
    assert!(w.rt.state.panels.settings.query.is_empty());
    assert_eq!(w.rt.state.panels.settings.category, category);
    w.replace("search", "interface scale");
    use slew_editor::settings::registry::{Control, REGISTRY};
    let i = REGISTRY
        .iter()
        .position(|e| matches!(e.control, Control::Scale))
        .unwrap();
    let control = format!("settingChoice{i}");
    w.pref(&control);
    assert!(w.rt.state.popup.is_some());
    w.click_at(8., 8.);
    assert!(w.rt.state.popup.is_none() && w.rt.state.blocked());
    w.pref(&control);
    w.key(Key::End, Mods::NONE);
    w.key(Key::Escape, Mods::NONE);
    assert!(w.rt.state.popup.is_none() && w.rt.state.blocked());
    assert_eq!(w.rt.state.m.settings.ui_scale.percent(), 100);
    w.pref(&control);
    w.key(Key::Home, Mods::NONE);
    w.key(Key::Enter, Mods::NONE);
    assert_eq!(w.rt.state.m.settings.ui_scale.percent(), 80);
    w.replace("search", "reset workspace layout");
    w.reveal("settingsList", "resetLayout");
    w.click("resetLayout");
    assert_eq!(w.rt.state.session.window(), Default::default());
    assert_eq!(w.rt.state.m.layout, Default::default());
    w.click("undoLayout");
    assert_eq!(w.rt.state.session.window(), saved);
    assert_eq!(w.rt.state.m.layout, panels);
    w.click("dismiss");
    w.close();
    drop(w);
    let mut w = profile.window();
    assert_eq!(w.rt.state.session.window(), saved);
    assert_eq!(w.rt.state.m.layout, panels);
    w.close();
}

#[test]
fn filtered_controls_keep_keyboard_focus_and_config_copy_is_local() {
    use slew_editor::MaxFrameRate::*;
    let profile = Profile::new("filtered-focus");
    let mut w = profile.window();
    let clipboard = rune::clipboard::memory();
    w.rt.use_clipboard(&clipboard);
    w.rt.state.m.editor.simulation.view.enabled = false;
    w.chord('i');
    assert!(!w.rt.state.m.editor.simulation.view.enabled);
    assert!(w.rt.state.m.editor.simulation.actions.is_empty());
    w.click("settings");
    let tick = w.rt.state.m.settings.tick_hz;
    let rev = w.rt.state.m.editor.session.revision();
    w.replace("search", "max frame rate");
    w.key(Key::Tab, Mods::NONE);
    for (key, rate) in [(Key::Left, Hz60), (Key::Right, Hz120), (Key::Right, Vsync)] {
        w.key(key, Mods::NONE);
        let m = &w.rt.state.m;
        assert_eq!(m.settings.max_frame_rate, rate);
        assert_eq!(m.settings.tick_hz, tick);
        assert_eq!(m.editor.session.revision(), rev);
        assert!(m.editor.simulation.actions.is_empty());
    }
    w.replace("search", "dark artwork outlines");
    w.key(Key::Tab, Mods::NONE);
    let initial = w.rt.state.m.settings.dark_artwork_contrast;
    for expected in [!initial, initial] {
        w.key(Key::Text(" ".into()), Mods::NONE);
        assert_eq!(w.rt.state.m.settings.dark_artwork_contrast, expected);
    }
    w.replace("search", "configuration");
    w.pref("copy");
    let path = w.rt.state.m.host.config_path.as_ref().unwrap();
    assert_eq!(clipboard.text().as_deref(), Some(path));
    assert_eq!(w.rt.state.panels.settings.copied.as_ref(), Some(path));
    for term in [
        "plugins.wasm_engine",
        "simulation.mode",
        "Simulation mode",
        "Event propagation",
        "仿真模式",
    ] {
        w.replace("search", term);
        assert!(w.rt.presented("automaticTicks").is_none());
        assert!(w.rt.presented("noResults").is_some(), "{term}");
    }
    w.replace("search", "自动时钟");
    assert!(w.rt.a11y_json().contains("No clock in this circuit"));
    assert!(w.rt.presented("rate").is_some());
    w.pref("automaticTicks");
    assert!(!w.rt.state.m.editor.simulation.view.automatic_ticks);
    w.click("dismiss");
    w.close();
}

#[test]
fn damaged_recovery_requires_explicit_discard() {
    let profile = Profile::new("damaged");
    let snapshot = profile.0.join("recovery/current.lrs");
    {
        let mut w = profile.window();
        autosave(&mut w);
    }
    fs::write(&snapshot, b"damaged").unwrap();
    let mut w = profile.window();
    let clipboard = rune::clipboard::memory();
    w.rt.use_clipboard(&clipboard);
    w.dialog_shell(&["discard"]);
    w.compact_dialog_action("copyDetails");
    w.rt.update(|_, tx| assert_eq!(tx.focused(), Some("copyDetails")));
    for k in [Key::Escape, Key::Escape, Key::Enter] {
        w.key(k, Mods::NONE);
        assert!(matches!(w.rt.state.panels.host, Some(H::Recovery(_))));
        assert!(snapshot.is_file());
    }
    w.key(Key::Right, Mods::NONE);
    w.key(Key::Text(" ".into()), Mods::NONE);
    assert!(!snapshot.is_file());
    assert!(!w.rt.state.blocked());
    w.close();
}

#[test]
fn installed_fonts_in_settings_and_inspector() {
    use slew_editor::settings::registry::REGISTRY;
    let profile = Profile::new("fonts");
    let mut w = profile.window();
    let i = REGISTRY
        .iter()
        .position(|e| e.key == "editor.default_font_family")
        .unwrap();
    let families = w.rt.state.fonts.families();
    w.click("settings");
    w.click("category3");
    let open = format!("settingChoice{i}");
    w.pref(&open);
    let count = w.rt.state.popup.as_ref().unwrap().levels[0].items.len();
    assert!(count > 1);
    let last = format!("menuRow-0-{}", count - 1);
    if count > 24 {
        assert!(w.rt.presented(&last).is_none());
    }
    w.key(Key::End, Mods::NONE);
    if count > 12 {
        w.visible_in("menuChoices", &last);
    }
    w.click(&last);
    let chosen =
        w.rt.state
            .m
            .settings
            .default_font_family
            .family()
            .to_owned();
    assert!(families.contains(&chosen));
    w.pref(&format!("default{i}"));
    assert_eq!(
        w.rt.state.m.settings.default_font_family,
        slew_editor::FontPreset::Dialog
    );
    w.pref(&open);
    w.click("menuRow-0-1");
    let first =
        w.rt.state
            .m
            .settings
            .default_font_family
            .family()
            .to_owned();
    assert!(families.contains(&first));
    w.click("dismiss");
    w.act(A::Tool(Tool::Place(Kind::Text)));
    assert_eq!(w.rt.state.m.editor.template.font.family, first);
    w.rt.update(|s, _| {
        s.m.editor.place(Point::new(150, 150));
        s.m.editor.set_tool(Tool::Select);
    });
    let id = w.rt.state.m.editor.session.circuit.components[0].id;
    w.act(A::Issue([id].into()));
    let slot = Form::build(&w.rt.state.m)
        .rows
        .into_iter()
        .find_map(|r| match r {
            Row::Field(index, _, Control::FontFamily(name)) if name == first => Some(index),
            _ => None,
        })
        .unwrap();
    w.reveal_and_click(&format!("choice{slot}"));
    w.key(Key::End, Mods::NONE);
    w.key(Key::Enter, Mods::NONE);
    assert_eq!(Form::target(&w.rt.state.m).unwrap().font.family, chosen);
    w.act(A::Command(C::Undo));
    assert_eq!(Form::target(&w.rt.state.m).unwrap().font.family, first);
    w.close();
}

#[test]
fn native_picker_setting_persists_and_unavailable_portal_resumes_builtin() {
    use slew_editor::FileDialogMode;
    let profile = Profile::new("native-setting");
    let mut w = profile.window();
    assert_eq!(
        w.rt.state.m.settings.files.file_dialog,
        FileDialogMode::System
    );
    w.act(A::File(F::Open));
    assert!(w.rt.file_dialog().is_some());
    assert!(w.rt.presented("filename").is_none());
    w.rt.refuse_file_dialog("No session portal");
    w.picker_ready();
    assert!(w.rt.file_dialog().is_none());
    assert!(w.rt.presented("filename").is_some());
    w.click("cancel");
    w.click("settings");
    w.click("category7");
    w.pref("builtIn");
    assert_eq!(
        w.rt.state.m.settings.files.file_dialog,
        FileDialogMode::BuiltIn
    );
    w.click("dismiss");
    w.close();
    drop(w);

    let mut w = profile.window();
    assert_eq!(
        w.rt.state.m.settings.files.file_dialog,
        FileDialogMode::BuiltIn
    );
    w.act(A::File(F::Open));
    w.picker_ready();
    assert!(w.rt.file_dialog().is_none());
    w.click("cancel");
    w.click("settings");
    w.click("category7");
    w.pref("system");
    w.click("dismiss");
    assert_eq!(
        w.rt.state.m.settings.files.file_dialog,
        FileDialogMode::System
    );
    w.act(A::File(F::Open));
    assert!(w.rt.file_dialog().is_some());
    w.rt.resolve_file_dialog(None).unwrap();
    w.until(|s| !s.native_dialog_active());
    w.close();
}

#[test]
fn frequency_presets_stay_inside_settings_dialog_and_scroll_with_bar() {
    let mut w = TestWindow::new(0);
    w.click("settings");
    w.click("category5");
    w.frame(None);
    let ([dx, _, dw, _], _) = w.rt.presented("dialog").unwrap();
    let ([cx, _, cw, _], _) = w.rt.presented("simulation.tick_hz").unwrap();
    let ([px, py, pw, ph], _) = w.rt.presented("presets").unwrap();
    assert!(px >= cx && px + pw <= cx + cw + 0.5);
    assert!(cx + cw <= dx + dw + 0.5);
    assert!(
        w.rt.state.shell.presets_scroll[1] > 50.,
        "expected horizontal overflow on presets, got {:?}",
        w.rt.state.shell.presets_scroll
    );
    let ([bx, by, bw, bh], _) = w.rt.presented("presetsScrollbar").unwrap();
    assert!(bx >= cx && bx + bw <= cx + cw + 0.5);
    assert!(by >= py + ph - 0.5);
    let ([tx0, _, tw0, _], _) = w.rt.presented("presetsScrollbar/track/thumb").unwrap();
    assert!(tw0 > 10. && tw0 < bw);

    // The last two choices are the fastest fixed rate and Unlimited.
    w.rt.pointer_down(bx + 12., by + bh * 0.5);
    w.rt.pointer_move(bx + bw - 2., by + bh * 0.5);
    w.frame(None);
    w.rt.pointer_up(bx + bw - 2., by + bh * 0.5);
    w.frame(None);
    let ([tx1, _, _, _], _) = w.rt.presented("presetsScrollbar/track/thumb").unwrap();
    assert!(tx1 > tx0 + 40., "thumb should move right: {tx0} -> {tx1}");
    assert!(w.rt.state.shell.presets_scroll[0] > 50.);
    let ([lx, _, lw, _], _) = w.rt.presented("preset32768").unwrap();
    assert!(lx >= px - 1. && lx + lw <= px + pw + 1.);
    w.click("preset32768");
    assert_eq!(w.rt.state.m.settings.tick_hz.get(), 32768);
    let ([ux, _, uw, _], _) = w.rt.presented("presetUnlimited").unwrap();
    assert!(ux >= lx + lw && ux + uw <= px + pw + 1.);
    w.click("presetUnlimited");
    assert!(w.rt.state.m.settings.tick_hz.is_unlimited());

    // Drag back to the left edge from the thumb and select 1 Hz.
    let ([bx, by, bw, bh], _) = w.rt.presented("presetsScrollbar").unwrap();
    w.rt.pointer_down(bx + bw - 8., by + bh * 0.5);
    w.rt.pointer_move(bx + 2., by + bh * 0.5);
    w.frame(None);
    w.rt.pointer_up(bx + 2., by + bh * 0.5);
    w.frame(None);
    assert!(
        w.rt.state.shell.presets_scroll[0] < 1.,
        "expected scroll near 0, got {:?}",
        w.rt.state.shell.presets_scroll
    );
    w.click("preset1");
    assert_eq!(w.rt.state.m.settings.tick_hz.get(), 1);
    w.click("rate/decrement");
    assert!(w.rt.state.m.settings.tick_hz.is_unlimited());
    w.click("rate/increment");
    assert_eq!(w.rt.state.m.settings.tick_hz.get(), 1);
    let i = slew_editor::settings::registry::REGISTRY
        .iter()
        .position(|e| e.key == "simulation.tick_hz")
        .unwrap();
    w.replace(&format!("number{i}"), "0");
    w.key(Key::Enter, Mods::NONE);
    assert!(w.rt.state.m.settings.tick_hz.is_unlimited());
    w.click("dismiss");
    w.close();
}
