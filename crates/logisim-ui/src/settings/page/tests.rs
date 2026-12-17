use super::*;
use crate::tests::support::widgets::frame_at_size;

fn tap(ctx: &Context, size: egui::Vec2, app: &mut Workspace, pos: egui::Pos2) {
    use egui::{Event, PointerButton};
    for pressed in [true, false] {
        frame_at_size(
            ctx,
            app,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    pressed,
                    button: PointerButton::Primary,
                    modifiers: Modifiers::NONE,
                },
            ],
            size,
        );
    }
}

#[test]
fn backup_search_toggle_and_resets_work_in_both_files_layouts() {
    let entry = REGISTRY
        .iter()
        .find(|e| e.key == "files.backup_before_save")
        .unwrap();
    for language in Language::ALL {
        let t = |key| crate::i18n::with_language(language, || tr(key));
        for size in [vec2(720., 480.), vec2(1200., 820.)] {
            let ctx = Context::default();
            crate::configure(&ctx);
            let mut app = Workspace {
                settings_open: true,
                ..Default::default()
            };
            app.set_language(language);
            app.settings_page.select(Category::Files);
            app.preferences.files.autosave = false;
            let render = |app: &mut Workspace| {
                for _ in 0..2 {
                    frame_at_size(&ctx, app, vec![], size);
                }
                frame_at_size(&ctx, app, vec![], size)
            };
            for query in ["backup", entry.key, t(entry.label)] {
                app.settings_page.query = query.into();
                let labels = render(&mut app);
                let at = |text| labels.iter().rev().find(|(s, _)| s == text).unwrap().1;
                let bounds = ctx
                    .memory(|m| m.area_rect(Id::unique("settings-window")))
                    .unwrap();
                let help = at(t(entry.help));
                let toggle = at(t("Off"));
                assert!(bounds.contains_rect(at(t(entry.label))) && bounds.contains_rect(help));
                assert!(help.right() < toggle.left() && bounds.contains_rect(toggle));
                tap(&ctx, size, &mut app, toggle.center());
                assert!(app.preferences().files.backup_before_save);
                let labels = render(&mut app);
                let on = labels.iter().rev().find(|(s, _)| s == t("On")).unwrap().1;
                tap(
                    &ctx,
                    size,
                    &mut app,
                    egui::pos2(bounds.right() - 36., on.center().y),
                );
                assert!(!app.preferences().files.backup_before_save);
                assert!(!app.preferences().files.autosave);
            }
            app.preferences.files.backup_before_save = true;
            app.settings_page.select(Category::Advanced);
            for button in ["Reset all", "Confirm reset"] {
                let labels = render(&mut app);
                let position = labels
                    .iter()
                    .rev()
                    .find(|(s, _)| s == t(button))
                    .unwrap()
                    .1
                    .center();
                tap(&ctx, size, &mut app, position);
            }
            assert_eq!(app.preferences().files, FileSettings::default());
            assert!(
                !app.document.dirty && !app.editor.can_undo() && app.take_file_actions().is_empty()
            );
        }
    }
}

#[test]
fn dialog_stays_centered_and_keeps_its_controls_visible_on_resize() {
    for lang in Language::ALL {
        let ctx = egui::Context::default();
        crate::configure(&ctx);
        let mut app = Workspace {
            settings_open: true,
            ..Default::default()
        };
        app.set_language(lang);
        app.set_config_path(Some(format!(
            "/home/{}/preferences.json",
            "long-directory/".repeat(20)
        )));
        for density in crate::Density::ALL {
            for (width, height, scale) in [
                (1200., 820., UiScale::P100),
                (1440., 900., UiScale::P100),
                (720., 480., UiScale::P100),
                (720., 480., UiScale::P80),
                (720., 480., UiScale::P90),
                (720., 480., UiScale::P110),
                (720., 480., UiScale::P125),
                (720., 480., UiScale::P150),
                (1200., 820., UiScale::P100),
            ] {
                app.apply_settings(Settings {
                    density,
                    ui_scale: scale,
                    ..app.preferences()
                });
                let screen = egui::vec2(width, height) / (f32::from(scale.percent()) / 100.);
                for cat in Category::ALL {
                    app.settings_page.select(cat);
                    let mut labels = vec![];
                    for _ in 0..4 {
                        labels = frame_at_size(&ctx, &mut app, vec![], screen);
                    }
                    let bounds = ctx
                        .memory(|m| m.area_rect(egui::Id::unique("settings-window")))
                        .unwrap();
                    assert!(
                        bounds.width() <= screen.x * 0.9 + 1.
                            && bounds.height() <= screen.y * 0.9 + 1.,
                        "{cat:?} {screen} {bounds:?}"
                    );
                    assert!(
                        (bounds.center().to_vec2() - screen * 0.5).length() <= 1.,
                        "off-center {cat:?} {screen} {bounds:?}"
                    );
                    let close = crate::i18n::with_language(lang, || tr("Close"));
                    let close_rect = labels.iter().rev().find(|(s, _)| s == close).unwrap().1;
                    assert!(bounds.contains_rect(close_rect));
                    assert!(
                        egui::Rect::from_min_size(egui::Pos2::ZERO, screen).contains_rect(bounds)
                    );
                    if cat == Category::Appearance {
                        let scale_rect = labels
                            .iter()
                            .rev()
                            .find(|(s, _)| s == &format!("{}%", scale.percent()))
                            .unwrap()
                            .1;
                        assert!(bounds.contains_rect(scale_rect));
                        assert!(scale_rect.bottom() < close_rect.top());
                    }
                }
            }
        }
    }
}

#[test]
fn dragging_frequency_commits_only_on_release() {
    use crate::tests::support::widgets::frame;
    use egui::{Event, PointerButton};
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = Workspace {
        settings_open: true,
        ..Default::default()
    };
    app.settings_page.select(Category::Simulation);
    for _ in 0..3 {
        frame(&ctx, &mut app, vec![]);
    }
    let labels = frame(&ctx, &mut app, vec![]);
    let start = labels
        .iter()
        .rev()
        .find(|(s, _)| s == "4")
        .unwrap()
        .1
        .center();
    let press = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(
        &ctx,
        &mut app,
        vec![Event::PointerMoved(start), press(start, true)],
    );
    for dx in [12., 24., 48.] {
        frame(
            &ctx,
            &mut app,
            vec![Event::PointerMoved(start + vec2(dx, 0.))],
        );
        assert_eq!(app.preferences().tick_hz, TickHz::default());
        assert!(app.take_simulation_actions().is_empty());
    }
    frame(&ctx, &mut app, vec![press(start + vec2(48., 0.), false)]);
    let rate = app.preferences().tick_hz;
    assert!(rate.get() > TickHz::default().get());
    assert_eq!(
        app.take_simulation_actions(),
        [crate::SimulationAction::SetTickRate(rate.get())]
    );
}

#[test]
fn workspace_history_actions_and_resets_leave_document_and_runtime_intact() {
    use crate::tests::support::widgets::{click, frame, has};
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = Workspace {
        settings_open: true,
        ..Default::default()
    };
    app.settings_page.select(Category::Workspace);
    app.set_recent(vec!["/work/first.circ".into()]);
    let layout = crate::WorkspaceLayout {
        tab: crate::LayoutTab::Components,
        sidebar_width: 370.,
        split: 0.62,
    };
    app.set_layout(layout);
    app.editor.simulation.view.steps = 19;
    let project = app.project().clone();
    click(&ctx, &mut app, "Off");
    assert!(app.preferences().workspace.reopen_last);
    click(&ctx, &mut app, "first.circ");
    assert!(!app.settings_open);
    assert_eq!(app.take_file_actions(), [crate::FileAction::OpenRecent(0)]);
    app.settings_open = true;
    click(&ctx, &mut app, "Clear recent");
    assert_eq!(app.take_file_actions(), [crate::FileAction::ClearRecent]);
    app.settings_page.select(Category::Advanced);
    app.settings_page.frequency_draft = Some(36);
    click(&ctx, &mut app, "Reset all");
    click(&ctx, &mut app, "Confirm reset");
    assert_eq!(app.settings_page.frequency_draft, None);
    assert_eq!(app.preferences(), Settings::default());
    assert_eq!(app.recent(), ["/work/first.circ"]);
    assert_eq!(app.layout(), layout);
    app.settings_page.select(Category::Workspace);
    click(&ctx, &mut app, "Reset workspace layout");
    assert_eq!(app.layout(), crate::WorkspaceLayout::default());
    assert!(app.take_window_reset());
    assert!(!app.take_window_reset());
    assert_eq!(&project, app.project());
    assert!(!app.editor.can_undo());
    assert_eq!(app.editor.simulation.view.steps, 19);
    assert!(app.take_simulation_actions().is_empty());
    for language in Language::ALL {
        app.set_language(language);
        app.settings_page.query = "workspace.restore_panels".into();
        let labels = frame(&ctx, &mut app, vec![]);
        let label = crate::i18n::with_language(language, || tr("Restore inspector layout"));
        assert!(has(&labels, label));
    }
}

