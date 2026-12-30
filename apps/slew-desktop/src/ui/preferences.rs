#![forbid(unsafe_code)]
use super::{
    dialog::{
        self, Body, DialogSpec, DismissIntent, SizeClass, Tone, action_row, list_choice,
        tile_choice,
    },
    *,
};
use slew_app::dialogs::{Event, Input, settings::Confirm};
use slew_editor::{
    Settings,
    shortcuts::{Command, Conflict},
    tf,
    theme::ColorSlot,
};

fn schemes(t: Theme, i: usize, current: Settings, width: f32) -> El {
    const GAP: f32 = 6.;
    const SWATCH_WIDTH: f32 = 14.;
    const SWATCH_GAP: f32 = 3.;
    let swatches = 4. * SWATCH_WIDTH + 3. * SWATCH_GAP;
    let widest = slew_editor::ColorScheme::ALL
        .into_iter()
        .map(|scheme| rune::text::measure(tr(scheme.name()), &[], t.font(type_::LABEL), None).0)
        .fold(swatches, f32::max);
    let tile = widest.ceil() + 4. * t.gap;
    let columns = (((width + GAP) / (tile + GAP)) as usize).clamp(1, 3);
    let mut choices = col().gap(5.);
    for (r, chunk) in slew_editor::ColorScheme::ALL.chunks(columns).enumerate() {
        let mut line = row().key(format!("paletteRow{r}")).gap(GAP);
        for &color_scheme in chunk {
            let next = Settings {
                color_scheme,
                ..current.clone()
            };
            let preview = slew_editor::ResolvedTheme::from(&Settings {
                custom_colors: Default::default(),
                ..next.clone()
            });
            let mut dots = row().key("swatches").gap(SWATCH_GAP);
            for slot in [
                ColorSlot::Panel,
                ColorSlot::Text,
                ColorSlot::Accent,
                ColorSlot::SignalHigh,
            ] {
                dots = dots.child(
                    panels::swatch(&preview.color(slot).channels())
                        .key(slot.key())
                        .size(SWATCH_WIDTH, 12.),
                );
            }
            let name = tr(color_scheme.name());
            let on = current.color_scheme == color_scheme;
            line = line.child(
                tile_choice(t, name, on, columns)
                    .key(format!("scheme{}", color_scheme.name()))
                    .h(t.row + 19.)
                    .child(
                        col()
                            .center()
                            .gap(4.)
                            .child(label(t, name).color(if on { t.knob } else { t.text }))
                            .child(dots),
                    )
                    .on_press(move |s: &mut State| s.setting(Op::Set(i, Box::new(next.clone())))),
            );
        }
        choices = choices.child(line);
    }
    choices
}
fn custom_colors(s: &State, t: Theme) -> El {
    let settings = s.m.display_settings();
    let theme = slew_editor::ResolvedTheme::from(&settings);
    let mut controls = col().gap(5.).child(
        row()
            .key("activeColors")
            .center_y()
            .justify_between()
            .child(
                label(t, settings::colors::mode_name(settings.theme))
                    .color(t.accent_text)
                    .shrink()
                    .wrap(),
            )
            .child(
                button(t, tr("Reset custom colors"), false)
                    .key("resetColors")
                    .on_press(|s: &mut State| s.setting(Op::ResetColors(None))),
            ),
    );
    for (i, (group, slots)) in settings::colors::groups().into_iter().enumerate() {
        controls = controls.child(section(t, tr(group)).key(format!("group{i}")));
        for &slot in slots {
            let rgb = theme.color(slot).channels();
            let name = tr(slew_editor::theme::slot_label(slot));
            let open = s.panels.settings.picker == Some(slot);
            let mut slot_view = col().key(slot.key()).gap(4.).child(
                row()
                    .key("controls")
                    .center_y()
                    .gap(t.gap)
                    .child(
                        label(t, name)
                            .grow(1.)
                            .min_w(0.)
                            .shrink()
                            .truncate()
                            .help(name),
                    )
                    .child(
                        control(t, &tf!("Choose color for {}", name), open)
                            .key(format!("pick-{}", slot.key()))
                            .child(panels::swatch(&rgb))
                            .on_press(move |s: &mut State| s.setting(Op::Picker(slot))),
                    )
                    .child(panels::field(
                        s,
                        t,
                        Edit::Panel(Input::ThemeColor(slot)),
                        &format!("#{}", panels::hex(&rgb)),
                        &format!("theme-{}", slot.key()),
                        98. * t.scale,
                    ))
                    .child(
                        button(t, tr("Reset"), false)
                            .key(format!("reset-{}", slot.key()))
                            .label(tf!("Reset {} to default", name))
                            .on_press(move |s: &mut State| s.setting(Op::ResetColors(Some(slot)))),
                    ),
            );
            if open {
                for (channel, byte) in rgb.into_iter().enumerate() {
                    slot_view = slot_view.child(
                        row()
                            .key(format!("rgb{channel}"))
                            .gap(8.)
                            .center_y()
                            .child(label(t, ["R", "G", "B"][channel]).w(18.))
                            .child(
                                col().grow(1.).child(
                                    slider(
                                        t,
                                        f32::from(byte) / 255.,
                                        move |s, f, phase, cancel| {
                                            if cancel {
                                                s.m.finish_color(false);
                                                return;
                                            }
                                            let mut value = rgb;
                                            value[channel] = (f * 255.).round() as u8;
                                            s.m.preview_color(slot, value);
                                            if phase == Phase::Up {
                                                s.m.finish_color(true);
                                                s.sync(slew_app::Trigger::Workspace);
                                            }
                                        },
                                    )
                                    .key(format!("{}-{channel}", slot.key())),
                                ),
                            )
                            .child(label(t, byte.to_string()).w(40.)),
                    );
                }
            }
            controls = controls.child(slot_view);
        }
    }
    controls
}
fn action_card(t: Theme, key: &str, title: &str) -> El {
    dialog::card(t, key, col()).child(section(t, tr(title)).key("heading"))
}

