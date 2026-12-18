//! Compact GPUI controls. IDs come from field slots or structural position,
//! independent of localized captions.
mod text_input;
use crate::{
    GpuiWorkspace,
    inspector::{Control, Number, Value},
    workspace::{Action, Drag, Field, Item, Slider, Trigger, Ui},
};
use gpui::{
    App, Bounds, Context, CursorStyle, Div, MouseButton, Pixels, Point, Rgba, Stateful, Window,
    canvas, div, prelude::*, px, rgba,
};
use logisim_editor::{
    Rgba8, Settings,
    theme::{AccentColors, Metrics, Palette, ResolvedSignals},
};
pub(crate) use text_input::{Draft, Edit};

pub(crate) fn color(c: Rgba8) -> Rgba {
    rgba(u32::from_be_bytes([c.r, c.g, c.b, c.a]))
}
pub(crate) fn row() -> Div {
    div().flex().flex_row().items_center().min_w_0()
}
pub(crate) fn column() -> Div {
    div().flex().flex_col().min_h_0().min_w_0()
}
pub(crate) fn label(text: impl Into<String>) -> Div {
    let text = text.into();
    div()
        .debug_selector(|| text.clone())
        .min_w_0()
        .truncate()
        .child(text)
}
#[derive(Clone, Copy)]
pub(crate) struct Skin {
    pub p: Palette,
    pub signals: ResolvedSignals,
    pub a: AccentColors,
    pub m: Metrics,
    pub scale: f32,
}
impl Skin {
    pub fn new(s: &Settings) -> Self {
        let resolved = logisim_editor::ResolvedTheme::from(s);
        Self {
            p: resolved.palette,
            a: resolved.accent,
            signals: resolved.signals,
            m: s.density.metrics(),
            scale: f32::from(s.ui_scale.percent()) / 100.,
        }
    }
    pub fn px(self, n: f32) -> Pixels {
        px(n * self.scale)
    }
    pub fn gap(self) -> Pixels {
        self.px(f32::from(self.m.gap))
    }
    pub fn height(self) -> Pixels {
        self.px(self.m.control)
    }
    pub fn small(self) -> Pixels {
        self.px(3.)
    }
    pub fn medium(self) -> Pixels {
        self.px(4.)
    }
    pub fn dialog_radius(self) -> Pixels {
        self.px(6.)
    }
    // Two solid, zero-blur strokes. The inner stroke separates the focus
    // indicator from any fill (including the primary action).
    pub fn ring(self) -> Vec<gpui::BoxShadow> {
        [(2., self.a.focus_ring), (1., self.p.panel)]
            .map(|(width, ink)| {
                gpui::BoxShadow::new(px(0.), px(0.), color(ink).into()).spread_radius(px(width))
            })
            .to_vec()
    }
    fn input_frame(self, active: bool, multi: bool) -> Div {
        row()
            .flex_1()
            .h(if multi { self.px(64.) } else { self.height() })
            .px(self.px(5.))
            .rounded(self.medium())
            .border_1()
            .border_color(color(if active { self.a.base } else { self.p.outline }))
            .bg(color(self.p.inset))
            .when(active, |d| d.shadow(self.ring()))
            .cursor(CursorStyle::IBeam)
            .overflow_hidden()
    }
    pub fn modal_backdrop(self, title: String, body: Div, footer: Div) -> Div {
        row()
            .absolute()
            .inset_0()
            .justify_center()
            .occlude()
            .bg(color(self.p.scrim))
            .child(
                column()
                    .w(self.px(420.))
                    .max_w_full()
                    .max_h_full()
                    .p(self.px(16.))
                    .gap(self.px(12.))
                    .rounded(self.dialog_radius())
                    .shadow_lg()
                    .bg(color(self.p.elevated))
                    .border_1()
                    .border_color(color(self.p.hairline))
                    .child(label(title).font_weight(gpui::FontWeight::BOLD))
                    .child(body)
                    .child(footer),
            )
    }
}
#[derive(Clone, Copy)]
pub(crate) enum Button {
    Primary,
    Secondary,
    Ghost,
    Danger,
    Icon,
    Selected,
}
pub(crate) type ControlDiv = Stateful<Div>;
pub(crate) fn mono() -> &'static str {
    if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(windows) {
        "Consolas"
    } else {
        "monospace"
    }
}
pub(crate) fn keycap(s: Skin, text: String) -> Div {
    keycap_frame(s, label(text))
}
fn keycap_frame(s: Skin, content: Div) -> Div {
    content
        .font_family(mono())
        .text_size(s.px(11.))
        .line_height(s.px(16.))
        .flex_shrink_0()
        .px(s.px(4.))
        .rounded(s.small())
        .border_1()
        .border_color(color(s.p.hairline))
        .text_color(color(s.p.ink))
        .bg(color(s.p.inset))
}
#[derive(Clone)]
enum HintTitle {
    Text(String),
    Live(
        gpui::Entity<crate::CanvasModel>,
        fn(&crate::SimulationView) -> String,
    ),
}
#[derive(Clone)]
struct Hint {
    mono: bool,
    skin: Skin,
    title: HintTitle,
    detail: Option<String>,
    chord: String,
}
impl Render for Hint {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.skin;
        let title = match &self.title {
            HintTitle::Text(text) => text.clone(),
            HintTitle::Live(model, format) => {
                let m = model.read(cx);
                logisim_editor::i18n::with_language(m.settings.language, || {
                    format(&m.editor.simulation.view)
                })
            }
        };
        // GPUI lays out floating views at min-content size. Give the text a
        // definite wrap width, including when a shortcut shares the first row.
        let measure = |text: &str, size: Pixels, monospace: bool| {
            let mut style = w.text_style();
            if monospace {
                style.font_family = mono().into();
            }
            text.split('\n')
                .map(|line| {
                    w.text_system()
                        .shape_line(
                            line.to_owned().into(),
                            size,
                            &[style.to_run(line.len())],
                            None,
                        )
                        .width
                })
                .max()
                .unwrap_or_default()
                .ceil()
        };
        let padding = s.px(7.);
        let inset = padding * 2. + px(2.);
        let font = s.px(12.);
        let gap = s.px(10.);
        let limit = s.px(360.).min(w.viewport_size().width - s.px(12.));
        let cap = (!self.chord.is_empty()).then(|| {
            let natural = measure(&self.chord, s.px(11.), true) + s.px(8.) + px(4.);
            let available = (limit - inset - gap - font * 2.).max(s.px(24.));
            (
                natural.min(available),
                gpui::StyledText::new(self.chord.clone()),
            )
        });
        let reserved = cap.as_ref().map_or(px(0.), |(width, _)| *width + gap);
        let first = measure(&title, font, self.mono) + reserved;
        let detail = self
            .detail
            .as_deref()
            .map_or(px(0.), |t| measure(t, font, self.mono));
        let width = (first.max(detail) + inset + px(2.))
            .ceil()
            .min(limit)
            .max(inset + reserved + font);
        let inner = width - inset;
        let title = gpui::StyledText::new(title);
        let detail = self.detail.clone().map(gpui::StyledText::new);
        #[cfg(test)]
        tests::tooltip::capture(cx, &title, cap.as_ref().map(|(_, t)| t), detail.as_ref());
        div()
            .flex()
            .flex_col()
            .debug_selector(|| "tooltip".into())
            .when(self.mono, |v| v.font_family(mono()))
            .w(width)
            .overflow_hidden()
            .rounded(s.small())
            .shadow_md()
            .p(padding)
            .border_1()
            .border_color(color(s.p.hairline))
            .bg(color(s.p.elevated))
            .text_color(color(s.p.ink))
            .text_size(font)
            .line_height(s.px(17.))
            .gap(s.gap())
            .child(
                row()
                    .w(inner)
                    .gap(gap)
                    .items_start()
                    .child(div().w(inner - reserved).child(title))
                    .when_some(cap, |r, (width, chord)| {
                        r.child(keycap_frame(s, div().w(width).child(chord)))
                    }),
            )
            .when_some(detail, |d, t| {
                d.child(div().w(inner).text_color(color(s.p.muted)).child(t))
            })
    }
}
pub(crate) fn value_hint(button: ControlDiv, skin: Skin, title: String) -> ControlDiv {
    let tip = Hint {
        mono: true,
        skin,
        title: HintTitle::Text(title),
        detail: None,
        chord: String::new(),
    };
    button.tooltip(move |_, cx| cx.new(|_| tip.clone()).into())
}
pub(crate) fn hint(button: ControlDiv, s: Skin, text: String) -> ControlDiv {
    tooltip(button, s, text, None, String::new())
}
pub(crate) fn live_hint(
    button: ControlDiv,
    skin: Skin,
    model: &gpui::Entity<crate::CanvasModel>,
    format: fn(&crate::SimulationView) -> String,
) -> ControlDiv {
    let model = model.clone();
    button.tooltip(move |_, cx| {
        cx.new(|_| Hint {
            mono: false,
            skin,
            title: HintTitle::Live(model.clone(), format),
            detail: None,
            chord: String::new(),
        })
        .into()
    })
}
pub(crate) fn tooltip(
    button: ControlDiv,
    skin: Skin,
    title: String,
    detail: Option<String>,
    chord: String,
) -> ControlDiv {
    let tip = Hint {
        mono: false,
        skin,
        title: HintTitle::Text(title),
        detail,
        chord,
    };
    button.tooltip(move |_, cx| cx.new(|_| tip.clone()).into())
}
pub(crate) fn rail(s: Skin) -> Div {
    div()
        .absolute()
        .bottom_0()
        .left(s.small())
        .right(s.small())
        .h(px(2.))
        .bg(color(s.a.base))
}
fn binary_colors(s: Skin, on: bool) -> (Rgba8, Rgba8) {
    if on {
        (s.a.base, s.a.on_primary)
    } else {
        (s.p.outline, s.p.inset)
    }
}
fn segment_index(key: &str, current: usize, n: usize) -> Option<usize> {
    if n == 0 {
        return None;
    }
    Some(match key {
        "left" | "up" => (current + n - 1) % n,
        "right" | "down" => (current + 1) % n,
        "space" | "enter" => current,
        _ => return None,
    })
}
impl Ui<'_> {
    pub(crate) fn id(&self) -> usize {
        let n = self.ids.get();
        self.ids.set(n + 1);
        n
    }
    pub(crate) fn button(
        &self,
        title: impl Into<String>,
        style: Button,
        enabled: bool,
        action: Action,
    ) -> ControlDiv {
        let id: gpui::ElementId = match &action {
            Action::Menu(id, _) => format!("trigger-{id:?}").into(),
            Action::Grid => "show-grid".into(),
            Action::Snap => "snap".into(),
            Action::Property(i, Value::Check(_)) => ("check", *i).into(),
            _ => ("button", self.id()).into(),
        };
        let focused = enabled && self.host_button(&action);
        self.button_at(id, title.into(), style, enabled, action)
            .when(focused, |b| b.shadow(self.skin.ring()))
    }
    pub(crate) fn button_at(
        &self,
        id: gpui::ElementId,
        title: String,
        style: Button,
        enabled: bool,
        action: Action,
    ) -> ControlDiv {
        let s = self.skin;
        let owner = self.owner.clone();
        let trigger = if let Action::Menu(id, _) = &action {
            Some(*id)
        } else {
            None
        };
        let active = trigger.is_some_and(|id| self.ws.is_open(id));
        let mut b = row()
            .id(id)
            .h(s.height())
            .flex_shrink_0()
            .justify_center()
            .gap(s.gap())
            .rounded(s.small())
            .px(s.px(6.))
            .text_color(color(s.p.ink));
        b = match style {
            Button::Primary => b.bg(color(s.a.base)).text_color(color(s.a.on_primary)),
            Button::Secondary => b
                .bg(color(s.p.surface))
                .border_1()
                .border_color(color(s.p.outline)),
            Button::Selected => b
                .bg(color(s.a.selected))
                .text_color(color(s.a.selected_fg))
                .font_weight(gpui::FontWeight::SEMIBOLD),
            Button::Danger => b.text_color(color(s.p.danger)).bg(color(s.p.sunken)),
            Button::Icon => b.w(s.px(s.m.icon_button)).px_0(),
            Button::Ghost => b,
        };
        if let Some(id) = trigger {
            b = self.measured(b, id);
        }
        if active {
            b = b.bg(color(s.a.selected)).text_color(color(s.a.selected_fg))
        }
        if !title.is_empty() {
            b = b.child(label(title))
        }
        if !enabled {
            return b.opacity(0.45);
        }
        b.cursor_pointer()
            .hover(move |d| {
                d.bg(color(if matches!(style, Button::Primary) {
                    s.a.hover
                } else if active || matches!(style, Button::Selected) {
                    s.a.selected
                } else {
                    s.a.soft
                }))
            })
            .active(move |d| {
                d.bg(color(if matches!(style, Button::Primary) {
                    s.a.primary_pressed
                } else {
                    s.a.selected
                }))
            })
            .on_click(move |e, w, cx| {
                let restore = matches!(e, gpui::ClickEvent::Keyboard(_))
                    && matches!(action, Action::Grid | Action::Snap | Action::Property(..));
                let focus = if restore { w.focused(cx) } else { None };
                let _ = owner.update(cx, |v, cx| v.act(action.clone(), e.position(), w, cx));
                if let Some(focus) = focus {
                    w.focus(&focus, cx)
                }
                cx.stop_propagation();
            })
    }
    pub(crate) fn toggle(&self, title: impl Into<String>, on: bool, a: Action) -> ControlDiv {
        self.button(
            title,
            if on { Button::Selected } else { Button::Ghost },
            true,
            a,
        )
    }
    pub(crate) fn interactive(&self, b: ControlDiv, enabled: bool) -> ControlDiv {
        let s = self.skin;
        b.when(enabled && self.control_scope.get(), |d| {
            d.tab_index(0).focus_visible(move |d| d.shadow(s.ring()))
        })
    }
    pub(crate) fn switch(
        &self,
        slot: usize,
        title: &str,
        on: bool,
        enabled: bool,
        action: Action,
    ) -> ControlDiv {
        let s = self.skin;
        let (track, thumb) = binary_colors(s, on);
        let rail = row()
            .w(s.px(28.))
            .h(s.px(16.))
            .rounded_full()
            .bg(color(track))
            .px(s.px(2.))
            .when(on, |d| d.justify_end())
            .child(div().size(s.px(12.)).rounded_full().bg(color(thumb)));
        self.interactive(
            self.button_at(
                ("switch", slot).into(),
                String::new(),
                Button::Ghost,
                enabled,
                action,
            ),
            enabled,
        )
        .child(rail)
        .child(label(title))
    }
    pub(crate) fn checkbox(&self, title: &str, on: bool, a: Action) -> ControlDiv {
        let s = self.skin;
        let (stroke, ink) = binary_colors(s, on);
        let square = div()
            .size(s.px(15.))
            .rounded(s.small())
            .border_1()
            .border_color(color(stroke))
            .bg(color(if on { stroke } else { s.p.inset }))
            .when(on, |d| {
                d.child(
                    canvas(
                        |_, _, _| (),
                        move |b, _, w, _| {
                            let mut path = gpui::PathBuilder::stroke(s.px(1.8));
                            let at =
                                |x, y| b.origin + gpui::point(b.size.width * x, b.size.height * y);
                            path.move_to(at(0.12, 0.5));
                            path.line_to(at(0.4, 0.78));
                            path.line_to(at(0.89, 0.21));
                            if let Ok(p) = path.build() {
                                w.paint_path(p, color(ink))
                            }
                        },
                    )
                    .size_full(),
                )
            });
        self.interactive(self.button("", Button::Ghost, true, a), true)
            .child(square)
            .when(!title.is_empty(), |r| r.child(label(title)))
    }
    pub(crate) fn select(&self, id: Trigger, title: String, items: Vec<Item>) -> ControlDiv {
        self.interactive(
            self.button(title, Button::Secondary, true, Action::Menu(id, items)),
            true,
        )
        .flex_1()
        .min_w_0()
        .justify_between()
        .child("▾")
    }
    pub(crate) fn segmented(
        &self,
        id: impl Into<gpui::ElementId>,
        items: impl IntoIterator<Item = (String, bool, Action)>,
    ) -> Div {
        let s = self.skin;
        let items: Vec<_> = items.into_iter().collect();
        let current = items.iter().position(|(_, on, _)| *on).unwrap_or_default();
        let owner = self.owner.clone();
        let children = items.iter().map(|(name, on, a)| {
            self.toggle(name, *on, a.clone())
                .flex_1()
                .min_w_0()
                .when(*on, |b| b.child(rail(s)))
        });
        let group = row()
            .id(id)
            .w_full()
            .p(px(2.))
            .gap(px(1.))
            .bg(color(s.p.inset))
            .rounded(s.medium())
            .children(children);
        row()
            .w_full()
            .child(self.interactive(group, true).on_key_down(move |e, w, cx| {
                if let Some(i) = segment_index(&e.keystroke.key, current, items.len()) {
                    let focus = w.focused(cx);
                    let _ = owner.update(cx, |v, cx| {
                        v.act(items[i].2.clone(), Default::default(), w, cx)
                    });
                    if let Some(handle) = focus {
                        w.focus(&handle, cx)
                    }
                    cx.stop_propagation();
                    w.prevent_default();
                }
            }))
    }
    pub(crate) fn split_pane(
        &self,
        horizontal: bool,
        initial: logisim_preferences::host::WorkspaceLayout,
    ) -> Div {
        let owner = self.owner.clone();
        let s = self.skin;
        let bar = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .debug_selector(|| {
                if horizontal {
                    "sidebar-width".into()
                } else {
                    "sidebar-split".into()
                }
            })
            .when(
                matches!(self.ws.drag,Some(Drag::Panel{horizontal:h,..}) if h==horizontal),
                |d| d.bg(color(s.a.soft)),
            )
            .hover(move |d| d.bg(color(s.a.selected)));
        let seam = div().bg(color(
            if matches!(self.ws.drag,Some(Drag::Panel{horizontal:h,..}) if h==horizontal) {
                s.a.base
            } else {
                s.p.hairline
            },
        ));
        let bar = if horizontal {
            bar.h_full()
                .w(s.px(8.))
                .child(seam.h_full().w(px(1.)))
                .cursor(CursorStyle::ResizeLeftRight)
        } else {
            bar.w_full()
                .h(s.px(8.))
                .child(seam.w_full().h(px(1.)))
                .cursor(CursorStyle::ResizeUpDown)
        };
        bar.on_mouse_down(MouseButton::Left, move |e, _, cx| {
            let _ = owner.update(cx, |v, cx| {
                if e.click_count == 2 {
                    let defaults = logisim_preferences::host::WorkspaceLayout::default();
                    if horizontal {
                        v.layout.sidebar_width = defaults.sidebar_width
                    } else {
                        v.layout.split = defaults.split
                    }
                    v.drag = None;
                    cx.notify();
                    return;
                }
                v.drag = Some(Drag::Panel {
                    horizontal,
                    at: e.position,
                    initial,
                });
                cx.notify()
            });
            cx.stop_propagation()
        })
    }
    fn number_input(&self, i: usize, n: Number) -> Div {
        let s = self.skin;
        let n = match self.ws.preview {
            Some((slot, value)) if slot == i => Number { value, ..n },
            _ => n,
        };
        let step = |sign| {
            self.button(
                if sign < 0 { "−" } else { "+" },
                Button::Ghost,
                n.offset(sign) != n.value,
                Action::Property(i, Value::Number(n.offset(sign))),
            )
            .px(s.px(3.))
        };
        column()
            .flex_1()
            .child(
                row()
                    .w_full()
                    .child(step(-1))
                    .child(self.text_field(Field::Number(i, n), n.format(), 24, false, ""))
                    .child(step(1)),
            )
            .when(!n.hex && n.max > n.min && n.max - n.min <= 255, |d| {
                d.child(self.slider(Slider::Property(i), n))
            })
    }
    pub(crate) fn slider(&self, target: Slider, n: Number) -> Div {
        let owner = self.owner.clone();
        let s = self.skin;
        let track = std::rc::Rc::new(std::cell::Cell::new(Bounds::default()));
        let measure = track.clone();
        let fraction = ((n.value - n.min) as f32 / (n.max - n.min).max(1) as f32).clamp(0., 1.);
        row()
            .w_full()
            .h(s.px(14.))
            .debug_selector(|| match target {
                Slider::Property(i) => format!("slider-{i}"),
                Slider::Channel(i) => format!("channel-{i}"),
                Slider::ThemeColor(slot, i) => format!("{}-{i}", slot.key()),
            })
            .cursor(CursorStyle::ResizeLeftRight)
            .child(
                canvas(move |b, _, _| measure.set(b), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(
                div().w_full().h(px(2.)).bg(color(s.p.outline)).child(
                    div()
                        .h_full()
                        .bg(color(s.a.base))
                        .w(gpui::relative(fraction))
                        .child(
                            div()
                                .absolute()
                                .right(-s.px(4.))
                                .top(-s.px(4.))
                                .size(s.px(10.))
                                .rounded_full()
                                .bg(color(s.a.base)),
                        ),
                ),
            )
            .on_mouse_down(MouseButton::Left, move |e, _, cx| {
                let _ = owner.update(cx, |v, cx| {
                    v.drag = Some(Drag::Slider(target, n, track.get()));
                    v.slide(e.position.x, cx);
                    cx.notify()
                });
                cx.stop_propagation()
            })
    }
    fn color_swatch(&self, i: usize, c: Vec<u8>) -> Div {
        let value = c.iter().map(|b| format!("{b:02X}")).collect::<String>();
        row()
            .flex_1()
            .gap(px(2.))
            .child(
                self.measured(
                    self.button("", Button::Secondary, true, Action::PickColor(i, c.clone())),
                    Trigger::Swatch(i),
                )
                .debug_selector(|| "swatch".into())
                .size(self.skin.px(18.))
                .rounded(self.skin.small())
                .bg(rgba(u32::from_be_bytes([
                    c[0],
                    c[1],
                    c[2],
                    *c.get(3).unwrap_or(&255),
                ]))),
            )
            .child(self.text_field(Field::Color(i, c.len()), value, c.len() * 2, false, ""))
    }
    pub(crate) fn control(&self, i: usize, c: Control) -> Div {
        match c {
            Control::Check(on) => {
                row()
                    .flex_1()
                    .child(self.checkbox("", on, Action::Property(i, Value::Check(!on))))
            }
            Control::Facing(selected) => {
                let compass = |idx: usize| {
                    let b = self
                        .toggle(
                            ["E", "S", "W", "N"][idx],
                            idx == selected,
                            Action::Property(i, Value::Index(idx)),
                        )
                        .w(self.skin.px(26.));
                    hint(
                        self.interactive(b, true),
                        self.skin,
                        logisim_editor::i18n::tr(logisim_core::Facing::ALL[idx].name()).into(),
                    )
                };
                row()
                    .flex_1()
                    .justify_center()
                    .child(compass(2))
                    .child(column().child(compass(3)).child(compass(1)))
                    .child(compass(0))
            }
            Control::Choice(values, selected) => {
                if values.len() == 2 && selected < 2 {
                    return row().flex_1().child(
                        self.segmented(
                            ("pair", i),
                            values.into_iter().enumerate().map(|(j, v)| {
                                (v, j == selected, Action::Property(i, Value::Index(j)))
                            }),
                        ),
                    );
                }
                let name = values
                    .get(selected)
                    .cloned()
                    .unwrap_or_else(|| logisim_editor::i18n::tr("Unsupported / mixed").into());
                let menu = values
                    .into_iter()
                    .enumerate()
                    .map(|(j, s)| {
                        Item::new(s, Action::Property(i, Value::Index(j))).selected(j == selected)
                    })
                    .collect();
                row()
                    .flex_1()
                    .child(self.select(Trigger::Property(i), name, menu))
            }
            Control::Text(v, limit, multi) => {
                self.text_field(Field::Property(i), v, limit, multi, "")
            }
            Control::Number(n) => self.number_input(i, n),
            Control::Color(c) => self.color_swatch(i, c),
        }
    }
}

#[cfg(test)]
mod tests {
    pub(super) mod tooltip;
    use super::*;
    use logisim_editor::{Accent, Density, ThemeMode, UiScale};
    #[test]
    fn workbench_tokens_follow_all_portable_preferences() {
        for theme in [ThemeMode::Light, ThemeMode::Dark] {
            for accent in Accent::ALL {
                for density in Density::ALL {
                    for ui_scale in UiScale::ALL {
                        let s = Skin::new(&Settings {
                            theme,
                            accent,
                            density,
                            ui_scale,
                            ..Default::default()
                        });
                        assert_eq!(s.p, *theme.palette());
                        assert_eq!(s.a, accent.tones(theme));
                        assert_eq!(
                            s.height(),
                            px(density.metrics().control * (ui_scale.percent() as f32 / 100.))
                        );
                    }
                }
            }
        }
    }
    #[test]
    fn switch_and_checkbox_marks_and_segmented_navigation_follow_state() {
        for theme in [ThemeMode::Light, ThemeMode::Dark] {
            let s = Skin::new(&Settings {
                theme,
                ..Default::default()
            });
            assert_eq!(binary_colors(s, true), (s.a.base, s.a.on_primary));
            assert_eq!(binary_colors(s, false), (s.p.outline, s.p.inset));
            assert_ne!(binary_colors(s, true), binary_colors(s, false));
        }
        assert_eq!(segment_index("left", 0, 3), Some(2));
        assert_eq!(segment_index("right", 2, 3), Some(0));
        assert_eq!(segment_index("space", 1, 3), Some(1));
        assert_eq!(segment_index("down", 1, 3), Some(2));
        assert_eq!(segment_index("enter", 0, 0), None);
    }
    #[test]
    fn slider_stepper_and_typed_hex_share_bounds() {
        let mut n = Number {
            value: 255,
            min: 0,
            max: 255,
            step: 1,
            hex: true,
        };
        assert_eq!(n.format(), "FF");
        assert_eq!(n.parse("f0"), Some(240));
        assert_eq!(n.offset(1), 255);
        assert_eq!(n.offset(-300), 0);
        n.min = -100;
        n.max = 100;
        n.step = 10;
        assert_eq!(n.at(0.52), 0);
        assert_eq!(n.at(1.7), 100);
        assert_eq!(n.at(-0.2), -100);
        assert_eq!(n.at(0.64), 30)
    }
}
