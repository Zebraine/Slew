use crate::symbols::{Mark, Symbol};
use crate::{
    MAC, SLOT,
    state::{Edit, State, mods},
};
use rune::{
    Color, Cursor, Cx, El, Phase, PointerButton, ScrollSpec, col, el, memo, row, text,
    tok::{self, type_},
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

mod dialog;
pub mod hints;
use hints::{Hint, tooltip};
mod menu;
mod panels;
pub(crate) use panels::hex;
pub mod performance;
mod preferences;
mod sidebar;
#[derive(Clone, Copy)]
pub(crate) struct Theme {
    colors: tok::Theme,
    pub bar: Color,
    pub control_fill: Color,
    pub control_border: Color,
    pub accent_text: Color,
    pub focus: Color,
    pub danger: Color,
    pub selected: Color,
    pub pressed: Color,
    pub disabled_opacity: f32,
    scale: f32,
    pub gap: f32,
    pub row: f32,
    menu: f32,
    status: f32,
    font_scale: f32,
}
impl std::ops::Deref for Theme {
    type Target = tok::Theme;
    fn deref(&self) -> &Self::Target {
        &self.colors
    }
}
impl Theme {
    pub(crate) fn font(self, mut style: tok::TextStyle) -> tok::TextStyle {
        style.size *= self.font_scale;
        style.line_height *= self.font_scale;
        style
    }
}

pub(crate) fn chrome(s: &State) -> Theme {
    let settings = s.m.display_settings();
    let resolved = slew_editor::ResolvedTheme::from(&settings);
    let p = resolved.palette;
    let color = |v: slew_editor::Rgba8| Color::srgba_u8(v.r, v.g, v.b, v.a);
    let m = settings.density.metrics();
    let scale = f32::from(settings.ui_scale.percent()) / 100.;
    Theme {
        control_fill: color(p.panel),
        control_border: color(p.outline),
        bar: color(p.chrome),
        accent_text: color(resolved.accent.selected_fg),
        selected: color(resolved.accent.selected),
        pressed: color(resolved.accent.primary_pressed),
        focus: color(resolved.accent.focus_ring),
        danger: color(p.danger),
        // Alpha blending loses more contrast against light surfaces.
        disabled_opacity: if settings.theme == ThemeMode::Dark {
            0.62
        } else {
            0.84
        },
        scale,
        gap: f32::from(m.gap) * scale,
        menu: (m.menu + 6.) * scale,
        status: (m.zoom_bar - 6.) * scale,
        row: (m.control - 1.) * scale,
        font_scale: scale * (m.control / 28.).sqrt(),
        colors: tok::Theme {
            card: color(p.panel),
            card_border: color(p.border_strong).mix(color(p.outline), 0.15),
            control_track: color(p.outline),
            bg: color(p.surface),
            text: color(p.ink),
            text_secondary: color(p.muted),
            separator: color(p.border),
            indicator: color(resolved.accent.base),
            knob: color(resolved.accent.on_primary),
            hover: color(resolved.accent.soft),
            press: color(resolved.accent.hover),
            ..tok::theme(settings.theme == ThemeMode::Dark)
        },
    }
}
fn label(t: Theme, caption: impl Into<String>) -> El {
    text(caption.into())
        .font(t.font(type_::LABEL))
        .color(t.text)
}
fn section(t: Theme, caption: &str) -> El {
    text(caption)
        .font(t.font(type_::SECTION))
        .color(t.text_secondary)
        .mt(9.)
        .mb(5.)
}
trait Availability {
    fn unavailable(self, t: Theme, disabled: bool) -> Self;
}
impl Availability for El {
    fn unavailable(self, t: Theme, disabled: bool) -> Self {
        if disabled {
            self.disabled(true)
                .opacity(t.disabled_opacity)
                .cursor(Cursor::Default)
        } else {
            self
        }
    }
}

fn control(t: Theme, name: &str, on: bool) -> El {
    flat_control(t, name, on)
        .fill(if on { t.indicator } else { t.control_fill })
        .border(1., if on { t.press } else { t.control_border })
}

fn flat_control(t: Theme, name: &str, on: bool) -> El {
    let control = row()
        .center()
        .px(2. * t.gap)
        .h(t.row)
        .min_h(t.row)
        .radius(5.)
        .hover_fill(if on { t.press } else { t.hover })
        .press_fill(if on { t.pressed } else { t.selected })
        .cursor(Cursor::Pointer)
        .focusable(true)
        .keyboard_focus_only()
        .press_on_return()
        .focus_ring(2., 1., t.focus)
        .label(name);
    if on {
        control.fill(t.indicator)
    } else {
        control
    }
}
fn checkbox(t: Theme, checked: bool, name: &str) -> El {
    let side = (20. * t.scale).round();
    let square = control(t, name, checked)
        .role("checkbox")
        .checked(checked)
        .px(0.)
        .size(side, side)
        .min_w(side)
        .min_h(side)
        .max_w(side)
        .max_h(side)
        .radius(4.);
    if checked {
        square.child(label(t, "✓").key("mark").color(t.knob))
    } else {
        square
    }
}

fn labeled_checkbox(
    t: Theme,
    checked: bool,
    name: &str,
    key: &str,
    toggle: impl Fn(&mut State) + Clone + 'static,
) -> El {
    row()
        .key(format!("{key}Row"))
        .center_y()
        .gap(t.gap)
        .child(
            checkbox(t, checked, name)
                .key(key.to_owned())
                .on_press(toggle.clone()),
        )
        .child(
            label(t, name)
                .key("caption")
                .cursor(Cursor::Pointer)
                .on_press(toggle),
        )
}

fn button(t: Theme, name: &str, on: bool) -> El {
    control(t, name, on).child(
        text(name)
            .key("caption")
            .font(t.font(type_::LABEL))
            .color(if on { t.knob } else { t.text }),
    )
}
fn item(t: Theme, i: Item, caption: Option<&str>, at: [f32; 2]) -> El {
    let name = caption.unwrap_or(&i.label);
    let mut b = button(t, name, i.checked).help(format!("{}  {}", i.label, i.hint));
    if i.enabled {
        b = b
            .preserve_focus_on_press(matches!(i.action, Action::Menu(..)))
            .on_press(move |s: &mut State| s.act(i.action.clone(), at))
    } else {
        b = b.unavailable(t, true)
    }
    b
}
fn font_choice(t: Theme, family: &str, trigger: menus::Trigger) -> El {
    use menus::Trigger;
    let (key, limit) = match trigger {
        Trigger::Property(slot) => (format!("choice{slot}"), 16),
        Trigger::Setting(i) => (format!("settingChoice{i}"), 36),
        _ => unreachable!(),
    };
    let title = if family.eq_ignore_ascii_case("Dialog") {
        tr("System default")
    } else {
        family
    };
    let current = family.to_owned();
    button(t, &format!("{}  ▾", settings::middle(title, limit)), false)
        .key(key)
        .help(title.to_owned())
        .preserve_focus_on_press(true)
        .on_press(move |s: &mut State| {
            let choices = with_language(s.m.language(), || {
                menus::font_items(&current, &s.fonts.families(), |family| match trigger {
                    Trigger::Property(slot) => {
                        Action::Property(slot, Value::Text(family.family().into()))
                    }
                    Trigger::Setting(_) => {
                        Action::Panel(slew_app::dialogs::Event::Settings(Op::FontFamily(family)))
                    }
                    _ => unreachable!(),
                })
            });
            s.act(Action::Menu(trigger, choices), [0.; 2]);
        })
}
fn bar(s: &State, t: Theme) -> El {
    let mut r = row()
        .h(t.menu)
        .min_h(t.menu)
        .center_y()
        .px(2. * t.gap)
        .gap(2.)
        .fill(t.bar);
    if s.bar_index().is_some() {
        r = r
            .preserve_focus_on_press(true)
            .on_background_press(State::dismiss);
    }
    for (i, name) in menus::menu_bar_labels().iter().enumerate() {
        let active = s.bar_index() == Some(i);
        r = r.child(
            flat_control(t, name, active)
                .child(
                    label(t, *name)
                        .key("caption")
                        .color(if active { t.knob } else { t.text }),
                )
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
    key: impl Into<String>,
) -> El {
    let mut hint = format!("{}  {}", i.label, i.hint).trim_end().to_owned();
    if let Some(details) = description {
        hint.push('\n');
        hint.push_str(details);
    }
    let mut b = control(t, &i.label, i.checked)
        .px(1.5 * t.gap)
        .gap(t.gap)
        .child(symbol.view(s, i.checked));
    if let Some(title) = caption {
        b = b.child(
            label(t, title)
                .key("caption")
                .color(if i.checked { t.knob } else { t.text }),
        );
    }
    let b = Hint::Text(hint).attach(b, key);
    if i.enabled {
        b.preserve_focus_on_press(matches!(i.action, Action::Menu(..)))
            .on_press(move |s: &mut State| s.act(i.action.clone(), [0.; 2]))
    } else {
        b.unavailable(t, true)
    }
}
fn tools(s: &State, t: Theme, w: f32) -> El {
    let plan = ToolbarLayout::compute(w, s.art());
    let separator = || el().size(1., 19.).fill(t.separator).mx(5.);
    let mut left = row().center_y().gap(2.);
    for (index, (_, i)) in toolbar::undo(&s.m, MAC, s.art()).into_iter().enumerate() {
        let mark = if index == 0 { Mark::Undo } else { Mark::Redo };
        left = left.child(symbol_button(
            s,
            t,
            i,
            Symbol::Mark(mark),
            None,
            None,
            format!("history{index}"),
        ));
    }
    left = left.child(separator().key("separator"));
    let tool = |n, i: Item, symbol| {
        let key = if matches!(i.action, Action::Menu(..)) {
            "toolsMenu".into()
        } else {
            format!("tool{n}")
        };
        symbol_button(s, t, i, symbol, None, None, key)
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
            .child(labeled_checkbox(
                t,
                a.snap.checked,
                &a.snap.label,
                "snap",
                move |s| s.act(a.snap.action.clone(), [0.; 2]),
            ))
            .child(symbol_button(
                s,
                t,
                a.circuit,
                Symbol::Icon(Icon::Chip),
                Some(tr("Circuit layout")),
                None,
                "circuitView",
            ))
            .child(label(t, a.status).key("appearanceStatus"));
    } else {
        let tools = toolbar::circuit_toolbar(&s.m, MAC, &plan);
        for (n, b) in tools.tools.into_iter().enumerate() {
            if b.divider {
                left = left.child(separator().key("componentDivider"));
            }
            left = left.child(tool(n, b.item, Symbol::Icon(b.icon)));
        }
        left = left.child(symbol_button(
            s,
            t,
            tools.rotate,
            Symbol::Icon(Icon::Rotate),
            None,
            None,
            "rotate",
        ));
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
                Action::Command(Command::AutomaticTicks) => {
                    let key = format!("sim{n}");
                    let hint = format!("{}  {}", b.item.label, b.item.hint);
                    let toggle = labeled_checkbox(t, b.item.checked, b.caption, &key, move |s| {
                        s.act(Action::Command(Command::AutomaticTicks), [0.; 2])
                    });
                    right = right.child(
                        Hint::Text(hint)
                            .attach(toggle.unavailable(t, !b.item.enabled), format!("{key}Row")),
                    );
                    continue;
                }
                _ => Symbol::Icon(Icon::Restore),
            };
            right = right.child(symbol_button(
                s,
                t,
                b.item,
                icon,
                Some(b.caption),
                b.description,
                format!("sim{n}"),
            ));
        }
        let menu = if plan.overflow {
            symbol_button(
                s,
                t,
                sim.menu,
                Symbol::Icon(Icon::More),
                None,
                None,
                "simulationMenu",
            )
        } else {
            Hint::Telemetry.attach(
                button(t, &sim.menu.label, false)
                    .preserve_focus_on_press(true)
                    .unavailable(t, !sim.menu.enabled)
                    .on_press(move |s: &mut State| s.act(sim.menu.action.clone(), [0.; 2])),
                "simulationMenu",
            )
        };
        right = right.child(menu);
    }
    let mut r = if plan.wrapped {
        col().gap(t.gap)
    } else {
        row().center_y()
    };
    r = r
        .fill(t.bar)
        .px(2.5 * t.gap)
        .py(1.5 * t.gap)
        .child(left.key(if s.art() { "artTools" } else { "editTools" }));
    if !plan.wrapped {
        r = r.child(el().key("spacer").grow(1.));
    }
    r.child(right.key(if s.art() { "artActions" } else { "simActions" }))
}
// The label can stay "Error" while the status button's target changes.
fn status_version(v: &slew_editor::SimulationView) -> impl std::hash::Hash + '_ {
    (
        v.state_label(),
        v.breakpoint_hits.first().map(|hit| hit.description()),
        v.issues.first().map(|issue| &issue.targets),
        v.plugin_errors.keys().next(),
    )
}