fn confirm_action(s: &State, t: Theme, action: Confirm) -> El {
    let (key, name, question) = match action {
        Confirm::Defaults => (
            "restoreSettings",
            "Reset all settings",
            "Reset all settings to their defaults?",
        ),
        Confirm::Shortcuts => (
            "restoreBindings",
            "Reset all shortcuts",
            "Reset all shortcuts to their defaults?",
        ),
        Confirm::Recovery => (
            "clearRecovery",
            "Clear recovery",
            "Delete this recovery copy?",
        ),
    };
    let disabled = action == Confirm::Recovery && !s.m.host.recovery.can_clear();
    if s.panels.settings.confirm != Some(action) {
        return action_row(
            t,
            [button(t, tr(name), false)
                .key(key)
                .unavailable(t, disabled)
                .on_press(move |s: &mut State| s.setting(Op::Confirm(Some(action))))],
        )
        .key("trigger");
    }
    let answer = |id: &str, label: &str, op, enabled, tone| {
        dialog::Control {
            id: id.into(),
            label: tr(label).into(),
            action: Action::Panel(Event::Settings(op)),
            enabled,
            tone,
        }
        .render(t)
    };
    col()
        .key("confirmation")
        .gap(t.gap)
        .child(label(t, tr(question)).key("question").wrap())
        .child(
            action_row(
                t,
                [
                    answer(
                        "keepSettings",
                        "Cancel",
                        Op::Confirm(None),
                        true,
                        Tone::Secondary,
                    ),
                    answer(
                        "confirmSettings",
                        name,
                        Op::Apply(action),
                        !disabled,
                        Tone::Primary,
                    ),
                ],
            )
            .key("answers"),
        )
}