#[test]
fn appearance_and_editor_settings_are_searchable_by_key_and_localized_label() {
    use crate::tests::support::widgets::{frame, has};
    for language in Language::ALL {
        let ctx = Context::default();
        crate::configure(&ctx);
        let mut app = Workspace {
            settings_open: true,
            ..Default::default()
        };
        app.set_language(language);
        for entry in REGISTRY
            .iter()
            .filter(|s| matches!(s.category, Category::Editor | Category::Appearance))
        {
            let label = crate::i18n::with_language(language, || tr(entry.label));
            for query in [entry.key, label] {
                app.settings_page.query = query.into();
                for _ in 0..2 {
                    frame(&ctx, &mut app, vec![]);
                }
                let labels = frame(&ctx, &mut app, vec![]);
                assert!(has(&labels, label), "{query}");
            }
        }
    }
}

#[test]
fn compact_appearance_and_editor_scroll_exposes_every_setting_in_both_languages() {
    use egui::{Event, MouseWheelSource, MouseWheelUnit, TouchPhase};
    for (lang, category) in Language::ALL
        .into_iter()
        .flat_map(|lang| [Category::Editor, Category::Appearance].map(|category| (lang, category)))
    {
        for (density, scale) in [
            (crate::Density::Comfortable, UiScale::P100),
            (crate::Density::Compact, UiScale::P100),
            (crate::Density::Compact, UiScale::P150),
        ] {
            let ctx = Context::default();
            crate::configure(&ctx);
            let mut app = Workspace {
                settings_open: true,
                ..Default::default()
            };
            app.apply_settings(Settings {
                language: lang,
                density,
                ui_scale: scale,
                ..app.preferences()
            });
            app.settings_page.select(category);
            let size = vec2(720., 480.) / (f32::from(scale.percent()) / 100.);
            let entries: Vec<_> = REGISTRY.iter().filter(|e| e.category == category).collect();
            let mut visible = std::collections::BTreeSet::new();
            for step in 0..36 {
                let mut events = vec![Event::PointerMoved(egui::pos2(size.x * 0.6, size.y * 0.65))];
                if step >= 3 {
                    events.push(Event::MouseWheel {
                        unit: MouseWheelUnit::Line,
                        delta: vec2(0., -1.),
                        phase: TouchPhase::Move,
                        source: MouseWheelSource::Unknown,
                        modifiers: Modifiers::NONE,
                    });
                }
                let labels = frame_at_size(&ctx, &mut app, events, size);
                if step < 2 {
                    continue;
                }
                // Use the fixed category picker and footer as the scrollable pane's bounds.
                let close = crate::i18n::with_language(lang, || tr("Close"));
                let close_rect = labels.iter().rfind(|(s, _)| s == close).unwrap().1;
                let picker = crate::i18n::with_language(lang, || category.label());
                let bounds = ctx
                    .memory(|m| m.area_rect(egui::Id::unique("settings-window")))
                    .unwrap();
                let picker_rect = labels
                    .iter()
                    .find(|(s, r)| {
                        s == picker && bounds.contains_rect(*r) && r.top() > bounds.top() + 40.
                    })
                    .unwrap()
                    .1;
                for e in &entries {
                    let label = crate::i18n::with_language(lang, || tr(e.label));
                    if labels.iter().any(|(s, r)| {
                        s == label
                            && r.top() > picker_rect.bottom()
                            && r.bottom() < close_rect.top()
                            && r.left() >= bounds.left()
                            && r.right() <= bounds.right()
                    }) {
                        visible.insert(e.key);
                    }
                }
            }
            assert_eq!(
                visible.len(),
                entries.len(),
                "{lang:?} {density:?} {scale:?}: {visible:?}"
            );
        }
    }
}

#[test]
fn recovery_status_and_explicit_clear_leave_document_and_simulation_intact() {
    use crate::tests::support::widgets::{click, frame, has};
    for language in Language::ALL {
        let ctx = Context::default();
        crate::configure(&ctx);
        let mut app = Workspace {
            settings_open: true,
            ..Default::default()
        };
        app.set_language(language);
        app.settings_page.select(Category::Files);
        let label = |key: &'static str| crate::i18n::with_language(language, || tr(key));
        let project = app.project().clone();
        app.simulation_mut().ticks = 31;
        for state in [
            SnapshotState::Empty,
            SnapshotState::Unavailable {
                snapshot_present: false,
            },
            SnapshotState::Damaged,
            SnapshotState::Available {
                source: None,
                saved_at: 0,
            },
        ] {
            app.set_recovery_view(RecoveryView {
                owned: true,
                directory: Some("/config/recovery".into()),
                error: matches!(
                    state,
                    SnapshotState::Damaged | SnapshotState::Unavailable { .. }
                )
                .then(|| "Recovery storage is busy.".into()),
                state: state.clone(),
            });
            let mut labels = Vec::new();
            for _ in 0..3 {
                labels = frame_at_size(&ctx, &mut app, vec![], vec2(720., 480.));
            }
            let message = match state {
                SnapshotState::Empty => "No recovery snapshot",
                SnapshotState::Unavailable { .. } => "Recovery storage unavailable",
                SnapshotState::Damaged => "Damaged recovery snapshot",
                SnapshotState::Available { .. } => "Untitled",
            };
            assert!(has(&labels, label(message)));
            if matches!(
                state,
                SnapshotState::Available { .. } | SnapshotState::Damaged
            ) {
                click(&ctx, &mut app, label("Clear recovery"));
                assert!(app.take_file_actions().is_empty());
                click(&ctx, &mut app, label("Cancel"));
                assert!(app.take_file_actions().is_empty());
                click(&ctx, &mut app, label("Clear recovery"));
                click(&ctx, &mut app, label("Confirm clear"));
                assert_eq!(
                    app.take_file_actions(),
                    [crate::FileAction::ClearRecovery {
                        disabled_autosave: false
                    }]
                );
            }
            frame(&ctx, &mut app, vec![]);
            assert_eq!(app.project(), &project);
            assert!(!app.editor.can_undo());
            assert_eq!(app.simulation_mut().ticks, 31);
            assert!(app.take_simulation_actions().is_empty());
        }
    }
}

