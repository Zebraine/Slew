mod colors;
use super::*;
use crate::workspace::{Item, Trigger};
use slew_app::dialogs::settings::{
    Confirm, assign_number, indexed, number, recovery_visible, visible,
};
pub(crate) use slew_app::dialogs::settings::{Op, middle};
use slew_core::{GateSize, Radix};
use slew_editor::theme::{ColorScheme, ColorSlot};
use slew_editor::{
    Accent, DefaultZoom, Density, FontPreset, Language, RecoveryView, Settings, SettingsFileAction,
    SignalPalette, SignalTone, SnapshotState, ThemeMode, TickHz, UiScale,
    settings::{
        recovery::utc_time,
        registry::{Category, Control, Entry, REGISTRY},
    },
};
fn setting(op: Op) -> Action {
    Action::Panel(Event::Settings(op))
}
impl GpuiWorkspace {
    pub(super) fn focus_setting(&self, w: &Window, cx: &App) {
        let page = &self.panels.settings;
        if let Some(i) = self
            .panels
            .rows
            .iter()
            .position(|row| row.contains_focused(w, cx))
        {
            page.reveal_entry.set(Some(i));
        }
    }
    pub fn recovery_settings_open(&self) -> bool {
        self.panels.page == Some(Dialog::Settings)
            && recovery_visible(
                self.panels.settings.category,
                &self.panels.settings.query.trim().to_lowercase(),
            )
    }
    pub fn select_settings_category(&mut self, c: Category, cx: &mut Context<Self>) {
        self.edit = None;
        self.panels.settings.set_category(c);
        cx.notify()
    }
    pub(super) fn set_number(&mut self, i: usize, value: &str, cx: &mut Context<Self>) {
        if let Ok(n) = value.trim().parse() {
            let mut s = self.settings(cx);
            assign_number(&REGISTRY[i], &mut s, n);
            self.set_settings(s, cx)
        }
    }
    pub(super) fn setting(&mut self, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        let (s, effects) = self.model.update(cx, |m, _| {
            self.panels.setting(op, m, self.document.dirty, self.layout)
        });
        if effects.focus {
            w.focus(&self.focus, cx)
        }
        if let Some(layout) = effects.layout {
            self.set_layout(layout, cx)
        }
        if let Some(path) = effects.copy {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(path))
        }
        self.set_settings(s, cx)
    }
}
impl Ui<'_> {
    pub(super) fn settings_view(&self) -> Div {
        let state = &self.ws.panels;
        if state.settings.reset_search_scroll.take() {
            state.scrolls[9].set_offset(Default::default())
        }
        if let Some(i) = state.settings.reveal_category.take() {
            state.nav.scroll_to_item(i)
        }

        let page = &self.ws.panels.settings;
        let h = &self.model.host;
        let q = page.query.trim().to_lowercase();
        let s = self.skin;
        let compact = self.panel_width() < 660.;
        let sidebar = if compact {
            row().flex_shrink_0().child(
                self.select(
                    Trigger::Category,
                    page.category.label().into(),
                    Category::ALL
                        .into_iter()
                        .map(|c| {
                            Item::new(c.label(), setting(Op::Category(c)))
                                .selected(c == page.category)
                        })
                        .collect(),
                )
                .debug_selector(|| "settings-category".into()),
            )
        } else {
            column()
                .w(s.px(160.))
                .flex_shrink_0()
                .gap(s.gap())
                .children(Category::ALL.into_iter().map(|c| {
                    self.toggle(c.label(), page.category == c, setting(Op::Category(c)))
                        .justify_start()
                        .border_l_2()
                        .border_color(color(if page.category == c {
                            s.a.base
                        } else {
                            s.p.elevated
                        }))
                }))
        };
        let mut content = column().gap(s.gap()).flex_1();
        let mut index = usize::from(h.config_error.is_some());
        if let Some(error) = &h.config_error {
            content = content.child(
                self.section(tr("Settings need attention."))
                    .child(self.warning(tr(error)))
                    .child(self.line().child(self.btn(
                        "Retry",
                        true,
                        Event::Settings(Op::Host(PreferenceRequest::Retry)),
                    ))),
            )
        }
        let mut count = 0;
        for c in Category::ALL {
            if c == Category::Shortcuts && (page.category == c || !q.is_empty()) {
                let n;
                (content, index, n) = self.shortcuts(&q, content, index);
                count += n;
            }
            let mut first = true;
            for (i, e) in REGISTRY.iter().enumerate().filter(|(_, e)| {
                e.category == c
                    && visible(e, page.category, &q, self.model.settings)
                    && !(q.is_empty()
                        && matches!(e.control, Control::Accent)
                        && self.model.settings.color_scheme != ColorScheme::Default)
            }) {
                if first {
                    content = content.child(
                        label(c.label())
                            .font_weight(gpui::FontWeight::BOLD)
                            .flex_shrink_0(),
                    );
                    index += 1;
                    first = false
                }
                if q.is_empty()
                    && c == Category::Editor
                    && let Some(title) = match e.key {
                        "editor.show_grid" => Some("Viewport"),
                        "editor.highlight_net" => Some("Connection feedback"),
                        "editor.default_probe_radix" => Some("Placement defaults"),
                        "editor.default_font_family" => Some("Label & typography"),
                        _ => None,
                    }
                {
                    content = content.child(
                        label(tr(title))
                            .text_color(color(s.a.selected_fg))
                            .flex_shrink_0(),
                    );
                    index += 1
                }
                if page.reveal_entry.get() == Some(i) {
                    self.ws.panels.settings_scroll().scroll_to_item(index);
                    page.reveal_entry.set(None)
                }
                content = content.child(
                    self.setting_row(i, e)
                        .when_some(self.ws.panels.rows.get(i), |row, handle| {
                            row.track_focus(handle)
                        }),
                );
                index += 1;
                count += 1;
            }
        }
        let card = |c, keys: &[&str]| {
            if q.is_empty() {
                page.category == c
            } else {
                indexed(&q, keys)
            }
        };
        if card(
            Category::Advanced,
            &[
                "Configuration",
                "Copy path",
                "Reset all",
                "Export settings…",
                "Import settings…",
            ],
        ) {
            count += 1;
            content = content.child(self.advanced())
        }
        if card(
            Category::Workspace,
            &["Recent Projects", "Clear recent", "Reset workspace layout"],
        ) {
            count += 1;
            content = content.child(self.recent_projects())
        }
        if recovery_visible(page.category, &q) {
            count += 1;
            content = content.child(self.recovery_card())
        }
        if card(
            Category::Advanced,
            &[
                "plugins.fallback_directory",
                "Plugin fallback directory",
                "Clear fallback directory",
            ],
        ) {
            count += 1;
            let help = "When both project paths fail, try the same .wasm file name in this folder. Subfolders are skipped. Confirm in Project Options to update the project path.";
            let mut card = self
                .section(tr("Plugin fallback directory"))
                .child(self.note(tr(help)));
            if let Some(path) = &h.fallback_directory {
                card = card.child(self.copy_line(&path.to_string_lossy()))
            } else {
                card = card.child(tr("Not set"))
            }
            content = content.child(
                card.child(
                    self.line()
                        .child(self.btn(
                            "Choose…",
                            true,
                            Event::File(FileAction::ChoosePluginFallback),
                        ))
                        .child(self.btn(
                            "Clear fallback directory",
                            h.fallback_directory.is_some(),
                            Event::Settings(Op::Host(PreferenceRequest::ClearPluginFallback)),
                        )),
                ),
            )
        }
        if count == 0 {
            content = content.child(tr("No settings match"))
        }
        let search = row()
            .flex_shrink_0()
            .gap(s.gap())
            .child(self.field(Input::Query, &page.query, 256))
            .child(keycap(s, if self.mac { "Cmd+F" } else { "Ctrl+F" }.into()))
            .when(!page.query.is_empty(), |r| {
                r.child(label(tf!("{} results", count))).child(hint(
                    self.button(
                        "×",
                        Button::Icon,
                        true,
                        setting(Op::Category(page.category)),
                    ),
                    s,
                    tr("Clear search").into(),
                ))
            });
        let pane = if compact {
            column()
        } else {
            row().items_start()
        };
        let pane = pane
            .gap(s.gap())
            .flex_1()
            .min_h_0()
            .child(
                sidebar
                    .id("settings-nav")
                    .track_scroll(&self.ws.panels.nav)
                    .max_h_full()
                    .overflow_y_scroll(),
            )
            .child(
                content
                    .min_h_0()
                    .min_w_0()
                    .when(!compact, |d| d.h_full())
                    .id((
                        "settings-list",
                        if q.is_empty() {
                            page.category as usize
                        } else {
                            99
                        },
                    ))
                    .track_scroll(self.ws.panels.settings_scroll())
                    .overflow_y_scroll(),
            );
        let body = column().gap(s.gap()).flex_1().child(search).child(pane);
        self.frame(
            tr("Settings"),
            body,
            self.line()
                .child(self.note(tr(if h.config_error.is_some() {
                    "Settings need attention."
                } else {
                    "Saved automatically"
                })))
                .child(self.btn("Close", true, Event::Close)),
        )
    }
    fn setting_row(&self, i: usize, entry: &Entry) -> Div {
        let s = self.model.display_settings();
        if matches!(entry.control, Control::CustomColors) {
            return self.custom_colors(s);
        }
        let enabled = !matches!(entry.control, Control::AutosaveMinutes) || s.files.autosave;
        let skin = self.skin;
        let changed = entry.changed(s, Settings::default());
        let heading = self
            .stack()
            .flex_1()
            .min_w_0()
            .child(
                row()
                    .gap(skin.gap())
                    .when(changed, |r| {
                        r.child(
                            div()
                                .size(skin.px(6.))
                                .rounded_full()
                                .bg(color(skin.a.base)),
                        )
                    })
                    .child(
                        div()
                            .text_size(skin.px(13.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .debug_selector(|| entry.label.into())
                            .child(tr(entry.label)),
                    ),
            )
            .child(self.note(tr(entry.help)).text_size(skin.px(12.)))
            .when(!self.ws.panels.settings.query.trim().is_empty(), |d| {
                d.text_color(color(skin.a.selected_fg))
            });
        let reset = hint(
            self.button(
                if changed { "↺" } else { "" },
                Button::Icon,
                enabled && changed,
                setting(Op::Set(i, Box::default())),
            ),
            skin,
            tr("Reset to default").into(),
        );
        let narrow = self.panel_width() < 760. || matches!(entry.control, Control::ColorScheme);
        let width = if matches!(entry.control, Control::SignalPalette) {
            392.
        } else {
            328.
        };
        let controls = row()
            .gap(skin.gap())
            .when(narrow, |r| r.w_full())
            .when(!narrow, |r| r.w(skin.px(width)))
            .child(
                column()
                    .flex_1()
                    .child(self.setting_control(i, entry, s, enabled)),
            )
            .child(reset);
        let mut b = self
            .stack()
            .py(skin.gap())
            .border_t_1()
            .border_color(color(skin.p.hairline))
            .when(matches!(entry.control, Control::AutosaveMinutes), |r| {
                r.pl(skin.px(20.))
            })
            .child(
                (if narrow { column() } else { row() })
                    .gap(skin.gap())
                    .child(heading)
                    .child(controls),
            );
        if !enabled {
            b = b.child(self.note(tr("Enable autosave to edit the interval.")))
        }
        if matches!(entry.control, Control::Frequency) {
            let view = &self.model.editor.simulation.view;
            b = b.child(
                self.line()
                    .bg(color(skin.p.sunken))
                    .p(skin.gap())
                    .child(label(tr("Live")))
                    .child(self.note(view.status()))
                    .child(self.switch(
                        i,
                        tr("Automatic ticks"),
                        view.automatic_ticks,
                        view.has_clocks,
                        setting(Op::ToggleTicks),
                    ))
                    .when(!view.has_clocks, |d| {
                        d.child(self.note(tr("No clock in this circuit")))
                    }),
            );
        }
        if matches!(entry.control, Control::FontStyle) {
            b = b.child(
                label(tr("Input 输入  ·  0xA5"))
                    .font_family(s.default_font_family.family())
                    .bg(color(skin.p.sunken))
                    .p(skin.gap())
                    .text_size(skin.px(s.default_font_size.unwrap_or(14) as f32))
                    .line_height(skin.px(38.))
                    .when(s.default_font_bold, |l| {
                        l.font_weight(gpui::FontWeight::BOLD)
                    })
                    .when(s.default_font_italic, |l| l.italic()),
            );
        }
        b
    }
    fn setting_control(&self, i: usize, e: &Entry, mut s: Settings, enabled: bool) -> Div {
        let mut line = self.line();
        let set = |value| setting(Op::Set(i, Box::new(value)));
        if let Some((value, min, max)) = number(e, s) {
            if matches!(e.control, Control::FontSize) {
                let auto = s.default_font_size.is_none();
                let mut next = s;
                next.default_font_size =
                    auto.then_some(self.ws.panels.settings.manual.unwrap_or(14));
                line = line.child(self.segmented(
                    "font-size-mode",
                    [
                        (tr("Auto").into(), auto, set(if auto { s } else { next })),
                        (tr("Manual").into(), !auto, set(if auto { next } else { s })),
                    ],
                ));
                if auto {
                    return line;
                }
            }
            if matches!(e.control, Control::Frequency) {
                let items = slew_editor::simulation::frequency::PRESETS
                    .into_iter()
                    .map(|hz| {
                        Item::new(
                            format!("{hz} Hz"),
                            set(Settings {
                                tick_hz: TickHz::new(hz).unwrap(),
                                ..s
                            }),
                        )
                        .selected(value == hz)
                    })
                    .collect();
                line = line.child(row().w(self.skin.px(96.)).child(self.select(
                    Trigger::Setting(i),
                    tr("Presets").into(),
                    items,
                )));
            }
            return line
                .child(self.button(
                    "−",
                    Button::Secondary,
                    enabled && value > min,
                    setting(Op::Step(i, -1)),
                ))
                .child(row().w(self.skin.px(88.)).child(if enabled {
                    self.field(Input::Number(i), value.to_string(), 10)
                } else {
                    self.note(value.to_string())
                }))
                .child(self.button(
                    "+",
                    Button::Secondary,
                    enabled && value < max,
                    setting(Op::Step(i, 1)),
                ));
        }
        macro_rules! choices {
            ($field:ident, $options:expr, $v:ident, $label:expr) => {{
                for $v in $options {
                    let mut next = s;
                    next.$field = $v;
                    line = line.child(self.toggle($label, s.$field == $v, set(next)));
                }
            }};
        }
        match e.control {
            Control::Language => choices!(language, Language::ALL, v, v.name()),
            Control::Theme => {
                return self.segmented(
                    "theme-mode",
                    [ThemeMode::Light, ThemeMode::Dark].map(|theme| {
                        (
                            colors::mode_name(theme).into(),
                            s.theme == theme,
                            set(Settings { theme, ..s }),
                        )
                    }),
                );
            }
            Control::ColorScheme => return self.scheme_cards(i, s),
            Control::CustomColors => unreachable!("custom color section"),
            Control::Density => {
                for density in Density::ALL {
                    let metrics = density.metrics();
                    let sample =
                        column()
                            .gap(self.skin.px(metrics.gap.into()))
                            .children((0..2).map(|_| {
                                row()
                                    .w(self.skin.px(24.))
                                    .h(self.skin.px(metrics.row * 0.22))
                                    .rounded(self.skin.small())
                                    .bg(color(self.skin.p.muted))
                            }));
                    line = line.child(
                        self.toggle(
                            density.label(),
                            s.density == density,
                            set(Settings { density, ..s }),
                        )
                        .h(self.skin.px(40.))
                        .child(sample),
                    )
                }
            }
            Control::Accent => {
                for accent in Accent::ALL {
                    let a = accent.tones(s.theme);
                    line = line.child(
                        self.toggle(
                            accent.label(),
                            s.accent == accent,
                            set(Settings { accent, ..s }),
                        )
                        .child(
                            row()
                                .justify_center()
                                .rounded_full()
                                .size(self.skin.px(18.))
                                .bg(color(a.base))
                                .text_color(color(a.on_primary))
                                .when(s.accent == accent, |r| r.child("✓")),
                        ),
                    );
                }
            }
            Control::Scale => {
                let items = UiScale::ALL
                    .into_iter()
                    .map(|v| {
                        crate::workspace::Item::new(
                            format!("{}%", v.percent()),
                            set(Settings { ui_scale: v, ..s }),
                        )
                        .selected(s.ui_scale == v)
                    })
                    .collect();
                line = line
                    .child(row().w(self.skin.px(120.)).child(self.select(
                        crate::workspace::Trigger::Setting(i),
                        format!("{}%", s.ui_scale.percent()),
                        items,
                    )))
                    .when(s.ui_scale.percent() != 100, |r| {
                        r.child(self.button(
                            "100%",
                            Button::Ghost,
                            true,
                            setting(Op::Set(i, Box::default())),
                        ))
                    });
            }
            Control::MaxFrameRate => {
                use slew_editor::MaxFrameRate::*;
                line = line.child(self.segmented(
                    "max-frame-rate",
                    [(Hz60, "60 Hz"), (Hz120, "120 Hz"), (Vsync, "VSync")].map(|(rate, label)| {
                        (
                            tr(label).into(),
                            s.max_frame_rate == rate,
                            set(Settings {
                                max_frame_rate: rate,
                                ..s
                            }),
                        )
                    }),
                ));
            }
            Control::SignalPalette => return self.signal_choices(i, s),
            Control::Zoom => {
                line = line.child(self.segmented(
                    "default-zoom",
                    [DefaultZoom::Fit, DefaultZoom::Actual].map(|v| {
                        (
                            (if v == DefaultZoom::Fit {
                                tr("Fit to canvas")
                            } else {
                                "100%"
                            })
                            .into(),
                            s.default_zoom == v,
                            set(Settings {
                                default_zoom: v,
                                ..s
                            }),
                        )
                    }),
                ));
            }
            Control::ProbeRadix => {
                let radix = s.default_probe_radix;
                let sample = match radix {
                    Radix::Binary => "10100101",
                    Radix::Octal => "245",
                    Radix::Hex => "A5",
                    Radix::Signed => "-91",
                    Radix::Unsigned => "165",
                };
                let items = Radix::ALL
                    .into_iter()
                    .map(|v| {
                        Item::new(
                            tr(v.name()),
                            set(Settings {
                                default_probe_radix: v,
                                ..s
                            }),
                        )
                        .selected(radix == v)
                    })
                    .collect();
                line = line
                    .child(row().w(self.skin.px(172.)).child(self.select(
                        Trigger::Setting(i),
                        tr(radix.name()).into(),
                        items,
                    )))
                    .child(keycap(self.skin, sample.into()))
            }
            Control::GateSize => {
                line = line.child(self.segmented(
                    "gate-size",
                    [GateSize::Narrow, GateSize::Medium, GateSize::Wide].map(|v| {
                        (
                            tr(v.name()).into(),
                            s.default_gate_size == v,
                            set(Settings {
                                default_gate_size: v,
                                ..s
                            }),
                        )
                    }),
                ));
            }
            Control::FontFamily => {
                choices!(
                    default_font_family,
                    [FontPreset::Dialog, FontPreset::Monospace, FontPreset::Serif],
                    v,
                    tr(v.family())
                )
            }
            Control::Toggle(f) => {
                let on = *f(&mut s);
                *f(&mut s) = !on;
                line = line.child(self.switch(
                    i,
                    tr(if on { "On" } else { "Off" }),
                    on,
                    enabled,
                    set(s),
                ))
            }
            Control::FontStyle => {
                line = line
                    .child(hint(
                        self.toggle(
                            "B",
                            s.default_font_bold,
                            set(Settings {
                                default_font_bold: !s.default_font_bold,
                                ..s
                            }),
                        )
                        .font_weight(gpui::FontWeight::BOLD),
                        self.skin,
                        tr("Bold").into(),
                    ))
                    .child(hint(
                        self.toggle(
                            "I",
                            s.default_font_italic,
                            set(Settings {
                                default_font_italic: !s.default_font_italic,
                                ..s
                            }),
                        )
                        .italic(),
                        self.skin,
                        tr("Italic").into(),
                    ));
            }
            Control::FontSize
            | Control::RecentLimit
            | Control::AutosaveMinutes
            | Control::Frequency
            | Control::Integer(..) => unreachable!("numeric setting"),
        }
        line
    }
    pub(super) fn copy_line(&self, text: &str) -> Div {
        self.line()
            .child(
                label(middle(
                    text,
                    ((self.panel_width().min(if self.ws.panels.host.is_some() {
                        480.
                    } else {
                        940.
                    }) - 190.)
                        / 8.)
                        .max(12.) as usize,
                ))
                .flex_1(),
            )
            .child(hint(
                self.btn(
                    if self.ws.panels.settings.copied.as_deref() == Some(text) {
                        "Copied"
                    } else {
                        "Copy path"
                    },
                    true,
                    Event::Settings(Op::Copy(text.into())),
                ),
                self.skin,
                text.into(),
            ))
    }
    fn advanced(&self) -> Div {
        let mut b = self.section(tr("Configuration"));
        if let Some(p) = &self.model.host.config_path {
            b = b.child(self.copy_line(p))
        } else {
            b = b.child(tr("User configuration directory is unavailable."))
        }
        let transfer = "Transfer preferences as JSON. Recent projects, window geometry and panel layout stay on this computer.";
        let reset =
            "Restore default preferences. Your current circuit and workspace layout are preserved.";
        b.child(
            self.line()
                .child(self.btn(
                    "Export settings…",
                    true,
                    Event::File(FileAction::Settings(SettingsFileAction::Export)),
                ))
                .child(self.btn(
                    "Import settings…",
                    true,
                    Event::File(FileAction::Settings(SettingsFileAction::Import)),
                )),
        )
        .child(self.note(tr(transfer)))
        .child(self.confirm(
            Confirm::Defaults,
            "Reset all",
            "Reset all settings to their defaults?",
        ))
        .child(self.note(tr(reset)))
    }
    fn recent_projects(&self) -> Div {
        let mut b = self.section(tr("Recent Projects"));
        if self.model.recent.is_empty() {
            b = b.child(tr("No recent projects"))
        }
        for (i, path) in self
            .model
            .recent
            .iter()
            .take(self.model.settings.workspace.recent_limit)
            .enumerate()
        {
            let file = std::path::Path::new(path);
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            let dir = file.parent().unwrap_or(file).to_string_lossy();
            b = b.child(hint(
                self.button(
                    "",
                    Button::Ghost,
                    true,
                    Action::Panel(Event::File(FileAction::OpenRecent(i))),
                )
                .justify_start()
                .h(self.skin.px(46.))
                .child(
                    column()
                        .child(label(name.as_ref()))
                        .child(self.note(middle(&dir, 56)).text_size(self.skin.px(11.))),
                )
                .max_w_full(),
                self.skin,
                path.clone(),
            ))
        }
        b.child(
            self.line()
                .child(self.btn(
                    "Clear recent",
                    !self.model.recent.is_empty(),
                    Event::File(FileAction::ClearRecent),
                ))
                .child(self.btn(
                    "Reset workspace layout",
                    true,
                    Event::Settings(Op::Host(PreferenceRequest::ResetLayout)),
                ))
                .when(self.ws.panels.settings.layout.is_some(), |r| {
                    r.child(self.btn("Undo layout reset", true, Event::Settings(Op::UndoLayout)))
                }),
        )
    }
    pub(super) fn recovery_details(&self, r: &RecoveryView) -> Div {
        let mut b = self.stack();
        b = match &r.state {
            SnapshotState::Empty => b.child(tr("No recovery snapshot")),
            SnapshotState::Available { source, saved_at } => b
                .child(source.clone().unwrap_or_else(|| tr("Untitled").into()))
                .child(self.note(tf!("Saved at {}", utc_time(*saved_at)))),
            SnapshotState::Damaged => b.child(tr("Damaged recovery snapshot")),
            SnapshotState::Unavailable { .. } => b.child(tr("Recovery storage unavailable")),
        };
        if let Some(error) = &r.error {
            b = b.child(self.warning(tr(error)));
            if let Some(path) = &r.directory {
                b = b.child(self.note(path))
            }
        }
        b
    }
    fn recovery_card(&self) -> Div {
        let r = &self.model.host.recovery;
        let mut b = self
            .section(tr("Recovery snapshot"))
            .child(self.recovery_details(r));
        if r.can_clear() {
            let retry = r.error.as_deref() == Some(RecoveryView::FOREIGN_OWNER);
            b = b.child(self.confirm(
                Confirm::Recovery,
                if retry { "Retry" } else { "Clear recovery" },
                "Delete this recovery copy?",
            ))
        } else if matches!(r.state, SnapshotState::Available { .. }) && r.error.is_none() {
            b = b.child(tr(RecoveryView::FOREIGN_OWNER))
        }
        b
    }
    pub(super) fn confirm(&self, c: Confirm, label: &str, question: &str) -> Div {
        let p = &self.ws.panels.settings;
        if p.confirm != Some(c)
            || (c == Confirm::Recovery && p.recovery.as_ref() != Some(&self.model.host.recovery))
        {
            return self
                .line()
                .child(self.btn(label, true, Event::Settings(Op::Confirm(Some(c)))));
        }
        let mut b = self.stack().child(tr(question).to_owned());
        if c == Confirm::Recovery && self.ws.document.dirty && self.model.settings.files.autosave {
            b = b.child(self.warning(tr(
                "Autosave is on. Clearing will also turn Autosave off so this copy stays removed.",
            )))
        }
        b.child(
            self.line()
                .child(self.btn("Cancel", true, Event::Settings(Op::Confirm(None))))
                .child(self.button(
                    tr(match c {
                        Confirm::Recovery => "Clear recovery",
                        Confirm::Defaults => "Reset all settings",
                        Confirm::Shortcuts => "Reset all shortcuts",
                    }),
                    Button::Danger,
                    true,
                    setting(Op::Apply(c)),
                )),
        )
    }
}