fn recovery(s: &State, t: Theme) -> El {
    use slew_editor::{SnapshotState, settings::recovery::utc_time};
    let v = &s.m.host.recovery;
    let status = match &v.state {
        SnapshotState::Empty => tr("No recovery snapshot").into(),
        SnapshotState::Available { source, saved_at } => format!(
            "{}  ·  {}",
            source.as_deref().unwrap_or(tr("Untitled")),
            utc_time(*saved_at)
        ),
        SnapshotState::Damaged => tr("Damaged recovery snapshot").into(),
        SnapshotState::Unavailable { .. } => tr("Recovery storage unavailable").into(),
    };
    let mut box_ = action_card(t, "recovery", "Recovery snapshot")
        .child(label(t, status).key("status").wrap());
    if let Some(e) = &v.error {
        box_ = box_.child(label(t, tr(e)).key("error").wrap());
    }
    if let Some(path) = &v.directory {
        box_ = box_.child(label(t, path).key("directory").wrap());
    }
    box_.child(confirm_action(s, t, Confirm::Recovery))
}
pub(super) fn spec(s: &State, t: Theme, viewport: [f32; 2]) -> DialogSpec {
    let size = SizeClass::Standard;
    let layout = size.layout(t, viewport);
    let rail = (186. * t.scale).min(layout.inner_width * 0.32);
    const PANE_GAP: f32 = 9.;
    let pane = layout.inner_width - rail - 2. * PANE_GAP - 1.;
    let card_width = (pane - 2. * dialog::CARD_PADDING).max(0.);
    let page = &s.panels.settings;
    let mut categories = col()
        .gap(4.)
        .w(rail)
        .min_w(0.)
        .h_full()
        .scroll(ScrollSpec::default());
    for (i, c) in Category::ALL.into_iter().enumerate() {
        categories = categories.child(
            list_choice(t, c.label(), page.category == c && page.query.is_empty())
                .help(c.label())
                .key(format!("category{i}"))
                .on_press(move |s: &mut State| s.setting(Op::Category(c))),
        );
    }
    let mut cards = Vec::new();
    let content = col()
        .grow(1.)
        .min_w(0.)
        .gap(10.)
        .h_full()
        .scroll(ScrollSpec::default());
    let query = page.query.trim().to_lowercase();
    let current = s.m.settings.clone();
    let mut entries: Vec<_> = REGISTRY.iter().enumerate().collect();
    entries.sort_by_key(|(_, e)| {
        !matches!(
            e.control,
            Setting::Language | Setting::Theme | Setting::MaxFrameRate
        )
    });
    for (i, e) in entries {
        let family_match = matches!(e.control, Setting::FontFamily)
            && !query.is_empty()
            && s.font_search.contains(&query);
        if !(family_match || settings::visible(e, page.category, &query, &current))
            || (query.is_empty()
                && matches!(e.control, Setting::Accent)
                && current.color_scheme != slew_editor::ColorScheme::Default)
        {
            continue;
        }
        let mut controls = row()
            .w_full()
            .min_w(0.)
            .gap(4.)
            .center_y()
            .scroll_x()
            .scroll_x_wheel(true);
        let mut choice = |key: &str, name: &str, next: slew_editor::Settings| {
            controls = std::mem::replace(&mut controls, row()).child(
                button(t, tr(name), current == next)
                    .key(key.to_string())
                    .on_press(move |s: &mut State| s.setting(Op::Set(i, Box::new(next.clone())))),
            );
        };
        match e.control {
            Setting::Language => {
                for l in Language::ALL {
                    choice(
                        l.code(),
                        l.name(),
                        slew_editor::Settings {
                            language: l,
                            ..current.clone()
                        },
                    );
                }
            }
            Setting::Theme => {
                for (k, name, theme) in [
                    ("light", "Light", ThemeMode::Light),
                    ("dark", "Dark", ThemeMode::Dark),
                ] {
                    choice(
                        k,
                        name,
                        slew_editor::Settings {
                            theme,
                            ..current.clone()
                        },
                    );
                }
            }
            Setting::MaxFrameRate => {
                for (k, name, max_frame_rate) in [
                    ("hz60", "60 Hz", MaxFrameRate::Hz60),
                    ("hz120", "120 Hz", MaxFrameRate::Hz120),
                    ("vsync", "VSync", MaxFrameRate::Vsync),
                ] {
                    choice(
                        k,
                        name,
                        slew_editor::Settings {
                            max_frame_rate,
                            ..current.clone()
                        },
                    );
                }
            }
            Setting::Toggle(f) => {
                let mut next = current.clone();
                let flag = f(&mut next);
                let v = *flag;
                *flag = !v;
                controls = checkbox(t, v, tr(e.label))
                    .key(format!("toggle{i}"))
                    .on_press(move |s: &mut State| s.setting(Op::Set(i, Box::new(next.clone()))));
            }
            Setting::ColorScheme => controls = schemes(t, i, current.clone(), card_width),
            Setting::Accent => {
                for (n, accent) in slew_editor::Accent::ALL.into_iter().enumerate() {
                    choice(
                        &format!("accent{n}"),
                        accent.label(),
                        slew_editor::Settings {
                            accent,
                            ..current.clone()
                        },
                    );
                }
            }
            Setting::SignalPalette => {
                for (n, signal_palette) in slew_editor::SignalPalette::ALL.into_iter().enumerate() {
                    choice(
                        &format!("palette{n}"),
                        signal_palette.name(),
                        slew_editor::Settings {
                            signal_palette,
                            ..current.clone()
                        },
                    );
                }
            }
            Setting::Zoom => {
                for (key, name, default_zoom) in [
                    ("defaultFit", "Fit to canvas", slew_editor::DefaultZoom::Fit),
                    ("defaultActual", "100%", slew_editor::DefaultZoom::Actual),
                ] {
                    choice(
                        key,
                        name,
                        slew_editor::Settings {
                            default_zoom,
                            ..current.clone()
                        },
                    );
                }
            }
            Setting::ProbeRadix => {
                for (n, default_probe_radix) in slew_core::Radix::ALL.into_iter().enumerate() {
                    choice(
                        &format!("radix{n}"),
                        default_probe_radix.name(),
                        Settings {
                            default_probe_radix,
                            ..current.clone()
                        },
                    );
                }
            }
            Setting::FileDialog => {
                use slew_editor::FileDialogMode::*;
                for (key, name, mode) in [
                    ("builtIn", "Built-in", BuiltIn),
                    ("system", "System", System),
                ] {
                    let mut next = current.clone();
                    next.files.file_dialog = mode;
                    choice(key, name, next);
                }
            }
            Setting::FontFamily => {
                controls = controls.child(font_choice(
                    t,
                    current.default_font_family.family(),
                    menus::Trigger::Setting(i),
                ));
            }
            Setting::FontStyle => {
                for (key, name, on, next) in [
                    (
                        "bold",
                        "Bold",
                        current.default_font_bold,
                        Settings {
                            default_font_bold: !current.default_font_bold,
                            ..current.clone()
                        },
                    ),
                    (
                        "italic",
                        "Italic",
                        current.default_font_italic,
                        Settings {
                            default_font_italic: !current.default_font_italic,
                            ..current.clone()
                        },
                    ),
                ] {
                    controls = controls.child(labeled_checkbox(t, on, tr(name), key, move |s| {
                        s.setting(Op::Set(i, Box::new(next.clone())))
                    }));
                }
            }
            Setting::GateSize => {
                use slew_core::GateSize::*;
                for default_gate_size in [Narrow, Medium, Wide] {
                    choice(
                        default_gate_size.name(),
                        default_gate_size.name(),
                        slew_editor::Settings {
                            default_gate_size,
                            ..current.clone()
                        },
                    );
                }
            }
            Setting::Frequency
            | Setting::FontSize
            | Setting::Integer(..)
            | Setting::RecentLimit
            | Setting::AutosaveMinutes => {
                if matches!(e.control, Setting::FontSize) {
                    for (name, size) in [
                        ("Auto", None),
                        (
                            "Manual",
                            Some(current.default_font_size.or(page.manual).unwrap_or(14)),
                        ),
                    ] {
                        choice(
                            name,
                            name,
                            Settings {
                                default_font_size: size,
                                ..current.clone()
                            },
                        );
                    }
                }
                if let Some(n) = settings::spin(i, current.clone())
                    && (!matches!(e.control, Setting::FontSize)
                        || current.default_font_size.is_some())
                {
                    controls = controls
                        .child(
                            button(t, "−", false)
                                .key("decrement")
                                .label(tf!("Decrease {}", tr(e.label)))
                                .on_press(move |s: &mut State| s.setting(Op::Step(i, -1))),
                        )
                        .child(panels::field(
                            s,
                            t,
                            Edit::Panel(slew_app::dialogs::Input::Number(i)),
                            &n.format(),
                            &format!("number{i}"),
                            100.,
                        ))
                        .child(
                            button(t, "+", false)
                                .key("increment")
                                .label(tf!("Increase {}", tr(e.label)))
                                .on_press(move |s: &mut State| s.setting(Op::Step(i, 1))),
                        )
                }
            }
            Setting::CustomColors => controls = custom_colors(s, t),
            Setting::Density => {
                for (n, density) in slew_editor::Density::ALL.into_iter().enumerate() {
                    choice(
                        &format!("density{n}"),
                        density.label(),
                        slew_editor::Settings {
                            density,
                            ..current.clone()
                        },
                    );
                }
            }
            Setting::Scale if layout.width < 720. * t.scale => {
                let choices = slew_editor::UiScale::ALL
                    .into_iter()
                    .map(|ui_scale| {
                        let settings = Settings {
                            ui_scale,
                            ..current.clone()
                        };
                        let op = Op::Set(i, Box::new(settings.clone()));
                        Item::new(
                            format!("{}%", ui_scale.percent()),
                            Action::Panel(Event::Settings(op)),
                        )
                        .selected(current == settings)
                    })
                    .collect();
                controls = controls.child(
                    item(
                        t,
                        Item::new(
                            format!("{}%  ▾", current.ui_scale.percent()),
                            Action::Menu(menus::Trigger::Setting(i), choices),
                        ),
                        None,
                        [0.; 2],
                    )
                    .key(format!("settingChoice{i}")),
                );
            }
            Setting::Scale => {
                for ui_scale in slew_editor::UiScale::ALL {
                    choice(
                        &format!("scale{}", ui_scale.percent()),
                        &format!("{}%", ui_scale.percent()),
                        Settings {
                            ui_scale,
                            ..current.clone()
                        },
                    );
                }
            }
        }
        if matches!(e.control, Setting::Frequency) {
            let v = &s.m.editor.simulation.view;
            let mut presets = row()
                .w_full()
                .min_w(0.)
                .py(2.)
                .gap(4.)
                .key("presets")
                .scroll_x()
                .scroll_x_wheel(true)
                .on_scroll_offset_state(|s: &mut State, pos, tx| {
                    let next = [pos.offset[0], pos.max[0], pos.viewport[0]];
                    if (s.shell.presets_scroll[0] - next[0]).abs() > 0.25
                        || (s.shell.presets_scroll[1] - next[1]).abs() > 0.25
                        || (s.shell.presets_scroll[2] - next[2]).abs() > 0.25
                    {
                        s.shell.presets_scroll = next;
                    } else {
                        tx.live_only();
                    }
                });
            for tick_hz in slew_editor::simulation::frequency::presets() {
                let (key, label) = match tick_hz.hz() {
                    Some(hz) => (format!("preset{hz}"), format!("{hz} Hz")),
                    None => ("presetUnlimited".into(), tr("Unlimited").into()),
                };
                let next = Settings {
                    tick_hz,
                    ..current.clone()
                };
                presets = presets.child(
                    button(t, &label, current.tick_hz == tick_hz)
                        .key(key)
                        .on_press(move |s: &mut State| {
                            s.setting(Op::Set(i, Box::new(next.clone())))
                        }),
                );
            }
            let [offset, max, viewport] = s.shell.presets_scroll;
            let mut preset_block = col().w_full().min_w(0.).gap(4.).child(presets);
            if max > 0.5 {
                let total = (viewport + max).max(1.);
                let thumb = (viewport / total).clamp(0.12, 0.95);
                let progress = (offset / max).clamp(0., 1.);
                let before = progress * (1. - thumb);
                let after = (1. - progress) * (1. - thumb);
                let thumb_fill = t.control_border.mix(t.text_secondary, 0.35);
                let bar = row()
                    .key("presetsScrollbar")
                    .w_full()
                    .h(14.)
                    .center_y()
                    .hit()
                    .cursor(Cursor::Pointer)
                    .wheel_scrolls("presets")
                    .on_drag(move |s: &mut State, d, tx| {
                        if d.cancelled() {
                            s.shell.presets_grab = None;
                            return;
                        }
                        let [offset, max, viewport] = s.shell.presets_scroll;
                        if max <= 0.5 {
                            return;
                        }
                        let ratio = (viewport / (viewport + max).max(1.)).clamp(0.12, 0.95);
                        let thumb_w = d.w * ratio;
                        let travel = (d.w - thumb_w).max(1.);
                        let thumb_left = (offset / max).clamp(0., 1.) * travel;
                        let grab = if d.phase == Phase::Down {
                            let g = if d.x >= thumb_left && d.x <= thumb_left + thumb_w {
                                d.x - thumb_left
                            } else {
                                thumb_w * 0.5
                            };
                            s.shell.presets_grab = Some(g);
                            g
                        } else {
                            s.shell.presets_grab.unwrap_or(thumb_w * 0.5)
                        };
                        if d.phase == Phase::Up {
                            s.shell.presets_grab = None;
                        }
                        let frac = ((d.x - grab) / travel).clamp(0., 1.);
                        let target = frac * max;
                        tx.instant();
                        tx.scroll_to_x("presets", target);
                        if (s.shell.presets_scroll[0] - target).abs() > 0.25 {
                            s.shell.presets_scroll[0] = target;
                        }
                    })
                    .child(
                        row()
                            .key("track")
                            .inert()
                            .w_full()
                            .h(8.)
                            .padding(1.)
                            .radius(4.)
                            .fill(t.card)
                            .border(1., t.separator)
                            .child(el().key("before").grow(before))
                            .child(
                                el().key("thumb")
                                    .h_full()
                                    .grow(thumb)
                                    .radius(3.)
                                    .fill(thumb_fill),
                            )
                            .child(el().key("after").grow(after)),
                    );
                preset_block = preset_block.child(bar);
            }
            controls = col()
                .w_full()
                .min_w(0.)
                .gap(6.)
                .child(controls.key("rate"))
                .child(section(t, tr("Presets")).key("presetHeading"))
                .child(preset_block.key("presetStrip"))
                .child(section(t, tr("Live")).key("liveHeading"))
                .child(
                    labeled_checkbox(
                        t,
                        v.automatic_ticks,
                        tr("Automatic ticks"),
                        "automaticTicks",
                        |s| s.setting(Op::ToggleTicks),
                    )
                    .unavailable(t, !v.has_clocks),
                )
                .child(
                    label(
                        t,
                        if v.has_clocks {
                            v.status().to_owned()
                        } else {
                            tr("No clock in this circuit").to_owned()
                        },
                    )
                    .key("live"),
                );
        }
        if matches!(e.control, Setting::AutosaveMinutes) && !current.files.autosave {
            controls = col()
                .child(controls.inert().opacity(t.disabled_opacity))
                .child(label(t, tr("Enable autosave to edit the interval.")));
        }
        let title = label(t, tr(e.label)).key("title").wrap();
        let help = text(tr(e.help))
            .key("help")
            .font(t.font(type_::LABEL))
            .color(t.text_secondary)
            .wrap();
        let reset = e.changed(&current, &Settings::default()).then(|| {
            button(t, "↺", false)
                .key(format!("default{i}"))
                .label(tf!("Reset {} to default", tr(e.label)))
                .help(tr("Reset to default"))
                .on_press(move |s: &mut State| {
                    if matches!(REGISTRY[i].control, Setting::CustomColors) {
                        s.setting(Op::ResetColors(None))
                    } else {
                        s.setting(Op::Set(i, Box::default()))
                    }
                })
        });
        let card = if matches!(e.control, Setting::Toggle(_)) {
            let mut actions = row().key("actions").center_y().gap(6.).child(controls);
            if let Some(reset) = reset {
                actions = actions.child(reset);
            }
            row()
                .w_full()
                .min_w(0.)
                .center_y()
                .child(
                    col()
                        .key("heading")
                        .grow(1.)
                        .min_w(0.)
                        .gap(4.)
                        .child(title)
                        .child(help),
                )
                .child(actions)
        } else {
            let mut heading = row()
                .w_full()
                .min_w(0.)
                .key("heading")
                .center_y()
                .gap(6.)
                .child(title.grow(1.).min_w(0.));
            if let Some(reset) = reset {
                heading = heading.child(reset);
            }
            col()
                .w_full()
                .min_w(0.)
                .child(heading)
                .child(help)
                .child(controls)
        };
        cards.push(dialog::card(t, e.key, card));
    }
    host_cards(s, t, &mut cards, &query, card_width);
    if settings::recovery_visible(page.category, &query) {
        cards.push(recovery(s, t));
    }
    if page.category == Category::Shortcuts || !query.is_empty() {
        shortcuts(s, t, &mut cards, &query);
    }
    if cards.is_empty() {
        cards.push(label(t, tr("No settings match")).key("noResults"));
    }
    if let Some(error) = &s.m.host.config_error {
        cards.insert(
            0,
            action_card(t, "configError", "Settings need attention.")
                .child(label(t, tr(error)).key("error").wrap())
                .child(
                    action_row(
                        t,
                        [button(t, tr("Retry"), false)
                            .key("retry")
                            .on_press(|s: &mut State| {
                                s.setting(Op::Host(slew_app::dialogs::PreferenceRequest::Retry))
                            })],
                    )
                    .key("actions"),
                ),
        );
    }
    let search = panels::field(s, t, Edit::Search, &page.query, "search", 212.);
    DialogSpec {
        key: "settings",
        size,
        title: tr("Settings").into(),
        dismiss: DismissIntent {
            on_press: State::dismiss,
            help: tr("Close").into(),
        },
        header_tools: Some((212., search)),
        body: Body::Panes(
            row()
                .gap(PANE_GAP)
                .key("settingsBody")
                .child(categories.key("categories"))
                .child(el().key("categoryRule").w(1.).h_full().fill(t.separator))
                .child(content.children(cards).key("settingsList")),
        ),
        footer: None,
    }
}

