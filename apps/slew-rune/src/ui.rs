use crate::symbols::{Mark, Symbol};
use crate::{
    MAC, SLOT,
    state::{Edit, State, mods},
};
use rune::{
    Color, Cursor, Cx, El, Phase, PointerButton, ScrollSpec, col, el, row, text,
    tok::{self, Theme, type_},
};
use slew_app::{
    dialogs::settings::{self, Op},
    input::{self, CursorKind, PointerButton as B, ScrollDelta},
    inspector::{Control, Form, Row, Value},
    menus::{self, Item},
    toolbar::{self, ToolbarLayout},
    workspace::{Action, Dialog, WorkspaceExt},
};
use slew_editor::drawing::icons::Icon;
use slew_editor::{
    Language, MaxFrameRate, PointF, ThemeMode,
    i18n::{tr, with_language},
    settings::registry::{Category, Control as Setting, REGISTRY},
};

mod menu;
mod panels;
mod sidebar;
const MENU_HEIGHT: f32 = 36.;
const STATUS_HEIGHT: f32 = 34.;
fn chrome(s: &State) -> Theme {
    let settings = s.m.display_settings();
    let resolved = slew_editor::ResolvedTheme::from(&settings);
    let p = resolved.palette;
    let color = |v: slew_editor::Rgba8| Color::srgba_u8(v.r, v.g, v.b, v.a);
    Theme {
        card: color(p.panel),
        bg: color(p.surface),
        text: color(p.ink),
        text_secondary: color(p.muted),
        separator: color(p.border),
        indicator: color(resolved.accent.base),
        knob: color(resolved.accent.on_primary),
        hover: color(p.inset),
        press: color(resolved.accent.hover),
        ..tok::theme(settings.theme == ThemeMode::Dark)
    }
}
fn label(t: Theme, caption: impl Into<String>) -> El {
    text(caption.into()).font(type_::LABEL).color(t.text)
}
fn section(t: Theme, caption: &str) -> El {
    text(caption)
        .font(type_::SECTION)
        .color(t.text_secondary)
        .mt(9.)
        .mb(5.)
}
fn control(t: Theme, name: &str, on: bool) -> El {
    row()
        .center()
        .px(8.)
        .h(27.)
        .min_h(27.)
        .radius(5.)
        .fill(if on { t.indicator } else { t.card })
        .hover(if on { t.press } else { t.hover })
        .cursor(Cursor::Pointer)
        .focusable(true)
        .keyboard_focus_only()
        .press_on_return()
        .focus_ring(1.5, 1., t.indicator)
        .label(name)
}
fn button(t: Theme, name: &str, on: bool) -> El {
    control(t, name, on).child(text(name).font(type_::LABEL).color(if on {
        t.knob
    } else {
        t.text
    }))
}
fn item(t: Theme, i: Item, caption: Option<&str>, at: [f32; 2]) -> El {
    let name = caption.unwrap_or(&i.label);
    let mut b = button(t, name, i.checked).help(format!("{}  {}", i.label, i.hint));
    if i.enabled {
        b = b
            .preserve_focus_on_press(matches!(i.action, Action::Menu(..)))
            .on_press(move |s: &mut State| s.act(i.action.clone(), at))
    } else {
        b = b.disabled(true).opacity(0.48)
    }
    b
}
fn bar(s: &State, t: Theme) -> El {
    let mut r = row()
        .h(MENU_HEIGHT)
        .min_h(MENU_HEIGHT)
        .center_y()
        .px(9.)
        .gap(2.)
        .fill(t.card);
    r = r.child(text("SLEW").font(type_::SECTION).color(t.indicator).mr(11.));
    if s.bar_index().is_some() {
        r = r
            .preserve_focus_on_press(true)
            .on_background_press(State::dismiss);
    }
    for (i, name) in menus::menu_bar_labels().iter().enumerate() {
        r = r.child(
            button(t, name, s.bar_index() == Some(i))
                .key(format!("menu{i}"))
                .preserve_focus_on_press(true)
                .press_on_down()
                .on_press(move |s: &mut State, tx: &mut rune::Tx| {
                    if s.bar_index() == Some(i) {
                        s.dismiss()
                    } else {
                        s.switch_bar(i, tx.focus_visible())
                    }
                })
                .hit()
                .on_pointer_move(move |s: &mut State, _| {
                    if s.bar_index().is_some_and(|active| active != i) {
                        s.switch_bar(i, false)
                    }
                }),
        );
    }
    let title = format!(
        "{}{}",
        s.doc.display_title(),
        if s.doc.dirty { " *" } else { "" }
    );
    r.child(el().key("space").grow(1.))
        .child(
            label(t, title)
                .key("title")
                .min_w(0.)
                .shrink()
                .truncate()
                .mr(12.),
        )
        .child(
            button(t, tr("Settings"), false)
                .key("settings")
                .on_press(|s: &mut State| s.act(Action::Dialog(Dialog::Settings), [0.; 2])),
        )
}
fn symbol_button(
    s: &State,
    t: Theme,
    i: Item,
    symbol: Symbol,
    caption: Option<&str>,
    description: Option<&str>,
) -> El {
    let mut hint = format!("{}  {}", i.label, i.hint).trim_end().to_owned();
    if let Some(details) = description {
        hint.push('\n');
        hint.push_str(details);
    }
    let mut b = control(t, &i.label, i.checked)
        .px(6.)
        .gap(4.)
        .help(hint)
        .child(symbol.view(s, i.checked));
    if let Some(title) = caption {
        b = b.child(
            label(t, title)
                .key("caption")
                .color(if i.checked { t.knob } else { t.text }),
        );
    }
    if i.enabled {
        b.preserve_focus_on_press(matches!(i.action, Action::Menu(..)))
            .on_press(move |s: &mut State| s.act(i.action.clone(), [0.; 2]))
    } else {
        b.disabled(true).opacity(0.45)
    }
}
fn tools(s: &State, t: Theme, w: f32) -> El {
    let plan = ToolbarLayout::compute(w, s.art());
    let separator = || el().size(1., 19.).fill(t.separator).mx(5.);
    let mut left = row().center_y().gap(2.);
    for (index, (_, i)) in toolbar::undo(&s.m, MAC, s.art()).into_iter().enumerate() {
        let mark = if index == 0 { Mark::Undo } else { Mark::Redo };
        left = left.child(
            symbol_button(s, t, i, Symbol::Mark(mark), None, None).key(format!("history{index}")),
        );
    }
    left = left.child(separator().key("separator"));
    let tool = |n, i: Item, symbol| {
        let key = if matches!(i.action, Action::Menu(..)) {
            "toolsMenu".into()
        } else {
            format!("tool{n}")
        };
        symbol_button(s, t, i, symbol, None, None).key(key)
    };
    let mut right = row().center_y().gap(3.);
    if s.art() {
        let a = toolbar::art_toolbar(&s.m, &plan);
        for (n, i) in a.tools.into_iter().enumerate() {
            let symbol = match i.action {
                Action::Draw(art) => Symbol::artwork(art),
                _ if i.checked => Symbol::artwork(s.m.appearance.tool),
                _ => Symbol::Icon(Icon::More),
            };
            left = left.child(tool(n, i, symbol));
        }
        right = right
            .child(item(t, a.snap, None, [0.; 2]).key("snap"))
            .child(
                symbol_button(
                    s,
                    t,
                    a.circuit,
                    Symbol::Icon(Icon::Chip),
                    Some(tr("Circuit layout")),
                    None,
                )
                .key("circuitView"),
            )
            .child(label(t, a.status).key("appearanceStatus"));
    } else {
        let tools = toolbar::circuit_toolbar(&s.m, MAC, &plan);
        for (n, b) in tools.tools.into_iter().enumerate() {
            if b.divider {
                left = left.child(separator().key("componentDivider"));
            }
            left = left.child(tool(n, b.item, Symbol::Icon(b.icon)));
        }
        left = left.child(
            symbol_button(s, t, tools.rotate, Symbol::Icon(Icon::Rotate), None, None).key("rotate"),
        );
        let sim = toolbar::sim_toolbar(&s.m, MAC, &plan);
        for (n, b) in sim.buttons.into_iter().enumerate() {
            use slew_editor::shortcuts::Command;
            let icon = match b.item.action {
                Action::Command(Command::Toggle) => {
                    Symbol::Mark(if s.m.editor.simulation.view.enabled {
                        Mark::Pause
                    } else {
                        Mark::Run
                    })
                }
                Action::Command(Command::Tick) => Symbol::Mark(Mark::Tick),
                Action::Command(Command::Reset) => Symbol::Icon(Icon::Restore),
                _ => Symbol::Mark(Mark::Auto),
            };
            right = right.child(
                symbol_button(s, t, b.item, icon, Some(b.caption), b.description)
                    .key(format!("sim{n}")),
            );
        }
        let menu = if plan.overflow {
            symbol_button(s, t, sim.menu, Symbol::Icon(Icon::More), None, None)
        } else {
            item(t, sim.menu, None, [0.; 2])
        };
        right = right.child(menu.key("simulationMenu"));
    }
    let mut r = if plan.wrapped {
        col().gap(4.)
    } else {
        row().center_y()
    };
    r = r.fill(t.card).px(10.).py(6.).child(left.key(if s.art() {
        "artTools"
    } else {
        "editTools"
    }));
    if !plan.wrapped {
        r = r.child(el().key("spacer").grow(1.));
    }
    r.child(right.key(if s.art() { "artActions" } else { "simActions" }))
}
fn footer(s: &State, t: Theme, w: f32) -> El {
    let plan = ToolbarLayout::compute(w, s.art());
    let sim = toolbar::sim_toolbar(&s.m, MAC, &plan);
    let status = item(t, sim.status, None, [0.; 2]).key("status");
    let v = &s.m.editor.simulation.view;
    let mut row = row()
        .h(STATUS_HEIGHT)
        .min_h(STATUS_HEIGHT)
        .px(9.)
        .center_y()
        .gap(5.)
        .fill(t.card)
        .child(status)
        .child(
            label(t, s.m.circuit_name())
                .key("circuitName")
                .min_w(0.)
                .shrink()
                .truncate(),
        )
        .child(label(t, format!("·   {} {}", v.ticks, tr("Ticks"))).key("ticks"));
    for (n, (_, rate)) in sim.rates.into_iter().enumerate() {
        row = row.child(
            label(t, rate)
                .key(format!("rate{n}"))
                .ml(if w > 800. { 10. } else { 2. }),
        );
    }
    row = row.child(el().key("spacer").grow(1.));
    if plan.zoom {
        row = row.child(label(t, format!("{:.0}%", s.view.camera.zoom * 100.)).key("zoomLabel"));
        let symbols = [
            Symbol::Icon(Icon::Minus),
            Symbol::Icon(Icon::Home),
            Symbol::Icon(Icon::Plus),
            Symbol::Mark(Mark::Fit),
        ];
        for (n, ((_, i), symbol)) in toolbar::zoom_buttons(MAC)
            .into_iter()
            .zip(symbols)
            .enumerate()
        {
            row = row.child(
                symbol_button(
                    s,
                    t,
                    i,
                    symbol,
                    (n == 3 && w > 820.).then(|| tr("Fit to canvas")),
                    None,
                )
                .key(format!("zoom{n}")),
            );
        }
    }
    row
}

