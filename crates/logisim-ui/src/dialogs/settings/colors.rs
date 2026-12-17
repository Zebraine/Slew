//! Appearance controls edit only the active mode. Scheme previews deliberately
//! omit overrides so the six built-in palettes remain easy to compare.
use super::*;
use crate::{inspector::Number, workspace::Slider};
use logisim_editor::{ResolvedTheme, Rgba8, theme::slot_label};

pub(super) fn mode_name(mode: ThemeMode) -> &'static str {
    tr(match mode {
        ThemeMode::Light => "Light",
        ThemeMode::Dark => "Dark",
    })
}

const SIGNALS: [(&str, SignalTone); 6] = [
    ("0", SignalTone::Low),
    ("1", SignalTone::High),
    ("bus", SignalTone::Bus),
    ("X", SignalTone::Unknown),
    ("E", SignalTone::Error),
    ("mismatch", SignalTone::WidthMismatch),
];

impl Ui<'_> {
    fn color_area_width(&self) -> f32 {
        let width = self.panel_width();
        width - if width < 660. { 48. } else { 212. }
    }

    pub(super) fn scheme_cards(&self, i: usize, settings: Settings) -> Div {
        let s = self.skin;
        let columns = if self.color_area_width() < 392. { 2 } else { 3 };
        self.stack()
            .children(ColorScheme::ALL.chunks(columns).map(|schemes| {
                row()
                    .gap(s.px(6.))
                    .children(schemes.iter().map(|&color_scheme| {
                        let choice = Settings {
                            color_scheme,
                            ..settings
                        };
                        let theme = ResolvedTheme::from(&Settings {
                            custom_colors: Default::default(),
                            ..choice
                        });
                        let p = theme.palette;
                        let active = settings.color_scheme == color_scheme;
                        let bar = row()
                            .w_full()
                            .h(s.px(10.))
                            .rounded(s.small())
                            .overflow_hidden()
                            .border_1()
                            .border_color(color(p.border))
                            .children(
                                [p.canvas, p.chrome, p.ink, theme.accent.base]
                                    .map(|ink| div().flex_1().h_full().bg(color(ink))),
                            );
                        let name = row()
                            .w_full()
                            .justify_between()
                            .child(label(tr(color_scheme.name())))
                            .when(active, |r| r.child("✓"));
                        self.interactive(
                            self.toggle("", active, setting(Op::Set(i, Box::new(choice)))),
                            true,
                        )
                        .flex_1()
                        .min_w_0()
                        .h(s.px(52.))
                        .rounded(s.medium())
                        .border_1()
                        .border_color(color(if active {
                            s.a.focus_ring
                        } else {
                            s.p.border_strong
                        }))
                        .when(!active, |b| b.bg(color(s.p.surface)))
                        .child(self.stack().w_full().child(name).child(bar))
                    }))
            }))
    }

    pub(super) fn signal_choices(&self, i: usize, settings: Settings) -> Div {
        let s = self.skin;
        let options = SignalPalette::ALL.map(|signal_palette| {
            (
                signal_palette.name().into(),
                settings.signal_palette == signal_palette,
                setting(Op::Set(
                    i,
                    Box::new(Settings {
                        signal_palette,
                        ..settings
                    }),
                )),
            )
        });
        self.stack()
            .child(self.segmented("signal-palette", options))
            .child(
                row()
                    .justify_between()
                    .gap(s.gap())
                    .children(SIGNALS.map(|(key, tone)| {
                        row()
                            .gap(s.gap())
                            .child(
                                div()
                                    .size(s.px(9.))
                                    .rounded_full()
                                    .bg(color(s.signals.ink(tone))),
                            )
                            .child(label(tr(key)).text_size(s.px(11.)))
                    })),
            )
    }

    pub(super) fn custom_colors(&self, settings: Settings) -> Div {
        let s = self.skin;
        let resolved = ResolvedTheme::from(&settings);
        let heading = self
            .line()
            .justify_between()
            .child(
                row()
                    .gap(s.px(8.))
                    .child(label(tr("Custom colors")).font_weight(gpui::FontWeight::SEMIBOLD))
                    .child(keycap(s, mode_name(settings.theme).into())),
            )
            .when(*settings.colors() != Default::default(), |r| {
                r.child(self.interactive(
                    self.button(
                        tr("Reset custom colors"),
                        Button::Ghost,
                        true,
                        setting(Op::ResetColors(None)),
                    ),
                    true,
                ))
            });
        let mut section = self
            .stack()
            .border_t_1()
            .border_color(color(s.p.hairline))
            .py(s.gap())
            .child(heading.min_h(s.height()))
            .child(self.color_preview());
        let columns = if self.color_area_width() < 490. { 1 } else { 2 };
        let picker = self.ws.panels.settings.picker;
        let (workbench, signals) = ColorSlot::ALL.split_at(8);
        for (title, group) in [
            ("Workbench & Canvas", workbench),
            ("Circuit signals", signals),
        ] {
            section = section.child(
                label(tr(title))
                    .mt(s.gap())
                    .text_color(color(s.p.muted))
                    .text_size(s.px(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD),
            );
            for pair in group.chunks(columns) {
                section = section.child(row().gap(s.px(12.)).children(pair.iter().map(|&slot| {
                    self.color_entry(
                        slot,
                        resolved.color(slot),
                        settings.colors().get(slot).is_some(),
                    )
                })));
                if let Some(slot) = picker.filter(|slot| pair.contains(slot)) {
                    section = section.child(self.rgb_picker(slot, resolved.color(slot)));
                }
            }
        }
        section
    }

    fn color_preview(&self) -> Div {
        let s = self.skin;
        let dots = gpui::canvas(
            |_, _, _| (),
            move |bounds, _, w, _| {
                let step = s.px(10.);
                let mut y = step * 0.5;
                while y < bounds.size.height {
                    let mut x = step * 0.5;
                    while x < bounds.size.width {
                        w.paint_quad(gpui::fill(
                            gpui::Bounds::new(
                                bounds.origin + gpui::point(x, y),
                                gpui::size(s.px(1.5), s.px(1.5)),
                            ),
                            color(s.p.grid),
                        ));
                        x += step;
                    }
                    y += step;
                }
            },
        )
        .absolute()
        .size_full();
        row()
            .relative()
            .w_full()
            .h(s.px(48.))
            .overflow_hidden()
            .rounded(s.medium())
            .border_1()
            .border_color(color(s.p.border))
            .bg(color(s.p.canvas))
            .child(dots)
            .child(
                row()
                    .relative()
                    .w_full()
                    .px(s.px(10.))
                    .gap(s.px(8.))
                    .children(SIGNALS[..5].iter().map(|&(key, tone)| {
                        let ink = color(s.signals.ink(tone));
                        row()
                            .flex_1()
                            .gap(s.gap())
                            .child(label(tr(key)).text_color(color(s.p.ink)))
                            .child(
                                row()
                                    .flex_1()
                                    .child(div().size(s.px(7.)).rounded_full().bg(ink))
                                    .child(
                                        div()
                                            .flex_1()
                                            .h(s.px(if tone == SignalTone::Bus { 3. } else { 2. }))
                                            .bg(ink),
                                    )
                                    .child(div().size(s.px(7.)).rounded_full().bg(ink)),
                            )
                    }))
                    .child(
                        label(tr("Accent"))
                            .rounded_full()
                            .px(s.px(9.))
                            .py(s.px(2.))
                            .bg(color(s.a.base))
                            .text_color(color(s.a.on_primary)),
                    ),
            )
    }

    fn color_entry(&self, slot: ColorSlot, ink: Rgba8, changed: bool) -> Div {
        let s = self.skin;
        let swatch = self
            .interactive(
                self.button("", Button::Ghost, true, setting(Op::Picker(slot))),
                true,
            )
            .debug_selector(|| slot.key().into())
            .size(s.height())
            .px(s.px(2.))
            .when(self.ws.panels.settings.picker == Some(slot), |b| {
                b.shadow(s.ring())
            })
            .child(
                div()
                    .size(s.px(21.))
                    .rounded(s.medium())
                    .bg(color(ink))
                    .border_1()
                    .border_color(color(s.p.outline)),
            );
        let hex = format!("{:02X}{:02X}{:02X}", ink.r, ink.g, ink.b);
        row()
            .flex_1()
            .gap(s.gap())
            .child(swatch)
            .child(label(tr(slot_label(slot))).flex_1())
            .child(
                row()
                    .w(s.px(96.))
                    .gap(s.px(2.))
                    .font_family(mono())
                    .child("#")
                    .child(self.field(Input::ThemeColor(slot), hex, 6)),
            )
            .child(row().w(s.px(s.m.icon_button)).when(changed, |r| {
                r.child(hint(
                    self.interactive(
                        self.button(
                            "↺",
                            Button::Icon,
                            true,
                            setting(Op::ResetColors(Some(slot))),
                        ),
                        true,
                    ),
                    s,
                    tr("Reset to default").into(),
                ))
            }))
    }

    fn rgb_picker(&self, slot: ColorSlot, ink: Rgba8) -> Div {
        let s = self.skin;
        self.stack()
            .bg(color(s.p.inset))
            .rounded(s.medium())
            .p(s.px(8.))
            .child(
                row()
                    .gap(s.px(8.))
                    .child(label(tr(slot_label(slot))).font_weight(gpui::FontWeight::SEMIBOLD))
                    .child(
                        div()
                            .flex_1()
                            .h(s.px(10.))
                            .rounded(s.small())
                            .bg(color(ink)),
                    )
                    .child(self.button("×", Button::Icon, true, setting(Op::Picker(slot)))),
            )
            .children(ink.channels().into_iter().enumerate().map(|(i, value)| {
                let n = Number {
                    value: value.into(),
                    min: 0,
                    max: 255,
                    step: 1,
                    hex: false,
                };
                row()
                    .gap(s.px(10.))
                    .h(s.px(20.))
                    .child(label(["R", "G", "B"][i]).w(s.px(16.)))
                    .child(
                        div()
                            .flex_1()
                            .child(self.slider(Slider::ThemeColor(slot, i), n)),
                    )
                    .child(label(value.to_string()).font_family(mono()).w(s.px(30.)))
            }))
    }
}