fn shortcuts(s: &State, t: Theme, cards: &mut Vec<El>, query: &str) {
    let b = &s.panels.settings.bindings;
    let keys = s.m.settings.shortcuts;
    for cmd in Command::ALL {
        let chord = keys.get(cmd);
        let key = chord.label(MAC);
        if !slew_app::dialogs::bindings::matches(cmd, query) && !key.to_lowercase().contains(query)
        {
            continue;
        }
        let capture = b.capture == Some(cmd);
        let mut card = col()
            .key(format!("bind-{}", cmd.id()))
            .padding(6.)
            .gap(5.)
            .radius(6.)
            .fill(if b.highlight == Some(cmd) {
                t.hover
            } else {
                t.bg
            });
        let mut line = row().key("command").center_y().gap(6.).child(
            label(t, tr(cmd.label()))
                .key("label")
                .grow(1.)
                .shrink()
                .min_w(0.)
                .wrap(),
        );
        if capture {
            line = line.child(
                button(t, tr("Cancel"), false)
                    .key("cancelCapture")
                    .on_press(|s: &mut State| s.setting(Op::CancelCapture)),
            );
            let hint = if let Some((original, attempt)) = s.shell.reassign {
                format!(
                    "{} → {}    ·    {}   {}",
                    attempt.label(MAC),
                    tr(original.label()),
                    tr(cmd.label()),
                    tr("Press a shortcut… Esc to cancel")
                )
            } else {
                tr("Press a shortcut… Esc to cancel").to_owned()
            };
            card = card.child(label(t, hint).key("hint").wrap().color(t.accent_text));
        } else {
            line = line.child(
                button(t, &key, false)
                    .key(format!("record-{}", cmd.id()))
                    .on_press(move |s: &mut State| s.setting(Op::Capture(cmd))),
            );
            if chord != cmd.default_chord() {
                line = line.child(
                    button(t, tr("Reset"), false)
                        .key(format!("restore-{}", cmd.id()))
                        .on_press(move |s: &mut State| s.setting(Op::Restore(cmd))),
                );
            }
        }
        card = card.child(line);
        if let Some((c, error)) = b.error
            && cmd == c
        {
            let mut actions = Vec::new();
            let message = match error {
                Conflict::Fixed => tr(if b.unsupported.is_some() {
                    "Unsupported key combination."
                } else {
                    "Reserved by a fixed shortcut."
                })
                .to_owned(),
                Conflict::Command(other) => {
                    if s.shell.reassign.is_none()
                        && let Some(attempt) = b.attempted
                    {
                        actions.push(
                            button(t, tr("Swap"), false)
                                .key("swap")
                                .unavailable(t, keys.swapped(cmd, other).is_err())
                                .on_press(move |s: &mut State| s.setting(Op::Swap(cmd, other))),
                        );
                        actions.push(button(t, tr("Replace"), false).key("reassign").on_press(
                            move |s: &mut State| {
                                s.setting(Op::Jump(other));
                                s.setting(Op::Capture(other));
                                s.shell.reassign = Some((cmd, attempt));
                            },
                        ));
                    }
                    actions.push(
                        button(t, tr("Jump to conflict"), false)
                            .key("jump")
                            .on_press(move |s: &mut State| s.setting(Op::Jump(other))),
                    );
                    slew_editor::tf!("Already assigned to “{}”.", tr(other.label()))
                }
            };
            if !capture {
                actions.push(
                    button(t, tr("Cancel"), false)
                        .key("cancelCapture")
                        .on_press(|s: &mut State| s.setting(Op::CancelCapture)),
                );
            }
            let attempted = b
                .attempted
                .map(|chord| chord.label(MAC))
                .unwrap_or_default();
            card = card
                .child(
                    label(t, format!("{attempted}   {message}"))
                        .key("conflict")
                        .wrap(),
                )
                .child(action_row(t, actions).key("actions"));
        }
        cards.push(card);
    }
}