fn canvas(s: &State) -> El {
    let sample = s.pointer.sample(s.view.camera, s.view.rect);
    let cursor = match s
        .hover
        .cursor_for(&sample, s.pointer.captured(), None)
        .unwrap_or_default()
    {
        CursorKind::Default => Cursor::Default,
        CursorKind::Crosshair => Cursor::Crosshair,
        CursorKind::PointingHand => Cursor::Pointer,
        CursorKind::Grab => Cursor::Grabbing,
        CursorKind::OpenHand => Cursor::Grab,
        CursorKind::IBeam => Cursor::Text,
        CursorKind::ResizeUpLeftDownRight => Cursor::ResizeNwse,
        CursorKind::ResizeUpRightDownLeft => Cursor::ResizeNesw,
    };
    rune::effect(SLOT)
        .key("canvas")
        .grow(1.)
        .min_w(0.)
        .h_full()
        .hit()
        .cursor(cursor)
        .label(tr("Circuit layout"))
        .pointer_buttons([PointerButton::Middle])
        .on_drag(|s: &mut State, d, tx| {
            if d.cancelled() {
                s.m.blur();
                s.pointer = Default::default();
                s.update_hover();
                return;
            }
            if d.phase == Phase::Down {
                tx.blur();
            }
            s.pointer.mods = input::modifiers(mods(tx.mods()), MAC);
            s.drag(
                d.phase,
                if tx.button() == PointerButton::Middle {
                    B::Middle
                } else {
                    B::Left
                },
                PointF::new(d.x, d.y),
                d.clicks as usize,
            );
        })
        .on_secondary_press_local(|s: &mut State, p, tx| {
            tx.blur();
            let pos = PointF::new(p.x, p.y);
            s.drag(Phase::Down, B::Right, pos, 1);
            s.drag(Phase::Up, B::Right, pos, 1);
        })
        .on_pointer_move_local(|s: &mut State, p, tx| {
            if !s.pointer.captured() {
                s.pointer.mods = input::modifiers(mods(tx.mods()), MAC);
                s.pointer.at = Some(PointF::new(p.x, p.y));
                s.update_hover();
            }
        })
        .on_hover_change(|s: &mut State, over, _| {
            if !over && !s.pointer.captured() {
                s.pointer.at = None;
                s.update_hover();
            }
        })
        .on_wheel(|s: &mut State, w, _| {
            let delta = w
                .ticks
                .map_or(ScrollDelta::Pixels(w.dy), ScrollDelta::Lines);
            s.pointer.zoom(
                &mut s.view,
                PointF::new(w.x, w.y),
                input::scroll(delta),
                s.m.settings.invert_wheel_zoom,
            );
            s.update_hover();
            true
        })
}

