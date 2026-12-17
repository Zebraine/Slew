//! Compact GPUI controls. IDs come from field slots or structural position,
//! independent of localized captions.
mod text_input;
use crate::{
    GpuiWorkspace,
    inspector::{Control, Number, Value},
    workspace::{Action, Drag, Field, Item, Slider, Ui},
};
use gpui::{
    App, Bounds, Context, CursorStyle, Div, MouseButton, Pixels, Point, Rgba, Stateful, WeakEntity,
    Window, canvas, div, prelude::*, px, rgba,
};
use logisim_editor::{
    Rgba8, Settings,
    theme::{AccentColors, Metrics, Palette},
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
    pub p: &'static Palette,
    pub a: AccentColors,
    pub m: Metrics,
    pub scale: f32,
}
impl Skin {
    pub fn new(s: &Settings) -> Self {
        Self {
            p: s.theme.palette(),
            a: s.accent.tones(s.theme),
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
    fn input_frame(self, active: bool, multi: bool) -> Div {
        row()
            .flex_1()
            .h(if multi { self.px(64.) } else { self.height() })
            .px(self.px(5.))
            .rounded(self.px(4.))
            .border_1()
            .border_color(color(if active {
                self.a.base
            } else {
                self.p.border_strong
            }))
            .bg(color(self.p.surface))
            .cursor(CursorStyle::IBeam)
            .overflow_hidden()
    }
    pub fn modal_backdrop(self, title: String, body: Div, footer: Div) -> Div {
        row()
            .absolute()
            .inset_0()
            .justify_center()
            .occlude()
            .bg(rgba(0x02061780))
            .child(
                column()
                    .w(self.px(420.))
                    .max_w_full()
                    .max_h_full()
                    .p(self.px(16.))
                    .gap(self.px(12.))
                    .rounded(self.px(10.))
                    .shadow_lg()
                    .bg(color(self.p.surface))
                    .border_1()
                    .border_color(color(self.p.border))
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
pub(crate) struct Hint(pub Skin, pub String);
impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let s = self.0;
        div()
            .max_w(s.px(360.))
            .rounded(s.px(5.))
            .shadow_md()
            .p(s.px(7.))
            .bg(color(s.p.ink))
            .text_color(color(s.p.surface))
            .text_size(s.px(12.))
            .child(self.1.clone())
    }
}
pub(crate) fn hint(button: ControlDiv, s: Skin, text: String) -> ControlDiv {
    button.tooltip(move |_, cx| cx.new(|_| Hint(s, text.clone())).into())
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
        let s = self.skin;
        let owner = self.owner.clone();
        let title = title.into();
        let mut b = row()
            .id(("button", self.id()))
            .h(s.height())
            .flex_shrink_0()
            .justify_center()
            .gap(s.gap())
            .rounded(s.px(5.))
            .px(s.px(6.))
            .text_color(color(s.p.ink));
        b = match style {
            Button::Primary => b.bg(color(s.a.base)).text_color(color(s.p.surface)),
            Button::Secondary => b
                .bg(color(s.p.surface))
                .border_1()
                .border_color(color(s.p.border_strong)),
            Button::Selected => b
                .bg(color(s.a.selected))
                .text_color(color(s.a.base))
                .font_weight(gpui::FontWeight::SEMIBOLD),
            Button::Danger => b.text_color(color(s.p.danger)).bg(color(s.p.sunken)),
            Button::Icon => b.w(s.px(s.m.icon_button)).px_0(),
            Button::Ghost => b,
        };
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
                } else {
                    s.a.soft
                }))
            })
            .active(move |d| d.bg(color(s.a.selected)))
            .on_click(move |e, w, cx| {
                let _ = owner.update(cx, |v, cx| v.act(action.clone(), e.position(), w, cx));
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
    pub(crate) fn checkbox(&self, title: &str, on: bool, a: Action) -> ControlDiv {
        self.toggle(format!("{} {title}", if on { "☑" } else { "☐" }), on, a)
    }
    pub(crate) fn segmented(&self, items: impl IntoIterator<Item = (String, bool, Action)>) -> Div {
        let s = self.skin;
        row()
            .w_full()
            .bg(color(s.p.sunken))
            .rounded(s.px(5.))
            .children(
                items
                    .into_iter()
                    .map(|(name, on, a)| self.toggle(name, on, a).flex_1().min_w_0()),
            )
    }
    pub(crate) fn text_field(
        &self,
        field: Field,
        value: String,
        limit: usize,
        multi: bool,
        placeholder: &str,
    ) -> Div {
        let s = self.skin;
        if self.ws.edit.as_ref().is_some_and(|(key, _)| *key == field) {
            return text_input::text_input(s, self.owner.clone(), multi).debug_selector(|| value);
        }
        let owner = self.owner.clone();
        let empty = value.is_empty();
        s.input_frame(false, multi)
            .text_color(color(if empty { s.p.muted } else { s.p.ink }))
            .child(label(if empty {
                placeholder.into()
            } else {
                value.clone()
            }))
            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                let _ = owner.update(cx, |v, cx| {
                    v.start_text(field.clone(), value.clone(), limit, multi, w, cx)
                });
                cx.stop_propagation();
            })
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
            .bg(color(s.p.border))
            .hover(move |d| d.bg(color(s.a.base)));
        let bar = if horizontal {
            bar.h_full()
                .w(s.px(5.))
                .cursor(CursorStyle::ResizeLeftRight)
        } else {
            bar.w_full().h(s.px(5.)).cursor(CursorStyle::ResizeUpDown)
        };
        bar.on_mouse_down(MouseButton::Left, move |e, _, cx| {
            let _ = owner.update(cx, |v, cx| {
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
            .child(self.slider(Slider::Property(i), n))
    }
    pub(crate) fn slider(&self, target: Slider, n: Number) -> Div {
        let owner = self.owner.clone();
        let s = self.skin;
        let track = std::rc::Rc::new(std::cell::Cell::new(Bounds::default()));
        let measure = track.clone();
        div()
            .w_full()
            .h(s.px(if matches!(target, Slider::Channel(_)) {
                14.
            } else {
                6.
            }))
            .bg(color(s.p.border))
            .cursor(CursorStyle::ResizeLeftRight)
            .child(
                canvas(move |b, _, _| measure.set(b), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(div().h_full().bg(color(s.a.base)).w(gpui::relative(
                ((n.value as f64 - n.min as f64) / (n.max as f64 - n.min as f64).max(1.)) as f32,
            )))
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
                self.button("", Button::Secondary, true, Action::PickColor(i, c.clone()))
                    .size(self.skin.px(18.))
                    .rounded_sm()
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
            Control::Choice(values, selected) => {
                let name = values.get(selected).cloned().unwrap_or_default();
                let menu = values
                    .into_iter()
                    .enumerate()
                    .map(|(j, s)| {
                        Item::new(s, Action::Property(i, Value::Index(j))).selected(j == selected)
                    })
                    .collect();
                row().flex_1().child(
                    self.button(name, Button::Secondary, true, Action::Popup(menu))
                        .flex_1()
                        .min_w_0()
                        .justify_between()
                        .child("▾"),
                )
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
                        assert_eq!(s.p, theme.palette());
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