fn repositories(s: &State, t: Theme, width: f32) -> El {
    let page = &s.panels.settings;
    let saved = &s.m.host.libraries.repositories;
    let mut card = action_card(t, "libraries.repositories", "Plugin repositories")
        .child(label(t, tr("Manage Libraries only contacts a repository when you fetch or install a plugin.")).key("help").color(t.text_secondary).wrap())
        .child(panels::field(s, t, Edit::Panel(Input::NewRepository), &page.repository, "newRepository", width));
    let mut actions = vec![
        button(t, tr("Add repository"), false)
            .key("addRepository")
            .on_press(|s: &mut State| s.setting(Op::AddRepository)),
    ];
    if !settings::has_official_repository(saved) {
        actions.push(
            button(t, tr("Add official repository"), false)
                .key("addOfficialRepository")
                .help(settings::OFFICIAL_REPOSITORY)
                .on_press(|s: &mut State| s.setting(Op::AddOfficialRepository)),
        );
    }
    card = card.child(action_row(t, actions).key("actions"));
    if let Some(error) = page.repository_error {
        card = card.child(
            label(t, tr(error))
                .key("repositoryError")
                .color(t.danger)
                .wrap(),
        );
    }
    for (i, reference) in saved.iter().enumerate() {
        let value = reference.clone();
        let copy = if page.copied.as_ref() == Some(reference) {
            "Copied"
        } else {
            "Copy"
        };
        card = card.child(
            row()
                .key(format!("repository{i}"))
                .gap(6.)
                .center_y()
                .child(label(t, reference).grow(1.).min_w(0.).shrink().wrap())
                .child(
                    action_row(
                        t,
                        [
                            button(t, tr(copy), false)
                                .key("copyRepository")
                                .on_press(move |s: &mut State| s.setting(Op::Copy(value.clone()))),
                            button(t, tr("Remove"), false)
                                .key("removeRepository")
                                .on_press(move |s: &mut State| s.setting(Op::RemoveRepository(i))),
                        ],
                    )
                    .key("actions"),
                ),
        );
    }
    card
}