fn footer(s: &State, t: Theme, w: f32, plan: &ToolbarLayout) -> El {
    let v = &s.m.editor.simulation.view;
    let status = memo("status", (s.m.version, status_version(v)), || {
        let sim = toolbar::sim_toolbar(&s.m, MAC, plan);
        Hint::Status.attach(
            button(t, &sim.status.label, false)
                .preserve_focus_on_press(true)
                .on_press(move |s: &mut State| s.act(sim.status.action.clone(), [0.; 2])),
            "status",
        )
    });
    let mut row = row()
        .h(t.status)
        .min_h(t.status)
        .px(2. * t.gap)
        .center_y()
        .gap(5.)
        .fill(t.bar)
        .child(status)
        .child(memo("circuitName", s.m.version, || {
            label(t, s.m.circuit_name()).min_w(0.).shrink().truncate()
        }));
    if let Some(hit) = v.breakpoint_hits.first() {
        row = row.child(
            label(t, hit.description())
                .key("breakpointHit")
                .min_w(0.)
                .shrink()
                .truncate(),
        );
    }
    if plan.rates {
        let rates_key = (
            s.m.version,
            v.tick_hz,
            v.actual_tick_hz.to_bits(),
            v.frames_per_second.map(f64::to_bits),
            plan.fps,
            w > 800.,
        );
        row = row.child(memo("rates", rates_key, || {
            let mut rates = rune::row().center_y().gap(5.);
            for (n, (rate, _)) in v
                .telemetry()
                .into_iter()
                .skip(usize::from(!plan.fps))
                .enumerate()
            {
                rates = rates.child(Hint::Telemetry.attach(
                    label(t, rate).ml(if w > 800. { 10. } else { 2. }),
                    format!("rate{n}"),
                ));
            }

            rates
        }));
    }
    row = row.child(el().key("spacer").grow(1.));
    if w >= 720. {
        let auto_wire = s.m.settings.wire_overlapping_ports;
        row = row.child(memo(
            "wireOverlappingPortsRow",
            (s.m.version, auto_wire),
            || {
                labeled_checkbox(t, auto_wire, tr("Auto-wire"), "wireOverlappingPorts", |s| {
                    s.act(Action::WireOverlappingPorts, [0.; 2])
                })
                .help(tr("Wire overlapping ports"))
            },
        ));
        let grid = s.m.settings.show_grid;
        row = row.child(memo("showGridRow", (s.m.version, grid), || {
            labeled_checkbox(t, grid, tr("Grid"), "showGrid", |s| {
                s.act(Action::Grid, [0.; 2])
            })
        }));
    }
    row = row.child(memo(
        "performanceToggle",
        (s.m.version, s.performance.is_some()),
        || {
            Hint::Performance.attach(
                button(t, "FPS", s.performance.is_some())
                    .label(tr("Performance Overlay"))
                    .checked(s.performance.is_some())
                    .preserve_focus_on_press(true)
                    .on_press(State::toggle_performance),
                "performanceToggle",
            )
        },
    ));
    if plan.zoom {
        let zoom = s.view.camera.zoom;
        row = row.child(memo(
            "zoomControls",
            (s.m.version, zoom.to_bits(), w > 820.),
            || {
                let mut controls = rune::row()
                    .center_y()
                    .gap(5.)
                    .child(label(t, format!("{:.0}%", zoom * 100.)).key("zoomLabel"));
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
                    controls = controls.child(symbol_button(
                        s,
                        t,
                        i,
                        symbol,
                        (n == 3 && w > 820.).then(|| tr("Fit to canvas")),
                        None,
                        format!("zoom{n}"),
                    ));
                }
                controls
            },
        ));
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
        .on_any_press(|s: &mut State, _, p, _| {
            if s.m.editor.simulation.typing() && (p.x < 0. || p.y < 0. || p.x >= p.w || p.y >= p.h)
            {
                s.ime.unmark();
                s.m.editor.simulation.release_keyboard();
                s.sync(slew_app::Trigger::Workspace);
            }
        })
        .preserve_focus_on_press(true)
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
        .on_secondary_press_local(|s: &mut State, p, _| {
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
        .on_magnify(|s: &mut State, e, _| {
            s.pointer.zoom(
                &mut s.view,
                PointF::new(e.x, e.y),
                slew_editor::geometry::ZoomEvent::Pinch(1. + e.delta),
                s.m.settings.invert_wheel_zoom,
            );
            s.update_hover();
            true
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
fn slider(t: Theme, fraction: f32, change: impl Fn(&mut State, f64, Phase, bool) + 'static) -> El {
    let fraction = fraction.clamp(0., 1.);
    row()
        .w_full()
        .h(19.)
        .hit()
        .center_y()
        .cursor(Cursor::ResizeColumn)
        .child(
            el().key("active")
                .h(4.)
                .grow(fraction)
                .fill(t.focus)
                .radius(2.),
        )
        .child(
            el().key("thumb")
                .size(12., 12.)
                .radius(6.)
                .fill(t.bg)
                .border(2., t.focus)
                .shadow(1., 3., t.knob_shadow),
        )
        .child(
            el().key("rest")
                .h(4.)
                .grow(1. - fraction)
                .fill(t.control_track)
                .radius(2.),
        )
        .on_drag(move |s: &mut State, d, tx| {
            tx.instant();
            let pos = ((d.x - 6.) / (d.w - 12.).max(1.)).clamp(0., 1.);
            change(s, f64::from(pos), d.phase, d.cancelled());
        })
}
fn edit_field(s: &State, t: Theme, slot: usize, key: Edit, val: String) -> El {
    panels::field(s, t, key, &val, &format!("prop{slot}"), 115.)
}
fn issue_button(t: Theme, message: String, action: Action, key: String) -> El {
    let button = control(t, &message, false)
        .w_full()
        .justify_start()
        .help(message.clone())
        .child(
            label(t, message.replace(['\n', '\r'], " "))
                .key("message")
                .min_w(0.)
                .grow(1.)
                .shrink()
                .truncate(),
        )
        .on_press(move |s: &mut State| s.act(action.clone(), [0.; 2]));
    Hint::Text(message).attach(button, key)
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
                .font(t.font(type_::SECTION))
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
                .fill(t.hover)
                .child(
                    label(t, tr(if placement { "Placement" } else { "Live" }))
                        .key("caption")
                        .color(t.accent_text),
                ),
        );
    }
    if !s.art()
        && s.m.editor.session.selection.is_empty()
        && s.m.editor.tool == Tool::Select
        && let Some(c) = s.m.project().circuit(s.m.active_circuit())
        && !c.is_read_only()
    {
        header = header.child(panels::visibility(t, c));
    }
    let mut panel = col()
        .grow(1.)
        .min_h(0.)
        .shrink()
        .padding(t.gap * 2.)
        .gap(t.gap)
        .scroll(ScrollSpec::default());
    let target = slew_app::inspector::target_id(&s.m);
    s.fields.inspector(&target);
    let mut rows = rows.peekable();
    let mut actions = row().key("inspectorActions").gap(t.gap);
    let mut has_actions = false;
    while let Some(Row::Button(title, action, enabled)) = rows.peek() {
        use slew_editor::shortcuts::Command;
        let (key, caption) = match action {
            Action::Command(Command::ToolRotate) => ("rotateTarget", "↻"),
            Action::Command(Command::Duplicate) => ("duplicateTarget", title.as_str()),
            Action::Delete => ("deleteTarget", title.as_str()),
            _ => break,
        };
        actions = actions.child(
            item(
                t,
                Item::new(title.clone(), action.clone()).enabled(*enabled),
                Some(caption),
                [0.; 2],
            )
            .label(title.clone())
            .key(key)
            .grow(1.)
            .px(t.gap),
        );
        has_actions = true;
        rows.next();
    }
    if has_actions {
        panel = panel.child(actions);
    }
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
            Row::Button(
                title,
                Action::Target(slew_editor::appearance::Target::Port(id)),
                enabled,
            ) => row().child(
                item(
                    t,
                    Item::new(
                        title.clone(),
                        Action::Target(slew_editor::appearance::Target::Port(id)),
                    )
                    .enabled(enabled),
                    Some(&settings::middle(&title, 28)),
                    [0.; 2],
                )
                .w_full()
                .key(format!("port{id}")),
            ),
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
                    Control::Number(n) => sidebar::number(s, t, &target, slot, n),
                    Control::Check(on) => checkbox(t, on, &name)
                        .key(format!("check{slot}"))
                        .on_press(move |s: &mut State| {
                            s.act(Action::Property(slot, Value::Check(!on)), [0.; 2])
                        }),
                    Control::FontFamily(name) => {
                        font_choice(t, &name, menus::Trigger::Property(slot))
                    }
                    Control::Choice(names, i) => sidebar::choice(t, slot, names, i),
                    Control::Facing {
                        selected,
                        allow_center,
                    } => sidebar::facing(t, slot, selected, allow_center),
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
                    .min_h(t.row + 3.)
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
            other => sidebar::extra(s, t, other),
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
fn overlay(s: &State, t: Theme, w: f32, h: f32, reduced: bool) -> El {
    let scrim = el()
        .key("scrim")
        .absolute(0., 0.)
        .size(w, h)
        .hit()
        .on_press(|_: &mut State| {});
    let mut root = el().absolute(0., 0.).size(w, h);
    if s.blocked() {
        root = root.child(scrim.fill(Color {
            r: 0.,
            g: 0.,
            b: 0.,
            a: 0.34,
        }));
        if s.native_dialog_active() {
            return root;
        }
        let viewport = [w, h];
        s.panels.ring.begin_frame();
        if s.panels.trap_buttons() {
            s.panels
                .ring
                .register_stop("dismiss", slew_app::dialogs::host_controls::Stop::Dismiss);
        }
        let mut spec = panels::spec(s, t, viewport);
        if let Some(footer) = &mut spec.footer {
            footer.prepare(s);
        }
        root = dialog::shell(root, t, viewport, spec);
    }
    if let Some(p) = &s.popup {
        return root.child(menu::stack(p, t, w, h, reduced).key("menus"));
    }
    root
}
pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    cx.reduced_motion(s.m.settings.reduce_motion || cx.system_reduced_motion());
    let (w, h) = cx.window_size();
    with_language(s.m.language(), || {
        let t = chrome(s);
        s.symbols.borrow_mut().begin(s, cx.env().scale);
        let logical_width = w / t.scale;
        let mut plan = ToolbarLayout::compute(logical_width, s.art());
        let tools_height = if plan.wrapped {
            2. * t.row + 4. * t.gap
        } else {
            t.row + 3. * t.gap
        };
        let center = sidebar::workspace(s, t, w, h - t.menu - t.status - tools_height - 3.);
        let background = |el: El| {
            if s.blocked() { el.inert() } else { el }
        };
        let v = &s.m.editor.simulation.view;
        let common = (s.m.version, s.generation, s.blocked());
        let toolbar_key = (
            common,
            w.to_bits(),
            v.enabled,
            v.automatic_ticks,
            v.awaiting_snapshot,
            v.can_tick(),
            v.breakpoint_hits.is_empty(),
            v.has_clocks,
            v.limited,
        );
        // Model version covers foreground edits, theme previews, language,
        // scale and shortcut settings. Snapshot deliveries bypass that version.
        // Tooltip text reads live ticks separately from the memoized controls.
        plan.rates &= s.performance.is_none() && s.m.settings.show_telemetry && v.clock_running();
        let footer_version = (
            common,
            logical_width.to_bits(),
            s.art(),
            s.m.circuit_name(),
            status_version(v),
            s.performance.is_some(),
            plan.zoom.then_some(s.view.camera.zoom.to_bits()),
            plan.rates.then(|| {
                (
                    v.tick_hz,
                    v.actual_tick_hz.to_bits(),
                    plan.fps.then_some(v.frames_per_second.map(f64::to_bits)),
                )
            }),
        );
        let mut root = col()
            .key("workbench")
            .w_full()
            .h_full()
            .fill(t.separator)
            .gap(1.)
            .child(memo(
                "menubar",
                (common, s.bar_index(), s.doc.display_title(), s.doc.dirty),
                || background(bar(s, t)),
            ))
            .child(memo("toolbar", toolbar_key, || {
                background(tools(s, t, logical_width).h(tools_height))
            }))
            .child(background(center.key("workspace")))
            .child(memo("footer", footer_version, || {
                background(footer(s, t, logical_width, &plan))
            }));
        if s.blocked() || s.popup.is_some() {
            root = root.child(overlay(s, t, w, h, cx.is_reduced_motion()).key("overlay"));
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
                        .border(1., t.focus)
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
                                .color(if inside { t.accent_text } else { t.danger }),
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