fn marked(s: &State) -> String {
    s.ime
        .marked_text_range()
        .and_then(|r| s.ime.text_for_range(r))
        .unwrap_or_default()
}
fn edit_field(s: &State, t: Theme, slot: usize, key: Edit, val: String) -> El {
    panels::field(s, t, key, &val, &format!("prop{slot}"), 115.)
}
fn inspector(s: &State, t: Theme) -> El {
    use slew_editor::editor::Tool;
    let mut rows = Form::build(&s.m).rows.into_iter();
    let title = match rows.next() {
        Some(Row::Header(title)) => title,
        _ => tr("Inspector").into(),
    };
    let mut header = row()
        .key("inspectorHeader")
        .center_y()
        .min_h(32.)
        .px(8.)
        .gap(5.)
        .child(
            text(title)
                .key("title")
                .font(type_::SECTION)
                .color(t.text)
                .grow(1.)
                .min_w(0.)
                .shrink()
                .truncate(),
        );
    if !s.art()
        && let Some(c) = Form::target(&s.m)
    {
        let placement = matches!(s.m.editor.tool, Tool::Place(_));
        if !placement {
            header = header.child(
                label(t, format!("#{} {}", c.id, c.label))
                    .key("target")
                    .color(t.text_secondary)
                    .shrink()
                    .min_w(0.)
                    .truncate(),
            );
        }
        header = header.child(
            row()
                .key("badge")
                .px(6.)
                .py(3.)
                .radius(5.)
                .fill(t.bg)
                .child(
                    label(t, tr(if placement { "Placement" } else { "Live" })).color(t.indicator),
                ),
        );
    }
    let issues = s.m.editor.simulation.view.issues.len();
    if issues > 0 {
        let c = slew_editor::ResolvedTheme::from(&s.m.display_settings())
            .palette
            .danger;
        header = header.child(
            button(t, &format!("! {issues}"), true)
                .key("revealIssues")
                .fill(Color::srgba_u8(c.r, c.g, c.b, c.a))
                .help(tr("Issues"))
                .on_press(|s: &mut State| s.act(Action::Issues, [0.; 2])),
        );
    }
    let mut panel = col()
        .grow(1.)
        .min_h(0.)
        .shrink()
        .padding(8.)
        .gap(4.)
        .scroll(ScrollSpec::default());
    let target = slew_app::inspector::target_id(&s.m);
    s.fields.inspector(&target);
    let mut hidden = false;
    for (n, row_data) in rows.enumerate() {
        let key = match &row_data {
            Row::Section(id, _) => format!("section-{id}"),
            Row::Field(slot, ..) => format!("field-{slot}"),
            Row::Argument(id, key, ..) => format!("argument-{id}-{key}"),
            Row::Input(id, ..) => format!("input-{id}"),
            Row::Button(_, Action::Target(slew_editor::appearance::Target::Port(id)), _) => {
                format!("port-{id}")
            }
            _ => format!("row-{n}"),
        };
        let child = match row_data {
            Row::Section(id, title) => {
                hidden = s.shell.collapsed.contains(&id);
                item(
                    t,
                    Item::new(
                        format!("{}   {title}", if hidden { "▸" } else { "▾" }),
                        Action::Section(id),
                    ),
                    None,
                    [0.; 2],
                )
            }
            _ if hidden => continue,
            Row::Header(title) => section(t, &title),
            Row::Button(ref title, Action::Target(slew_editor::appearance::Target::Port(_)), _)
                if !slew_app::workspace::catalogue::matches(
                    title,
                    &s.shell.ports.to_lowercase(),
                ) =>
            {
                continue;
            }
            Row::Note(v) | Row::Error(v) => label(t, v).wrap().w_full(),
            Row::Button(title, a, enabled) => item(
                t,
                Item::new(title.clone(), a).enabled(enabled),
                Some(&settings::middle(&title, 29)),
                [0.; 2],
            ),
            Row::Field(slot, name, control) => {
                let field = match control {
                    Control::Text(value, n, multi) => {
                        edit_field(s, t, slot, Edit::Text(slot, n, multi), value)
                    }
                    Control::Number(n) => edit_field(s, t, slot, Edit::Number(slot, n), n.format()),
                    Control::Check(on) => item(
                        t,
                        Item::new(
                            if on { "✓" } else { "–" },
                            Action::Property(slot, Value::Check(!on)),
                        )
                        .selected(on),
                        None,
                        [0.; 2],
                    ),
                    Control::Choice(names, i) => {
                        let len = names.len().max(1);
                        let v = names.get(i).map_or("", String::as_str);
                        item(
                            t,
                            Item::new(
                                settings::middle(v, 15),
                                Action::Property(slot, Value::Index((i + 1) % len)),
                            ),
                            None,
                            [0.; 2],
                        )
                    }
                    Control::Facing(i) => item(
                        t,
                        Item::new(
                            ["→", "↓", "←", "↑"][i % 4],
                            Action::Property(slot, Value::Index((i + 1) % 4)),
                        ),
                        None,
                        [0.; 2],
                    ),
                    Control::Color(bytes) => row()
                        .gap(4.)
                        .center_y()
                        .child(panels::field(
                            s,
                            t,
                            Edit::Color(slot, bytes.len()),
                            &panels::hex(&bytes),
                            &format!("prop{slot}"),
                            84.,
                        ))
                        .child(
                            panels::swatch(&bytes)
                                .key(format!("color{slot}"))
                                .cursor(Cursor::Pointer)
                                .label(tr("Color"))
                                .on_press(move |s: &mut State| {
                                    s.act(Action::PickColor(slot, bytes.clone()), [0.; 2])
                                }),
                        ),
                };
                row()
                    .center_y()
                    .min_h(30.)
                    .justify_between()
                    .child(
                        label(t, name.clone())
                            .min_w(0.)
                            .shrink()
                            .truncate()
                            .help(name),
                    )
                    .child(field)
            }
            other => sidebar::extra(s, t, n, other),
        };
        panel = panel.child(child.key(format!("{target}-{key}")));
    }
    col()
        .key("inspector")
        .grow(1.)
        .min_h(0.)
        .shrink()
        .fill(t.card)
        .child(header)
        .child(el().key("rule").h(1.).fill(t.separator))
        .child(panel.key(format!("form-{target}")))
}
fn settings_modal(s: &State, t: Theme, w: f32, h: f32) -> El {
    let (width, height) = ((w - 32.).min(756.), (h - 40.).min(536.));
    let page = &s.panels.settings;
    let mut categories = col().gap(4.).w(174.).h_full().scroll(ScrollSpec::default());
    for (i, c) in Category::ALL.into_iter().enumerate() {
        categories = categories.child(
            button(t, c.label(), page.category == c && page.query.is_empty())
                .key(format!("category{i}"))
                .on_press(move |s: &mut State| s.setting(Op::Category(c))),
        );
    }
    let mut content = col()
        .grow(1.)
        .min_w(0.)
        .gap(10.)
        .h_full()
        .scroll(ScrollSpec::default());
    let query = page.query.trim().to_lowercase();
    let current = s.m.settings;
    let mut entries: Vec<_> = REGISTRY.iter().enumerate().collect();
    entries.sort_by_key(|(_, e)| {
        !matches!(
            e.control,
            Setting::Language | Setting::Theme | Setting::MaxFrameRate
        )
    });
    for (i, e) in entries {
        if !settings::visible(e, page.category, &query, current) {
            continue;
        }
        let mut controls = row().gap(4.).center_y();
        let mut choice = |key: &str, name: &str, next: slew_editor::Settings| {
            controls = std::mem::replace(&mut controls, row()).child(
                button(t, name, current == next)
                    .key(key.to_string())
                    .on_press(move |s: &mut State| s.setting(Op::Set(i, Box::new(next)))),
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
                            ..current
                        },
                    );
                }
            }
            Setting::Theme => {
                for (k, name, theme) in [
                    ("light", "Light", ThemeMode::Light),
                    ("dark", "Dark", ThemeMode::Dark),
                ] {
                    choice(k, tr(name), slew_editor::Settings { theme, ..current });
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
                            ..current
                        },
                    );
                }
            }
            Setting::Toggle(f) => {
                let mut next = current;
                let flag = f(&mut next);
                let v = *flag;
                *flag = !v;
                controls = controls.child(
                    button(t, if v { "✓" } else { "–" }, v)
                        .on_press(move |s: &mut State| s.setting(Op::Set(i, Box::new(next)))),
                );
            }
            Setting::ColorScheme => {
                let all = slew_editor::ColorScheme::ALL;
                let n = all.iter().position(|c| *c == current.color_scheme).unwrap();
                choice(
                    "scheme",
                    tr(current.color_scheme.name()),
                    slew_editor::Settings {
                        color_scheme: all[(n + 1) % all.len()],
                        ..current
                    },
                );
            }
            Setting::Accent => {
                for (n, accent) in slew_editor::Accent::ALL.into_iter().enumerate() {
                    choice(
                        &format!("accent{n}"),
                        accent.label(),
                        slew_editor::Settings { accent, ..current },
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
                            ..current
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
                        tr(name),
                        slew_editor::Settings {
                            default_zoom,
                            ..current
                        },
                    );
                }
            }
            Setting::ProbeRadix => {
                let all = slew_core::Radix::ALL;
                let n = all
                    .iter()
                    .position(|c| *c == current.default_probe_radix)
                    .unwrap();
                choice(
                    "radix",
                    tr(current.default_probe_radix.name()),
                    slew_editor::Settings {
                        default_probe_radix: all[(n + 1) % all.len()],
                        ..current
                    },
                );
            }
            Setting::FontFamily => {
                use slew_editor::FontPreset::*;
                for default_font_family in [Dialog, Monospace, Serif] {
                    choice(
                        default_font_family.family(),
                        default_font_family.family(),
                        slew_editor::Settings {
                            default_font_family,
                            ..current
                        },
                    );
                }
            }
            Setting::FontStyle => {
                for (k, name, bold, italic) in [
                    ("plain", "Plain", false, false),
                    ("bold", "Bold", true, false),
                    ("italic", "Italic", false, true),
                    ("boldItalic", "Bold italic", true, true),
                ] {
                    choice(
                        k,
                        tr(name),
                        slew_editor::Settings {
                            default_font_bold: bold,
                            default_font_italic: italic,
                            ..current
                        },
                    );
                }
            }
            Setting::GateSize => {
                use slew_core::GateSize::*;
                for default_gate_size in [Narrow, Medium, Wide] {
                    choice(
                        default_gate_size.name(),
                        tr(default_gate_size.name()),
                        slew_editor::Settings {
                            default_gate_size,
                            ..current
                        },
                    );
                }
            }
            Setting::Frequency
            | Setting::FontSize
            | Setting::Integer(..)
            | Setting::RecentLimit
            | Setting::AutosaveMinutes => {
                if let Some(n) = settings::spin(i, current) {
                    controls = controls
                        .child(
                            button(t, "−", false)
                                .key("decrement")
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
                                .on_press(move |s: &mut State| s.setting(Op::Step(i, 1))),
                        )
                }
            }
            Setting::CustomColors => {
                let theme = slew_editor::ResolvedTheme::from(&current);
                controls = col().gap(5.);
                for (group, slots) in settings::colors::groups() {
                    controls = controls.child(section(t, tr(group)).key(format!("group-{group}")));
                    for &slot in slots {
                        let rgb = theme.color(slot).channels();
                        controls = controls.child(
                            row()
                                .key(slot.key())
                                .min_h(28.)
                                .center_y()
                                .gap(6.)
                                .child(label(t, tr(slew_editor::theme::slot_label(slot))).w(120.))
                                .child(panels::swatch(&rgb))
                                .child(panels::field(
                                    s,
                                    t,
                                    Edit::Panel(slew_app::dialogs::Input::ThemeColor(slot)),
                                    &panels::hex(&rgb),
                                    &format!("theme-{}", slot.key()),
                                    95.,
                                ))
                                .child(button(t, tr("Reset"), false).key("reset").on_press(
                                    move |s: &mut State| s.setting(Op::ResetColors(Some(slot))),
                                )),
                        );
                    }
                }
            }
            Setting::Density => {
                for (n, density) in slew_editor::Density::ALL.into_iter().enumerate() {
                    choice(
                        &format!("density{n}"),
                        density.label(),
                        slew_editor::Settings { density, ..current },
                    );
                }
            }
            Setting::Scale => continue,
        }
        content = content.child(
            col()
                .key(e.key)
                .gap(7.)
                .padding(13.)
                .radius(8.)
                .fill(t.bg)
                .child(label(t, tr(e.label)))
                .child(
                    text(tr(e.help))
                        .font(type_::LABEL)
                        .color(t.text_secondary)
                        .wrap(),
                )
                .child(controls),
        );
    }
    if page.category == Category::Shortcuts || !query.is_empty() {
        for cmd in slew_editor::shortcuts::Command::ALL {
            if !slew_app::dialogs::bindings::matches(cmd, &query) {
                continue;
            }
            let capture = page.bindings.capture == Some(cmd);
            let shortcut = if capture {
                "…".into()
            } else {
                current.shortcuts.get(cmd).label(MAC)
            };
            content = content.child(
                row()
                    .key(format!("bind-{}", cmd.id()))
                    .center_y()
                    .justify_between()
                    .child(label(t, tr(cmd.label())))
                    .child(
                        button(t, &shortcut, capture)
                            .on_press(move |s: &mut State| s.setting(Op::Capture(cmd))),
                    ),
            );
        }
    }
    use slew_app::dialogs::{Event, settings::Confirm};
    use slew_editor::{FileAction, SettingsFileAction};
    if let Some(c) = page.confirm {
        let label_key = match c {
            Confirm::Defaults => "Restore defaults?",
            Confirm::Shortcuts => "Reset shortcuts?",
            Confirm::Recovery => "Clear recovery?",
        };
        categories = categories
            .child(label(t, tr(label_key)).key("confirmation").wrap())
            .child(
                button(t, tr("Cancel"), false)
                    .key("keepSettings")
                    .on_press(|s: &mut State| s.setting(Op::Confirm(None))),
            )
            .child(
                button(t, tr("Confirm"), true)
                    .key("confirmSettings")
                    .on_press(move |s: &mut State| s.setting(Op::Apply(c))),
            );
    } else {
        categories = categories.child(
            button(t, tr("Reset workspace layout"), false)
                .key("resetLayout")
                .on_press(|s: &mut State| {
                    s.setting(Op::Host(slew_app::dialogs::PreferenceRequest::ResetLayout))
                }),
        );
        if page.layout.is_some() {
            categories = categories.child(
                button(t, tr("Undo layout reset"), false)
                    .key("undoLayout")
                    .on_press(|s: &mut State| s.setting(Op::UndoLayout)),
            );
        }
        for (name, key, file) in [
            (
                "Import settings",
                "importSettings",
                SettingsFileAction::Import,
            ),
            (
                "Export settings",
                "exportSettings",
                SettingsFileAction::Export,
            ),
        ] {
            categories = categories.child(button(t, tr(name), false).key(key).on_press(
                move |s: &mut State| {
                    s.act(
                        Action::Panel(Event::File(FileAction::Settings(file))),
                        [0.; 2],
                    )
                },
            ));
        }
        for (name, key, confirm, show) in [
            (
                "Restore defaults",
                "restoreSettings",
                Confirm::Defaults,
                true,
            ),
            (
                "Reset shortcuts",
                "restoreBindings",
                Confirm::Shortcuts,
                page.category == Category::Shortcuts,
            ),
            (
                "Clear recovery",
                "clearRecovery",
                Confirm::Recovery,
                settings::recovery_visible(page.category, &query) && s.m.host.recovery.can_clear(),
            ),
        ] {
            if show {
                categories = categories.child(
                    button(t, tr(name), false)
                        .key(key)
                        .on_press(move |s: &mut State| s.setting(Op::Confirm(Some(confirm)))),
                );
            }
        }
    }
    let search = panels::field(s, t, Edit::Search, &page.query, "search", 212.);
    let header = row()
        .key("settingsHeader")
        .center_y()
        .gap(10.)
        .child(text(tr("Settings")).font(type_::TITLE).color(t.text))
        .child(el().grow(1.))
        .child(search)
        .child(
            button(t, "×", false)
                .key("dismiss")
                .on_press(State::dismiss),
        );
    col()
        .key("dialog")
        .absolute((w - width) * 0.5, (h - height) * 0.5)
        .size(width, height)
        .fill(t.card)
        .radius(13.)
        .padding(20.)
        .hit()
        .gap(16.)
        .child(header)
        .child(
            row()
                .gap(18.)
                .grow(1.)
                .min_h(0.)
                .key("settingsBody")
                .child(categories.key("categories"))
                .child(content.key("settingsList")),
        )
}
fn overlay(s: &State, t: Theme, w: f32, h: f32) -> El {
    let scrim = el()
        .key("scrim")
        .absolute(0., 0.)
        .size(w, h)
        .hit()
        .on_press(State::dismiss);
    let mut root = el().absolute(0., 0.).size(w, h);
    if let Some(p) = &s.popup {
        return menu::stack(p, t, w, h);
    }
    if s.blocked() {
        root = root.child(scrim.fill(Color {
            r: 0.,
            g: 0.,
            b: 0.,
            a: 0.34,
        }));
        if s.panels.host.is_none()
            && s.shell.modal.is_none()
            && s.panels.page == Some(Dialog::Settings)
        {
            return root.child(settings_modal(s, t, w, h));
        }
        return root.child(panels::dialog(s, t, w, h));
    }
    root
}
fn tooltip(s: &State, t: Theme, w: f32, h: f32) -> Option<El> {
    let p = s.pointer.at?;
    let title = s.hover.tooltip.as_ref()?;
    if s.pointer.captured() {
        return None;
    }
    let lines: Vec<_> = title
        .lines()
        .take(6)
        .map(|l| settings::middle(l, 28))
        .collect();
    let width = (26.
        + lines
            .iter()
            .map(|l| {
                l.chars()
                    .map(|c| if c.is_ascii() { 10 } else { 14 })
                    .sum::<usize>()
            })
            .max()
            .unwrap_or(0) as f32)
        .min(w - 20.);
    let height = 18. + lines.len() as f32 * 19.;
    let near = |v: f32, span: f32, max: f32| {
        if v + span + 18. > max {
            (v - span - 10.).max(4.)
        } else {
            v + 12.
        }
    };
    let mut tip = col()
        .key("tip")
        .absolute(
            near(s.slot[0] + p.x, width, w),
            near(s.slot[1] + p.y, height, h),
        )
        .size(width, height)
        .padding(9.)
        .gap(2.)
        .radius(6.)
        .border(1., t.card_border)
        .fill(t.card)
        .shadow(5., 14., t.shadow);
    for (i, l) in lines.into_iter().enumerate() {
        tip = tip.child(label(t, l).key(format!("line{i}")));
    }
    Some(tip)
}
pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let (w, h) = cx.window_size();
    with_language(s.m.language(), || {
        let t = chrome(s);
        s.symbols.borrow_mut().begin(s, cx.env().scale);
        let tools_height = if ToolbarLayout::compute(w, s.art()).wrapped {
            70.
        } else {
            39.
        };
        let center =
            sidebar::workspace(s, t, w, h - MENU_HEIGHT - STATUS_HEIGHT - tools_height - 3.);
        let background = |el: El| {
            if s.blocked() { el.inert() } else { el }
        };
        let mut root = col()
            .key("workbench")
            .w_full()
            .h_full()
            .fill(if s.m.settings.theme == ThemeMode::Dark {
                Color::srgb(0x394152)
            } else {
                Color::srgb(0xdce2ea)
            })
            .gap(1.)
            .child(background(bar(s, t).key("menubar")))
            .child(background(tools(s, t, w).h(tools_height).key("toolbar")))
            .child(background(center.key("workspace")))
            .child(background(footer(s, t, w).key("footer")));
        if s.blocked() || s.popup.is_some() {
            root = root.child(overlay(s, t, w, h).key("overlay"));
        } else if let Some(drag) = s.placement {
            if let Some(at) = drag.at {
                let inside = crate::placement::Placement::snapped(s, at).is_some();
                root = root.child(
                    row()
                        .key("dragGhost")
                        .inert()
                        .center_y()
                        .gap(5.)
                        .radius(6.)
                        .padding(5.)
                        .fill(t.card)
                        .border(1., t.indicator)
                        .shadow(5., 12., t.shadow)
                        .anchored_rect(
                            [at[0], at[1], 0., 0.],
                            rune::Side::Bottom,
                            rune::Align::Start,
                            12.,
                        )
                        .child(
                            label(t, if inside { "+" } else { "×" })
                                .key("mark")
                                .color(t.indicator),
                        )
                        .child(drag.symbol.view(s, false)),
                );
            }
        } else if let Some(tip) = tooltip(s, t, w, h) {
            root = root.child(tip);
        }
        if s.edit.is_none()
            && !s.blocked()
            && let Some(r) = input::caret_bounds(&s.m, s.view, s.view.rect)
        {
            root = root.child(
                el().absolute(s.slot[0] + r.min.x, s.slot[1] + r.min.y)
                    .size(1., 16.)
                    .key("canvasIme")
                    .ime_cursor()
                    .child(label(t, marked(s))),
            );
        }
        s.fields.end_view();
        root
    })
}