fn host_cards(s: &State, t: Theme, cards: &mut Vec<El>, q: &str, card_width: f32) {
    use slew_app::dialogs::PreferenceRequest as Request;
    use slew_editor::{FileAction, SettingsFileAction};
    let page = &s.panels.settings;
    let host = &s.m.host;
    let show = |c, keys: &[&str]| {
        if q.is_empty() {
            page.category == c
        } else {
            settings::indexed(q, keys)
        }
    };
    let file = |key: &str, caption: &str, f: FileAction| {
        button(t, caption, false)
            .key(key)
            .on_press(move |s: &mut State| s.act(Action::Panel(Event::File(f)), [0.; 2]))
    };
    let copy = |path: &str| {
        let value = path.to_owned();
        row()
            .key("location")
            .gap(6.)
            .center_y()
            .child(label(t, path).min_w(0.).grow(1.).shrink().wrap())
            .child(
                button(
                    t,
                    tr(if page.copied.as_deref() == Some(path) {
                        "Copied"
                    } else {
                        "Copy path"
                    }),
                    false,
                )
                .key("copy")
                .on_press(move |s: &mut State| s.setting(Op::Copy(value.clone()))),
            )
    };
    if show(
        Category::Libraries,
        &[
            "Libraries",
            "libraries.directories",
            "Add Directory…",
            "Global Library Store",
            "Remove",
        ],
    ) {
        let mut card = action_card(t, "libraryPaths", "Global Library Store");
        if let Some(dir) = s.m.library_paths().user_dir {
            card = card.child(copy(&dir.to_string_lossy()));
        } else {
            card = card.child(label(t, tr("User configuration directory is unavailable.")).wrap());
        }
        card = card.child(section(t, tr("Additional library directories")).key("extraHeading"));
        for (i, path) in host.libraries.directories.iter().enumerate() {
            card = card.child(
                row()
                    .key(format!("libraryDir{i}"))
                    .gap(6.)
                    .center_y()
                    .child(label(t, path).grow(1.).min_w(0.).shrink().wrap())
                    .child(button(t, tr("Remove"), false).key("remove").on_press(
                        move |s: &mut State| {
                            s.setting(Op::Host(Request::RemoveLibraryDirectory(i)))
                        },
                    )),
            );
        }
        cards.push(
            card.child(
                action_row(
                    t,
                    [file(
                        "addLibraryDir",
                        tr("Add Directory…"),
                        FileAction::AddLibraryDirectory,
                    )],
                )
                .key("actions"),
            ),
        );
    }
    if show(
        Category::Libraries,
        &[
            "Libraries",
            "libraries.repositories",
            "Plugin repositories",
            "Add repository",
            "Add official repository",
            settings::OFFICIAL_REPOSITORY,
        ],
    ) {
        cards.push(repositories(s, t, card_width));
    }
    if show(Category::Shortcuts, &["Shortcuts", "Reset all shortcuts"]) {
        cards.push(
            action_card(t, "shortcutActions", "Shortcuts").child(confirm_action(
                s,
                t,
                Confirm::Shortcuts,
            )),
        );
    }
    if show(
        Category::Advanced,
        &[
            "Workspace layout",
            "Reset workspace layout",
            "Undo layout reset",
        ],
    ) {
        let reset = button(t, tr("Reset workspace layout"), false)
            .key("resetLayout")
            .on_press(|s: &mut State| s.setting(Op::Host(Request::ResetLayout)));
        let undo = page.layout.map(|_| {
            button(t, tr("Undo layout reset"), false)
                .key("undoLayout")
                .on_press(|s: &mut State| s.setting(Op::UndoLayout))
        });
        cards.push(
            action_card(t, "workspaceLayout", "Workspace layout")
                .child(action_row(t, std::iter::once(reset).chain(undo)).key("actions")),
        );
    }
    if show(
        Category::Advanced,
        &[
            "Configuration",
            "Copy path",
            "Reset all settings",
            "Import settings…",
            "Export settings…",
        ],
    ) {
        let mut card = action_card(t, "configuration", "Configuration");
        if let Some(path) = &host.config_path {
            card = card.child(copy(path));
        } else {
            card = card.child(
                label(t, tr("User configuration directory is unavailable."))
                    .key("missing")
                    .wrap(),
            );
        }
        let transfers = [
            (
                "Import settings…",
                "importSettings",
                SettingsFileAction::Import,
            ),
            (
                "Export settings…",
                "exportSettings",
                SettingsFileAction::Export,
            ),
        ]
        .map(|(name, key, op)| file(key, tr(name), FileAction::Settings(op)));
        cards.push(
            card.child(action_row(t, transfers).key("transfers"))
                .child(confirm_action(s, t, Confirm::Defaults)),
        );
    }
    if show(
        Category::Advanced,
        &[
            "plugins.fallback_directory",
            "Plugin fallback directory",
            "Clear fallback directory",
        ],
    ) {
        let mut card = action_card(t, "pluginFallback", "Plugin fallback directory");
        if let Some(path) = &host.fallback_directory {
            card = card.child(copy(&path.to_string_lossy()));
        } else {
            card = card.child(label(t, tr("Not set")).key("missing"));
        }
        cards.push(
            card.child(
                action_row(
                    t,
                    [
                        file(
                            "chooseFallback",
                            tr("Choose…"),
                            FileAction::ChoosePluginFallback,
                        ),
                        button(t, tr("Clear fallback directory"), false)
                            .key("clearFallback")
                            .unavailable(t, host.fallback_directory.is_none())
                            .on_press(|s: &mut State| {
                                s.setting(Op::Host(Request::ClearPluginFallback))
                            }),
                    ],
                )
                .key("actions"),
            ),
        );
    }
    if show(Category::Workspace, &["Recent Projects", "Clear recent"]) {
        let mut card = action_card(t, "recent", "Recent Projects");
        if s.m.recent.is_empty() {
            card = card.child(label(t, tr("No recent projects")).key("empty"));
        }
        for (i, path) in
            s.m.recent
                .iter()
                .take(s.m.settings.workspace.recent_limit)
                .enumerate()
        {
            card = card.child(
                list_choice(t, &settings::middle(path, 60), false)
                    .key(format!("recent{i}"))
                    .label(path)
                    .help(path)
                    .on_press(move |s: &mut State| {
                        s.act(
                            Action::Panel(Event::File(FileAction::OpenRecent(i))),
                            [0.; 2],
                        )
                    }),
            );
        }
        cards.push(
            card.child(
                action_row(
                    t,
                    [
                        file("clearRecent", tr("Clear recent"), FileAction::ClearRecent)
                            .unavailable(t, s.m.recent.is_empty()),
                    ],
                )
                .key("actions"),
            ),
        );
    }
}