#[test]
fn clearing_discloses_an_autosave_change_only_when_required() {
    use crate::tests::support::widgets::{click, frame, has};
    for lang in Language::ALL {
        let label = |key: &'static str| crate::i18n::with_language(lang, || tr(key));
        for (state, owned, dirty, autosave, clearable) in [
            (
                SnapshotState::Available {
                    source: None,
                    saved_at: 0,
                },
                false,
                true,
                true,
                false,
            ),
            (
                SnapshotState::Available {
                    source: None,
                    saved_at: 0,
                },
                true,
                true,
                true,
                true,
            ),
            (
                SnapshotState::Available {
                    source: None,
                    saved_at: 0,
                },
                true,
                false,
                true,
                true,
            ),
            (
                SnapshotState::Available {
                    source: None,
                    saved_at: 0,
                },
                true,
                true,
                false,
                true,
            ),
            (SnapshotState::Damaged, false, true, true, true),
            (
                SnapshotState::Unavailable {
                    snapshot_present: true,
                },
                false,
                true,
                true,
                true,
            ),
            (
                SnapshotState::Unavailable {
                    snapshot_present: false,
                },
                false,
                true,
                true,
                false,
            ),
        ] {
            let ctx = Context::default();
            crate::configure(&ctx);
            let mut app = Workspace {
                settings_open: true,
                ..Default::default()
            };
            app.set_language(lang);
            app.settings_page.select(Category::Files);
            let before_edit = app.project().clone();
            app.editor
                .set_tool(crate::editor::Tool::Place(logisim_core::Kind::Pin));
            app.editor.place(logisim_core::Point::new(20, 20));
            let selection = app.editor.session.selection.clone();
            app.document.dirty = dirty;
            app.preferences.files.autosave = autosave;
            app.set_recovery_view(RecoveryView {
                state: state.clone(),
                owned,
                ..Default::default()
            });
            let project = app.project().clone();
            app.simulation_mut().enabled = true;
            app.simulation_mut().ticks = 29;
            for size in [vec2(720., 480.), vec2(1200., 820.)] {
                let mut labels = vec![];
                for _ in 0..3 {
                    labels = frame_at_size(&ctx, &mut app, vec![], size);
                }
                assert_eq!(has(&labels, label("Clear recovery")), clearable);
                assert_eq!(
                    has(&labels, label("Recovery copy is owned by another window.")),
                    matches!(state, SnapshotState::Available { .. }) && !owned
                );
            }
            if clearable {
                let disable = dirty && autosave;
                click(&ctx, &mut app, label("Clear recovery"));
                let labels = frame(&ctx, &mut app, vec![]);
                assert_eq!(
                    has(
                        &labels,
                        label(
                            "Autosave is on. Clearing will also turn Autosave off so this copy stays removed."
                        )
                    ),
                    disable
                );
                click(&ctx, &mut app, label("Cancel"));
                assert_eq!(app.preferences().files.autosave, autosave);
                assert!(app.take_file_actions().is_empty());
                click(&ctx, &mut app, label("Clear recovery"));
                click(&ctx, &mut app, label("Confirm clear"));
                assert_eq!(app.preferences().files.autosave, autosave && !disable);
                assert_eq!(
                    app.take_file_actions(),
                    [crate::FileAction::ClearRecovery {
                        disabled_autosave: disable
                    }]
                );
            }
            assert_eq!(app.project(), &project);
            assert_eq!(app.document.dirty, dirty);
            assert_eq!(app.editor.session.selection, selection);
            assert!(app.editor.can_undo() && !app.editor.can_redo());
            assert!(app.simulation_mut().enabled);
            assert_eq!(app.simulation_mut().ticks, 29);
            assert!(app.take_simulation_actions().is_empty());
            app.editor.undo();
            assert_eq!(app.project(), &before_edit);
            assert!(!app.editor.can_undo());
            app.editor.redo();
            assert_eq!(app.project(), &project);
        }
    }
}

#[test]
fn ownership_error_and_retry_fit_the_recovery_card_in_both_languages() {
    use crate::tests::support::widgets::{click, has};
    for language in Language::ALL {
        let label = |key: &'static str| crate::i18n::with_language(language, || tr(key));
        for size in [vec2(720., 480.), vec2(1200., 820.)] {
            let ctx = Context::default();
            crate::configure(&ctx);
            let mut app = Workspace {
                settings_open: true,
                ..Default::default()
            };
            app.set_language(language);
            app.settings_page.select(Category::Files);
            for state in [
                SnapshotState::Available {
                    source: None,
                    saved_at: 0,
                },
                SnapshotState::Damaged,
                SnapshotState::Unavailable {
                    snapshot_present: true,
                },
            ] {
                app.set_recovery_view(RecoveryView {
                    state: state.clone(),
                    owned: false,
                    error: Some(RecoveryView::FOREIGN_OWNER.into()),
                    directory: Some("/test/recovery".into()),
                });
                let mut labels = vec![];
                for _ in 0..3 {
                    labels = frame_at_size(&ctx, &mut app, vec![], size);
                }
                let foreign = label(RecoveryView::FOREIGN_OWNER);
                assert_eq!(labels.iter().filter(|(t, _)| t == foreign).count(), 1);
                assert!(has(&labels, "/test/recovery"));
                assert!(!has(&labels, label("Clear recovery")));
                let retry = !matches!(state, SnapshotState::Available { .. });
                assert_eq!(has(&labels, label("Retry")), retry);
                let bottom = labels
                    .iter()
                    .find(|(t, _)| t == label("Close"))
                    .unwrap()
                    .1
                    .top();
                for (_, r) in labels
                    .iter()
                    .filter(|(t, _)| t == foreign || t == "/test/recovery" || t == label("Retry"))
                {
                    assert!(
                        r.left() >= 0.
                            && r.right() <= size.x
                            && r.top() > 0.
                            && r.bottom() < bottom,
                        "{language:?} {size:?} {r:?}"
                    );
                }
                if retry {
                    click(&ctx, &mut app, label("Retry"));
                    assert!(app.take_file_actions().is_empty());
                    click(&ctx, &mut app, label("Confirm clear"));
                    assert_eq!(
                        app.take_file_actions(),
                        [crate::FileAction::ClearRecovery {
                            disabled_autosave: false
                        }]
                    );
                }
            }
        }
    }
}

#[test]
fn shortcut_capture_conflicts_cancel_and_resets_keep_workspace_state() {
    use crate::{
        shortcuts::{Command, Shortcuts},
        tests::support::widgets::{click, frame, has},
    };
    use egui::{Event, PointerButton};
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = Workspace {
        settings_open: true,
        ..Default::default()
    };
    app.settings_page.select(Category::Shortcuts);
    app.settings_page.query = "file.save".to_owned();
    let defaults = Shortcuts::default();
    let save = |app: &Workspace| app.preferences().shortcuts.get(Command::Save);
    let key = |k, mods, repeat| Event::Key {
        key: k,
        physical_key: None,
        pressed: true,
        repeat,
        modifiers: mods,
    };
    let send = |app: &mut Workspace, k, mods| {
        let mut up = key(k, mods, false);
        if let Event::Key { pressed, .. } = &mut up {
            *pressed = false;
        }
        frame(&ctx, app, vec![key(k, mods, false), up])
    };
    for _ in 0..3 {
        frame(&ctx, &mut app, vec![]);
    }
    app.editor.select_all();
    app.editor.simulation.view.steps = 42;
    app.canvas.camera.pan(vec2(77., 23.));
    let selection = app.editor.session.selection.clone();
    let camera = app.canvas.camera;
    let ctrl_s = defaults.get(Command::Save).label(ctx.os().is_mac());
    frame(&ctx, &mut app, vec![key(Key::F11, Modifiers::NONE, false)]);
    click(&ctx, &mut app, &ctrl_s);
    for k in [
        Key::ControlLeft,
        Key::ShiftRight,
        Key::AltLeft,
        Key::SuperRight,
    ] {
        let labels = send(&mut app, k, Modifiers::CTRL);
        assert!(has(&labels, "Press a shortcut… Esc to cancel"));
    }
    let labels = frame(&ctx, &mut app, vec![key(Key::F11, Modifiers::NONE, true)]);
    assert!(has(&labels, "Press a shortcut… Esc to cancel"));
    assert!(has(
        &send(&mut app, Key::O, Modifiers::COMMAND),
        "Already assigned to “Open…”."
    ));
    assert!(has(
        &send(&mut app, Key::F, Modifiers::COMMAND),
        "Reserved by a fixed shortcut."
    ));
    assert_eq!(save(&app), Command::Save.default_chord());
    send(&mut app, Key::Escape, Modifiers::NONE);
    assert!(app.settings_open);
    assert!(!has(
        &frame(&ctx, &mut app, vec![]),
        "Press a shortcut… Esc to cancel"
    ));
    click(&ctx, &mut app, &ctrl_s);
    let bound = send(&mut app, Key::F5, Modifiers::NONE);
    assert!(has(&bound, "F5"));
    assert_eq!(save(&app).to_string(), "f5");
    let right = bound.iter().find(|(s, _)| s == "F5").unwrap().1;
    let pos = right.right_center() + vec2(25., 0.);
    for pressed in [true, false] {
        frame(
            &ctx,
            &mut app,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
    assert_eq!(save(&app), Command::Save.default_chord());
    app.settings_page.select(Category::Shortcuts);
    click(&ctx, &mut app, &ctrl_s);
    send(&mut app, Key::F6, Modifiers::NONE);
    app.preferences
        .shortcuts
        .bind(Command::AppearanceCopy, "f5".parse().unwrap())
        .unwrap();
    click(&ctx, &mut app, "Reset all shortcuts");
    assert_eq!(save(&app).to_string(), "f6");
    click(&ctx, &mut app, "Cancel");
    click(&ctx, &mut app, "Reset all shortcuts");
    click(&ctx, &mut app, "Confirm reset");
    assert_eq!(app.preferences().shortcuts, defaults);
    click(&ctx, &mut app, &ctrl_s);
    send(&mut app, Key::F7, Modifiers::NONE);
    assert!(!app.document.dirty && !app.editor.can_undo());
    assert_eq!(app.editor.session.selection, selection);
    assert_eq!(
        (app.canvas.camera.zoom, app.canvas.camera.offset),
        (camera.zoom, camera.offset)
    );
    assert_eq!(app.editor.simulation.view.steps, 42);
    assert!(app.take_file_actions().is_empty() && app.take_simulation_actions().is_empty());
    app.settings_page.select(Category::Advanced);
    click(&ctx, &mut app, "Reset all");
    click(&ctx, &mut app, "Confirm reset");
    assert_eq!(app.preferences().shortcuts, defaults);
}

#[test]
fn menu_and_toolbar_follow_the_effective_binding() {
    use crate::{
        shortcuts::Command,
        tests::support::widgets::{click, frame, has},
    };
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = Workspace::default();
    app.editor.simulation.view.has_clocks = true;
    click(&ctx, &mut app, "Simulate");
    let default_tick = format!(
        "Tick once · {}",
        Command::Tick.default_chord().label(ctx.os().is_mac())
    );
    assert!(has(&frame(&ctx, &mut app, vec![]), &default_tick));
    app.preferences
        .shortcuts
        .bind(Command::Tick, "f8".parse().unwrap())
        .unwrap();
    assert!(has(&frame(&ctx, &mut app, vec![]), "Tick once · F8"));
    click(&ctx, &mut app, "Simulate");
    let buttons = frame(&ctx, &mut app, vec![]);
    let tick = buttons
        .iter()
        .find(|(s, _)| s == "Tick")
        .unwrap()
        .1
        .center();
    let mut labels = frame(&ctx, &mut app, vec![egui::Event::PointerMoved(tick)]);
    for _ in 0..75 {
        labels = frame(&ctx, &mut app, vec![]);
    }
    assert!(has(
        &labels,
        "Queue one clock tick; paused simulation uses Step or Run · F8"
    ));
}

#[test]
fn shortcut_search_matches_both_languages_and_restores_individual_bindings() {
    use crate::shortcuts::Command;
    use crate::tests::support::widgets::has;
    for language in Language::ALL {
        for size in [vec2(720., 480.), vec2(1200., 820.)] {
            let ctx = Context::default();
            crate::configure(&ctx);
            let mut app = Workspace {
                settings_open: true,
                ..Default::default()
            };
            app.set_language(language);
            app.preferences
                .shortcuts
                .bind(Command::ToolPoke, "f6".parse().unwrap())
                .unwrap();
            app.preferences
                .shortcuts
                .bind(Command::ToolRotate, "f10".parse().unwrap())
                .unwrap();
            app.preferences
                .shortcuts
                .bind(Command::AppearanceFront, "f10".parse().unwrap())
                .unwrap();
            app.preferences
                .shortcuts
                .bind(Command::AppearanceBack, "f7".parse().unwrap())
                .unwrap();
            for (query, group, chord, reset) in [
                ("tools", "Tools", "F6", false),
                ("工具", "Tools", "F6", false),
                ("tool.", "Tools", "F6", false),
                ("rotate", "Tools", "F10", false),
                ("旋转", "Tools", "F10", false),
                ("tool.rotate", "Tools", "F10", true),
                ("bring to front", "Appearance", "F10", false),
                ("置于顶层", "Appearance", "F10", false),
                ("appearance.front", "Appearance", "F10", true),
                ("appearance.back", "Appearance", "F7", true),
            ] {
                app.settings_page.query = query.into();
                let mut labels = vec![];
                for _ in 0..4 {
                    labels = frame_at_size(&ctx, &mut app, vec![], size);
                }
                let group = crate::i18n::with_language(language, || tr(group).to_uppercase());
                assert!(has(&labels, &group), "{language:?} {size:?} {query}");
                let bounds = ctx
                    .memory(|m| m.area_rect(Id::unique("settings-window")))
                    .unwrap();
                let rect = labels
                    .iter()
                    .find(|(s, r)| s == chord && bounds.contains_rect(*r))
                    .unwrap()
                    .1;
                if reset {
                    let pos = egui::pos2(bounds.right() - 36., rect.center().y);
                    for pressed in [true, false] {
                        frame_at_size(
                            &ctx,
                            &mut app,
                            vec![
                                egui::Event::PointerMoved(pos),
                                egui::Event::PointerButton {
                                    pos,
                                    button: egui::PointerButton::Primary,
                                    pressed,
                                    modifiers: Modifiers::NONE,
                                },
                            ],
                            size,
                        );
                    }
                }
            }
            assert_eq!(
                app.preferences.shortcuts.get(Command::ToolRotate),
                Command::ToolRotate.default_chord()
            );
            for command in [Command::AppearanceFront, Command::AppearanceBack] {
                app.settings_page.query = command.id().into();
                let labels = frame_at_size(&ctx, &mut app, vec![], size);
                assert!(has(
                    &labels,
                    &command.default_chord().label(ctx.os().is_mac())
                ));
                assert_eq!(
                    app.preferences.shortcuts.get(command),
                    command.default_chord()
                );
            }
            assert_eq!(
                app.preferences.shortcuts.get(Command::ToolPoke).to_string(),
                "f6"
            );
        }
    }
}

#[test]
fn all_tool_hints_and_the_canvas_rotate_menu_show_the_remapped_chord() {
    use crate::{
        editor::Tool,
        shortcuts::Command::*,
        tests::support::widgets::{frame_at_size, has},
    };
    let ctx = Context::default();
    crate::configure(&ctx);
    ctx.global_style_mut(|style| {
        style.interaction.tooltip_delay = 0.;
        style.interaction.show_tooltips_only_when_still = false;
    });
    let size = vec2(1200., 820.);
    let mut app = Workspace::default();
    app.editor.set_tool(Tool::Place(logisim_core::Kind::Tunnel));
    for (command, chord, label, x) in [
        (ToolSelect, "f5", "Select · F5", 53.),
        (
            ToolPoke,
            "f6",
            "Poke · toggle inputs / inspect signals · F6",
            22.,
        ),
        (ToolWire, "f7", "Wire · drag or click two points · F7", 86.),
        (ToolText, "f8", "Text · F8", 150.),
        (ToolTunnel, "f9", "Tunnel · F9", 182.),
        (ToolRotate, "f10", "Rotate clockwise · F10", 310.),
    ] {
        app.preferences
            .shortcuts
            .bind(command, chord.parse().unwrap())
            .unwrap();
        frame_at_size(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(egui::pos2(x, 55.))],
            size,
        );
        let mut labels = vec![];
        for _ in 0..4 {
            labels = frame_at_size(&ctx, &mut app, vec![], size);
        }
        assert!(has(&labels, label), "{label}");
    }
    let pos = app.canvas.rect.center();
    for pressed in [true, false] {
        frame_at_size(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Secondary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
            size,
        );
    }
    assert!(has(
        &frame_at_size(&ctx, &mut app, vec![], size),
        "Rotate · F10"
    ));
    // Give the Inspector enough vertical space to display its rotate action.
    let large = vec2(1200., 1600.);
    frame_at_size(
        &ctx,
        &mut app,
        vec![egui::Event::PointerMoved(egui::pos2(650., 350.))],
        large,
    );
    assert!(has(
        &frame_at_size(&ctx, &mut app, vec![], large),
        "Rotate clockwise · F10"
    ));
}

#[test]
fn shortcut_search_and_conflict_fit_the_viewport_in_both_languages() {
    use crate::{shortcuts::Command, tests::support::widgets::click};
    for language in Language::ALL {
        let ctx = Context::default();
        crate::configure(&ctx);
        let mut app = Workspace {
            settings_open: true,
            ..Default::default()
        };
        app.set_language(language);
        for size in [vec2(720., 480.), vec2(1200., 820.)] {
            app.settings_page.select(Category::General);
            // Search by stable ID from a different category.
            app.settings_page.query = "project.toggle_appearance".into();
            let current = Command::ToggleAppearance
                .default_chord()
                .label(ctx.os().is_mac());
            click(&ctx, &mut app, &current);
            let key = |pressed| egui::Event::Key {
                key: Key::Y,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::COMMAND,
            };
            frame_at_size(&ctx, &mut app, vec![key(true), key(false)], size);
            let labels = frame_at_size(&ctx, &mut app, vec![], size);
            crate::i18n::with_language(language, || {
                let locate = |label: &str| {
                    labels
                        .iter()
                        .rev()
                        .find(|(s, _)| s == label)
                        .unwrap_or_else(|| panic!("Missing {label} at {size:?} in {language:?}"))
                        .1
                };
                let error = locate(tr("Reserved by a fixed shortcut."));
                let bounds = ctx
                    .memory(|m| m.area_rect(Id::unique("settings-window")))
                    .unwrap();
                assert!(bounds.contains_rect(error) && error.bottom() < locate(tr("Close")).top());
                assert!(bounds.contains_rect(locate(&current)));
                assert!(
                    locate(tr(Command::ToggleAppearance.label())).right() < locate(&current).left()
                );
            });
        }
    }
}

#[test]
fn auto_label_size_disables_numeric_editing_until_unchecked() {
    use egui::{Event, PointerButton};
    for language in Language::ALL {
        for size in [vec2(720., 480.), vec2(1200., 820.)] {
            let ctx = Context::default();
            crate::configure(&ctx);
            let mut app = Workspace {
                settings_open: true,
                ..Default::default()
            };
            app.set_language(language);
            app.settings_page.query = "editor.default_font_size".into();
            let click_at = |app: &mut Workspace, pos| {
                for pressed in [true, false] {
                    frame_at_size(
                        &ctx,
                        app,
                        vec![
                            Event::PointerMoved(pos),
                            Event::PointerButton {
                                pos,
                                button: PointerButton::Primary,
                                pressed,
                                modifiers: Modifiers::NONE,
                            },
                        ],
                        size,
                    );
                }
                frame_at_size(&ctx, app, vec![], size);
            };
            for _ in 0..3 {
                frame_at_size(&ctx, &mut app, vec![], size);
            }
            let locate = |app: &mut Workspace, label: &str| {
                let labels = frame_at_size(&ctx, app, vec![], size);
                let bounds = ctx
                    .memory(|m| m.area_rect(Id::unique("settings-window")))
                    .unwrap();
                labels
                    .iter()
                    .rev()
                    .find(|(s, r)| s == label && bounds.contains_rect(*r))
                    .unwrap()
                    .1
                    .center()
            };
            let number = locate(&mut app, "14");
            click_at(&mut app, number);
            assert!(!ctx.text_edit_focused());
            assert_eq!(app.preferences().default_font_size, None);
            let auto = locate(&mut app, language.translate("Auto"));
            click_at(&mut app, auto);
            assert_eq!(app.preferences().default_font_size, Some(14));
            let number = locate(&mut app, "14");
            click_at(&mut app, number);
            assert!(ctx.text_edit_focused());
            frame_at_size(
                &ctx,
                &mut app,
                vec![
                    Event::Text("24".into()),
                    Event::Key {
                        key: egui::Key::Enter,
                        physical_key: None,
                        modifiers: Modifiers::NONE,
                        pressed: true,
                        repeat: false,
                    },
                ],
                size,
            );
            assert_eq!(app.preferences().default_font_size, Some(24));
            click_at(&mut app, auto);
            assert_eq!(app.preferences().default_font_size, None);
        }
    }
}

#[test]
fn editor_default_rows_reset_at_both_window_sizes_without_editing_the_circuit() {
    use crate::tests::support::widgets::click;
    use egui::{Event, PointerButton};
    use logisim_core::{Component, GateSize, Kind, Point, Project};
    for language in Language::ALL {
        for size in [vec2(720., 480.), vec2(1200., 820.)] {
            let ctx = Context::default();
            crate::configure(&ctx);
            let mut app = Workspace {
                settings_open: true,
                ..Default::default()
            };
            let mut project = Project::default();
            let id = project
                .main_circuit_mut()
                .circuit
                .add_component(Component::new(Kind::Tunnel, Point::ZERO));
            app.replace_project(project.clone());
            app.editor.session.selection.insert(id);
            app.apply_settings(Settings {
                language,
                default_font_size: Some(24),
                default_gate_inputs: 4,
                default_gate_size: GateSize::Wide,
                default_tunnel_width: 17,
                remember_last_properties: true,
                ..app.preferences()
            });
            app.simulation_mut().steps = 39;
            let t = |label| crate::i18n::with_language(language, || tr(label));
            for (key, value) in [
                ("editor.default_gate_size", t("Wide")),
                ("editor.default_tunnel_width", "17"),
                ("editor.default_font_size", "24"),
                ("editor.default_gate_inputs", "4"),
                ("editor.remember_last_properties", t("On")),
            ] {
                app.settings_page.query = key.into();
                let mut labels = vec![];
                for _ in 0..4 {
                    labels = frame_at_size(&ctx, &mut app, vec![], size);
                }
                let bounds = ctx
                    .memory(|m| m.area_rect(Id::unique("settings-window")))
                    .unwrap();
                let value_rect = labels
                    .iter()
                    .rev()
                    .find(|(s, r)| s == value && bounds.contains_rect(*r))
                    .unwrap()
                    .1;
                let pos = egui::pos2(bounds.right() - 36., value_rect.center().y);
                let help = t(REGISTRY.iter().find(|entry| entry.key == key).unwrap().help);
                let help_rect = labels.iter().find(|(text, _)| text == help).unwrap().1;
                assert!(bounds.contains_rect(help_rect));
                assert!(
                    help_rect.right() < value_rect.left(),
                    "{language:?} {size:?} {key}"
                );
                for pressed in [true, false] {
                    frame_at_size(
                        &ctx,
                        &mut app,
                        vec![
                            Event::PointerMoved(pos),
                            Event::PointerButton {
                                pos,
                                button: PointerButton::Primary,
                                pressed,
                                modifiers: Modifiers::NONE,
                            },
                        ],
                        size,
                    );
                }
                let values = app.preferences();
                match key {
                    "editor.default_gate_size" => assert_eq!(
                        (
                            values.default_gate_size,
                            values.default_tunnel_width,
                            values.remember_last_properties
                        ),
                        (GateSize::Narrow, 17, true)
                    ),
                    "editor.default_tunnel_width" => assert_eq!(
                        (values.default_tunnel_width, values.remember_last_properties),
                        (1, true)
                    ),
                    "editor.default_font_size" => assert_eq!(
                        (values.default_font_size, values.default_gate_inputs),
                        (None, 4)
                    ),
                    "editor.default_gate_inputs" => assert_eq!(values.default_gate_inputs, 2),
                    _ => assert!(!values.remember_last_properties),
                }
            }
            app.apply_settings(Settings {
                default_font_size: Some(20),
                default_gate_inputs: 7,
                default_gate_size: GateSize::Medium,
                default_tunnel_width: 12,
                remember_last_properties: true,
                ..app.preferences()
            });
            app.settings_page.select(Category::Advanced);
            click(&ctx, &mut app, t("Reset all"));
            click(&ctx, &mut app, t("Confirm reset"));
            assert_eq!(app.preferences(), Settings::default());
            assert_eq!(app.project(), &project);
            assert_eq!(
                app.editor.session.selection,
                std::collections::BTreeSet::from([id])
            );
            assert!(!app.document.dirty && !app.editor.can_undo());
            assert_eq!(app.simulation_mut().steps, 39);
            assert!(app.take_simulation_actions().is_empty());
        }
    }
}

#[test]
fn leaving_a_shortcut_button_returns_input_to_search_and_other_settings() {
    use crate::{
        shortcuts::{Command, Shortcuts},
        tests::support::widgets::{click, frame, has},
    };
    use egui::Event;
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = Workspace {
        settings_open: true,
        ..Default::default()
    };
    app.settings_page.select(Category::Shortcuts);
    let save = Command::Save.default_chord().label(ctx.os().is_mac());
    let tick = Command::Tick.default_chord().label(ctx.os().is_mac());
    let key = |key, modifiers| Event::Key {
        key,
        modifiers,
        pressed: true,
        repeat: false,
        physical_key: None,
    };
    click(&ctx, &mut app, &save);
    click(&ctx, &mut app, "Search settings · Ctrl+F");
    frame(
        &ctx,
        &mut app,
        vec![key(Key::F, Modifiers::SHIFT), Event::Text("F".into())],
    );
    frame(
        &ctx,
        &mut app,
        vec![key(Key::Num5, Modifiers::NONE), Event::Text("5".into())],
    );
    assert_eq!(app.settings_page.query, "F5");
    assert_eq!(app.preferences().shortcuts, Shortcuts::default());

    app.settings_page.query = "simulation.tick".into();
    click(&ctx, &mut app, &tick);
    click(&ctx, &mut app, "Tick frequency");
    let labels = frame(&ctx, &mut app, vec![key(Key::F8, Modifiers::NONE)]);
    assert!(!has(&labels, "Press a shortcut… Esc to cancel"));
    assert_eq!(app.preferences().shortcuts, Shortcuts::default());

    app.settings_page.select(Category::Shortcuts);
    click(&ctx, &mut app, &save);
    let open = Command::Open.default_chord().label(ctx.os().is_mac());
    click(&ctx, &mut app, &open);
    frame(&ctx, &mut app, vec![key(Key::F7, Modifiers::NONE)]);
    assert_eq!(
        app.preferences().shortcuts.get(Command::Save),
        Command::Save.default_chord()
    );
    assert_eq!(
        app.preferences().shortcuts.get(Command::Open).to_string(),
        "f7"
    );
    click(&ctx, &mut app, &save);
    click(&ctx, &mut app, "Reset all shortcuts");
    frame(&ctx, &mut app, vec![key(Key::F6, Modifiers::NONE)]);
    assert!(app.settings_page.bindings.confirm_reset);
    click(&ctx, &mut app, "Confirm reset");
    assert_eq!(app.preferences().shortcuts, Shortcuts::default());
}

#[test]
fn shortcut_capture_ends_on_window_or_keyboard_focus_loss() {
    use crate::{
        shortcuts::{Command, Shortcuts},
        tests::support::widgets::{click, frame, has},
    };
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = Workspace {
        settings_open: true,
        ..Default::default()
    };
    app.settings_page.select(Category::Shortcuts);
    let save = Command::Save.default_chord().label(ctx.os().is_mac());
    for window_loss in [false, true] {
        click(&ctx, &mut app, &save);
        assert!(has(
            &frame(&ctx, &mut app, vec![]),
            "Press a shortcut… Esc to cancel"
        ));
        if window_loss {
            let _ = ctx.run_ui(
                egui::RawInput {
                    focused: false,
                    ..Default::default()
                },
                |ui| app.show(ui),
            );
        } else {
            ctx.memory_mut(|m| m.surrender_focus(m.focused().unwrap()));
        }
        let labels = frame(
            &ctx,
            &mut app,
            vec![egui::Event::Key {
                key: Key::F9,
                modifiers: Modifiers::NONE,
                physical_key: None,
                pressed: true,
                repeat: false,
            }],
        );
        assert!(!has(&labels, "Press a shortcut… Esc to cancel"));
        assert_eq!(app.preferences().shortcuts, Shortcuts::default());
        assert!(app.settings_open);
    }
}

#[test]
fn theme_choice_applies_immediately_and_resets_in_both_languages_and_sizes() {
    for language in Language::ALL {
        let t = |s| crate::i18n::with_language(language, || tr(s));
        for size in [vec2(720., 480.), vec2(1200., 820.)] {
            let ctx = Context::default();
            crate::configure(&ctx);
            let mut app = Workspace {
                settings_open: true,
                ..Default::default()
            };
            app.set_language(language);
            app.settings_page.query = "appearance.theme".into();
            let at = |app: &mut Workspace, text| {
                for _ in 0..2 {
                    frame_at_size(&ctx, app, vec![], size);
                }
                frame_at_size(&ctx, app, vec![], size)
                    .into_iter()
                    .rev()
                    .find(|(s, _)| s == text)
                    .unwrap()
                    .1
                    .center()
            };
            let choice = at(&mut app, t("Light"));
            tap(&ctx, size, &mut app, choice);
            let dark = at(&mut app, t("Dark"));
            tap(&ctx, size, &mut app, dark);
            let choice = at(&mut app, t("Dark"));
            assert_eq!(app.preferences().theme, crate::ThemeMode::Dark);
            assert!(ctx.global_style().visuals.dark_mode);
            let bounds = ctx
                .memory(|m| m.area_rect(Id::unique("settings-window")))
                .unwrap();
            assert!(bounds.contains(choice));
            tap(
                &ctx,
                size,
                &mut app,
                egui::pos2(bounds.right() - 36., choice.y),
            );
            at(&mut app, t("Light"));
            assert_eq!(app.preferences().theme, crate::ThemeMode::Light);
            assert!(!ctx.global_style().visuals.dark_mode);
        }
    }
}

#[test]
fn advanced_settings_file_buttons_dispatch_in_both_languages_and_window_sizes() {
    use crate::{FileAction, SettingsFileAction};
    for language in Language::ALL {
        for size in [vec2(720., 480.), vec2(1200., 820.)] {
            let ctx = Context::default();
            crate::configure(&ctx);
            let mut app = Workspace {
                settings_open: true,
                ..Default::default()
            };
            app.set_language(language);
            app.settings_page.select(Category::Advanced);
            app.editor
                .set_tool(crate::editor::Tool::Place(logisim_core::Kind::Pin));
            app.editor.place(logisim_core::Point::new(100, 100));
            app.editor.set_tool(crate::editor::Tool::Select);
            app.canvas.camera.offset = vec2(63., 41.);
            app.canvas.camera.zoom = 1.25;
            app.simulation_mut().enabled = false;
            app.simulation_mut().steps = 17;
            let selection = app.editor.session.selection.clone();
            let project = app.project().clone();
            let before = app.preferences();
            for (label, action) in [
                ("Export settings…", SettingsFileAction::Export),
                ("Import settings…", SettingsFileAction::Import),
            ] {
                for _ in 0..2 {
                    frame_at_size(&ctx, &mut app, vec![], size);
                }
                let labels = frame_at_size(&ctx, &mut app, vec![], size);
                let label = crate::i18n::with_language(language, || tr(label));
                let rect = labels.iter().find(|(s, _)| s == label).unwrap().1;
                let bounds = ctx
                    .memory(|m| m.area_rect(Id::unique("settings-window")))
                    .unwrap();
                assert!(bounds.contains_rect(rect));
                tap(&ctx, size, &mut app, rect.center());
                assert_eq!(app.take_file_actions(), [FileAction::Settings(action)]);
                assert!(app.settings_open);
                assert_eq!(app.project(), &project);
                assert_eq!(app.preferences(), before);
            }
            // The host publishes the validated set through this same workspace entry point.
            app.apply_settings(Settings {
                default_font_size: Some(23),
                theme: crate::ThemeMode::Dark,
                simulation_mode: SimulationMode::Event,
                ..before
            });
            assert_eq!(app.editor.session.selection, selection);
            assert_eq!(
                (app.canvas.camera.offset, app.canvas.camera.zoom),
                (vec2(63., 41.), 1.25)
            );
            assert!(app.editor.can_undo());
            assert!(!app.simulation_mut().enabled);
            assert_eq!(app.simulation_mut().steps, 17);
            assert_eq!(app.project(), &project);
        }
    }
}

#[test]
fn compact_help_is_visible_hoverable_and_keyboard_reachable_without_moving_controls() {
    use egui::{Event, Key, Pos2, Rect};
    let entry = REGISTRY
        .iter()
        .find(|e| e.key == "editor.default_gate_size")
        .unwrap();
    for language in Language::ALL {
        let t = |key| crate::i18n::with_language(language, || tr(key));
        for size in [vec2(720., 480.), vec2(1200., 820.)] {
            let ctx = Context::default();
            crate::configure(&ctx);
            let mut w = Workspace {
                settings_open: true,
                ..Default::default()
            };
            w.set_language(language);
            w.settings_page.query = entry.key.into();
            let render = |w: &mut Workspace, events| frame_at_size(&ctx, w, events, size);
            for _ in 0..3 {
                render(&mut w, vec![]);
            }
            let rect = |labels: &[(String, Rect)], text: &str| {
                labels.iter().rfind(|(s, _)| s == text).map(|(_, r)| *r)
            };
            let normal = render(&mut w, vec![]);
            assert!(rect(&normal, "?").is_none());
            assert!(rect(&normal, t(entry.help)).is_some());
            w.apply_settings(Settings {
                density: crate::Density::Compact,
                ..w.preferences()
            });
            for _ in 0..3 {
                render(&mut w, vec![]);
            }
            let compact = render(&mut w, vec![]);
            let mark = rect(&compact, "?").unwrap();
            let control = rect(&compact, t("Narrow")).unwrap();
            assert!(
                rect(&compact, t(entry.label)).unwrap().right() < mark.left()
                    && mark.right() < control.left()
            );
            assert!(rect(&compact, t(entry.help)).is_none());
            ctx.global_style_mut(|s| {
                s.interaction.tooltip_delay = 0.;
                s.interaction.show_tooltips_only_when_still = false;
            });
            render(&mut w, vec![Event::PointerMoved(mark.center())]);
            render(&mut w, vec![]);
            let hover = render(&mut w, vec![]);
            assert!(
                Rect::from_min_size(Pos2::ZERO, size)
                    .contains_rect(rect(&hover, t(entry.help)).unwrap())
            );
            tap(&ctx, size, &mut w, mark.center());
            let help_id = ctx.memory(|m| m.focused()).unwrap();
            render(&mut w, vec![Event::PointerMoved(Pos2::ZERO)]);
            assert!(rect(&render(&mut w, vec![]), t(entry.help)).is_some());
            let tab = |shift| Event::Key {
                key: Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers {
                    shift,
                    ..Modifiers::NONE
                },
            };
            render(&mut w, vec![tab(false)]);
            render(&mut w, vec![]);
            assert_ne!(ctx.memory(|m| m.focused()), Some(help_id));
            render(&mut w, vec![tab(true)]);
            for _ in 0..2 {
                render(&mut w, vec![]);
            }
            let focused = render(&mut w, vec![]);
            assert_eq!(ctx.memory(|m| m.focused()), Some(help_id));
            assert!(rect(&focused, t(entry.help)).is_some());
            assert_eq!(rect(&focused, t("Narrow")), Some(control));
            w.settings_page.query = "file.save".into();
            for _ in 0..2 {
                render(&mut w, vec![]);
            }
            let shortcuts = render(&mut w, vec![]);
            assert!(rect(&shortcuts, t("Save")).is_some() && rect(&shortcuts, "?").is_none());
        }
    }
}

#[test]
fn compact_help_covers_disabled_and_custom_actions_without_activating_them() {
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut w = Workspace {
        settings_open: true,
        ..Default::default()
    };
    let mut values = w.preferences();
    values.density = crate::Density::Compact;
    values.files.autosave = false;
    w.apply_settings(values);
    let size = vec2(720., 480.);
    for (category, query, label, help) in [
        (
            Category::Files,
            "files.autosave_minutes",
            "Interval (minutes)",
            REGISTRY
                .iter()
                .find(|e| e.key == "files.autosave_minutes")
                .unwrap()
                .help,
        ),
        (
            Category::Advanced,
            "",
            "Reset all",
            "Restore default preferences. Your current circuit and workspace layout are preserved.",
        ),
        (
            Category::Advanced,
            "",
            "Import settings…",
            "Transfer preferences as JSON. Recent projects, window geometry and panel layout stay on this computer.",
        ),
    ] {
        w.settings_page.select(category);
        w.settings_page.query = query.into();
        for _ in 0..3 {
            frame_at_size(&ctx, &mut w, vec![], size);
        }
        let labels = frame_at_size(&ctx, &mut w, vec![], size);
        let row = labels
            .iter()
            .rfind(|(s, _)| s == label)
            .unwrap_or_else(|| panic!("{label}"))
            .1;
        let help_pos = labels
            .iter()
            .find(|(s, r)| s == "?" && (r.center().y - row.center().y).abs() < 4.)
            .unwrap()
            .1
            .center();
        tap(&ctx, size, &mut w, help_pos);
        frame_at_size(&ctx, &mut w, vec![], size);
        let help_visible = frame_at_size(&ctx, &mut w, vec![], size);
        assert!(help_visible.iter().any(|(s, _)| s == help), "{label}");
        assert!(w.take_file_actions().is_empty() && !w.settings_page.confirm_reset);
        assert_eq!(w.preferences(), values);
    }
}

#[test]
fn fallback_directory_search_choose_and_clear_fit_both_languages_and_themes() {
    let long_path =
        std::path::PathBuf::from(format!("/plugins/{}/modules", "long-folder/".repeat(30)));
    for language in Language::ALL {
        let t = |label| crate::i18n::with_language(language, || tr(label));
        for theme in [crate::ThemeMode::Light, crate::ThemeMode::Dark] {
            for size in [vec2(720., 480.), vec2(1200., 820.)] {
                let ctx = Context::default();
                crate::configure(&ctx);
                let mut w = Workspace {
                    settings_open: true,
                    ..Default::default()
                };
                w.apply_settings(Settings {
                    language,
                    theme,
                    ..Default::default()
                });
                for query in [t(FALLBACK_LABEL), "plugins.fallback_directory"] {
                    w.settings_page.query = query.into();
                    w.plugin_fallback_directory = Some(long_path.clone());
                    for _ in 0..3 {
                        frame_at_size(&ctx, &mut w, vec![], size);
                    }
                    let labels = frame_at_size(&ctx, &mut w, vec![], size);
                    let rect = |name: &str| labels.iter().rfind(|(s, _)| s == name).unwrap().1;
                    let body = ctx
                        .memory(|m| m.area_rect(Id::unique("settings-window")))
                        .unwrap();
                    assert!(body.contains_rect(rect(long_path.to_str().unwrap())));
                    for label in ["Choose…", "Clear"] {
                        let button = rect(t(label));
                        assert!(body.contains_rect(button));
                        tap(&ctx, size, &mut w, button.center());
                    }
                    assert_eq!(
                        w.take_file_actions(),
                        [crate::FileAction::ChoosePluginFallback]
                    );
                    assert!(w.plugin_fallback_directory.is_none());
                    assert!(
                        frame_at_size(&ctx, &mut w, vec![], size)
                            .iter()
                            .any(|(s, _)| s == t("Not set"))
                    );
                    assert!(!w.document.dirty && !w.editor.can_undo());
                }
            }
        }
    }
}

#[test]
fn dark_artwork_toggle_and_resets_preserve_the_workspace_in_both_layouts() {
    use crate::ThemeMode;
    use logisim_core::{Point, Project};
    let entry = REGISTRY
        .iter()
        .find(|e| e.key == "appearance.dark_artwork_contrast")
        .unwrap();
    for language in Language::ALL {
        let t = |key| crate::i18n::with_language(language, || tr(key));
        for theme in [ThemeMode::Dark, ThemeMode::Light] {
            for size in [vec2(720., 480.), vec2(1200., 820.)] {
                let ctx = Context::default();
                crate::configure(&ctx);
                let mut app = Workspace::default();
                app.apply_settings(Settings {
                    language,
                    theme,
                    ..Default::default()
                });
                let mut project = Project::default();
                let wire = project
                    .main_circuit_mut()
                    .circuit
                    .add_wire(Point::ZERO, Point::new(90, 0))
                    .unwrap();
                app.replace_project(project.clone());
                app.settings_open = true;
                app.settings_page.query = entry.key.into();
                app.editor.session.selection.insert(wire);
                app.simulation_mut().ticks = 27;
                app.simulation_mut().enabled = false;
                app.fit_pending = false;
                app.canvas.camera.offset = vec2(57., 26.);
                app.canvas.camera.zoom = 1.35;
                let render = |app: &mut Workspace| {
                    for _ in 0..2 {
                        frame_at_size(&ctx, app, vec![], size);
                    }
                    frame_at_size(&ctx, app, vec![], size)
                };
                let labels = render(&mut app);
                let rect = |labels: &[(String, egui::Rect)], s: &str| {
                    labels.iter().rfind(|(v, _)| v == s).unwrap().1
                };
                let bounds = ctx
                    .memory(|m| m.area_rect(Id::unique("settings-window")))
                    .unwrap();
                let on = rect(&labels, t("On"));
                let help = rect(&labels, t(entry.help));
                assert!(bounds.contains_rect(help) && help.right() < on.left());
                assert!(bounds.contains_rect(rect(&labels, t(entry.label))));
                tap(&ctx, size, &mut app, on.center());
                assert!(
                    !app.preferences().dark_artwork_contrast
                        && !app.editor.display.dark_artwork_contrast
                );
                let labels = render(&mut app);
                let off = rect(&labels, t("Off"));
                tap(
                    &ctx,
                    size,
                    &mut app,
                    egui::pos2(bounds.right() - 36., off.center().y),
                );
                assert!(app.preferences().dark_artwork_contrast);
                let on = rect(&render(&mut app), t("On"));
                tap(&ctx, size, &mut app, on.center());
                assert!(!app.preferences().dark_artwork_contrast);
                app.settings_page.select(Category::Advanced);
                for label in ["Reset all", "Confirm reset"] {
                    let pos = rect(&render(&mut app), t(label)).center();
                    tap(&ctx, size, &mut app, pos);
                }
                assert!(
                    app.preferences().dark_artwork_contrast
                        && app.editor.display.dark_artwork_contrast
                );
                assert_eq!(app.project(), &project);
                assert_eq!(app.canvas.camera.offset, vec2(57., 26.));
                assert_eq!(app.canvas.camera.zoom, 1.35);
                assert_eq!(
                    app.editor.session.selection,
                    std::collections::BTreeSet::from([wire])
                );
                assert!(!app.document.dirty && !app.editor.can_undo());
                assert!(!app.simulation_mut().enabled && app.simulation_mut().ticks == 27);
                assert!(app.take_simulation_actions().is_empty());
            }
        }
    }
}

#[test]
fn engine_choice_is_a_searchable_simulation_row_with_a_deferred_restart() {
    use WasmEnginePreference::{Wasmi, Wasmtime};
    let entry = REGISTRY
        .iter()
        .find(|e| e.key == "plugins.wasm_engine")
        .unwrap();
    assert_eq!(entry.category, Category::Simulation);
    for language in Language::ALL {
        let t = |label| crate::i18n::with_language(language, || tr(label));
        for (size, theme) in [
            (vec2(720., 480.), crate::ThemeMode::Dark),
            (vec2(1200., 820.), crate::ThemeMode::Light),
        ] {
            let ctx = Context::default();
            crate::configure(&ctx);
            let mut w = Workspace {
                settings_open: true,
                ..Default::default()
            };
            w.apply_settings(Settings {
                language,
                wasm_engine: Wasmi,
                theme,
                ..Default::default()
            });
            let render = |w: &mut Workspace| {
                for _ in 0..2 {
                    frame_at_size(&ctx, w, vec![], size);
                }
                frame_at_size(&ctx, w, vec![], size)
            };
            let rect = |labels: &[(String, egui::Rect)], key| {
                labels
                    .iter()
                    .rfind(|(s, _)| s == t(key))
                    .map(|(_, rect)| *rect)
            };
            let click = |w: &mut Workspace, key| {
                let pos = rect(&render(w), key)
                    .unwrap_or_else(|| panic!("missing {key}"))
                    .center();
                tap(&ctx, size, w, pos);
            };
            w.settings_page.select(Category::Advanced);
            assert!(rect(&render(&mut w), entry.label).is_none());
            w.set_plugin_runtime(Wasmi, true);
            w.settings_page.select(Category::Simulation);
            let rows = render(&mut w);
            let choice = rect(&rows, "wasmi").unwrap();
            let bounds = ctx
                .memory(|m| m.area_rect(Id::unique("settings-window")))
                .unwrap();
            for key in [entry.label, entry.help] {
                let left = rect(&rows, key).unwrap();
                assert!(left.right() < choice.left() && bounds.contains_rect(left));
            }
            assert!(bounds.contains_rect(choice));
            for q in ["plugins.wasm_engine", "wasmi", "Wasmtime"] {
                w.settings_page.query = q.into();
                assert!(rect(&render(&mut w), entry.label).is_some());
            }

            w.set_plugin_runtime(Wasmi, false);
            assert!(
                rect(
                    &render(&mut w),
                    "Using wasmi because this build does not include Wasmtime."
                )
                .is_some()
            );
            click(&mut w, "wasmi");
            click(&mut w, "Wasmtime (default)");
            assert_eq!(w.preferences().wasm_engine, Wasmi);
            egui::Popup::close_all(&ctx);
            w.set_plugin_runtime(Wasmi, true);
            for restart in [false, true] {
                assert!(rect(&render(&mut w), "Restart now").is_none());
                click(&mut w, "wasmi");
                click(&mut w, "Wasmtime (default)");
                assert_eq!(w.preferences().wasm_engine, Wasmtime);
                assert_eq!(w.settings_page.active_engine, Wasmi);
                let rows = render(&mut w);
                for key in ["Takes effect after restart.", "Restart now"] {
                    assert!(bounds.contains_rect(rect(&rows, key).unwrap()));
                }
                if restart {
                    click(&mut w, "Restart now");
                    assert_eq!(w.take_file_actions(), [crate::FileAction::Restart]);
                    assert!(!w.settings_open);
                } else {
                    click(&mut w, "Wasmtime (default)");
                    click(&mut w, "wasmi");
                    let rows = render(&mut w);
                    assert!(rect(&rows, "Takes effect after restart.").is_none());
                    assert!(w.take_file_actions().is_empty());
                }
            }
            assert!(!w.document.dirty && !w.editor.can_undo());
        }
    }
}
