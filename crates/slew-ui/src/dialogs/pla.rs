use super::*;
pub(super) use slew_app::dialogs::pla::Op;
use slew_app::dialogs::pla::issues;
use slew_core::PlaInput;
impl GpuiWorkspace {
    pub(super) fn pla_key(
        &mut self,
        k: &str,
        cmd: bool,
        back: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(op) = self.panels.pla_key(k, cmd, back) {
            self.pla_action(op, w, cx)
        } else {
            self.panels.reveal_grid();
            cx.notify()
        }
    }
    pub(super) fn pla_action(&mut self, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        let close = self.model.update(cx, |m, cx| {
            let close = self.panels.pla_action(m, op);
            if close && matches!(op, Op::Apply) {
                cx.notify()
            }
            close
        });
        self.panels.reveal_grid();
        if close {
            self.close_page(w, cx)
        }
        cx.notify()
    }
}
impl Ui<'_> {
    pub(super) fn pla_view(&self) -> Div {
        let state = &self.ws.panels;
        if state.discard {
            return self.frame(
                tr("Discard changes"),
                self.warning(tr("Discard the edited PLA table?")),
                self.line()
                    .child(self.button(
                        tr("Discard"),
                        Button::Danger,
                        true,
                        Action::Panel(Event::Pla(Op::Discard)),
                    ))
                    .child(div().flex_1())
                    .child(self.primary("Keep editing", true, Event::Close)),
            );
        }
        let p = state.pla.draft();
        let (a, t, b) = p.dimensions();
        let (n, total) = (a as usize, (a + b) as usize);
        let s = self.skin;
        let width = (self.panel_width() - 112.) / 2.;
        let cap = (width / 36.) as usize;
        let planes = [
            state.grid.window(0, 0..n, cap),
            state.grid.window(1, n..total, cap),
        ];
        let warnings = issues(p);
        let count = warnings.len();
        let mut header = row().child(label(tr("Term")).w(s.px(62.)));
        let mut bar = row().child(div().w(s.px(62.)));
        for (i, cols) in planes.iter().enumerate() {
            let (title, all) = if i == 0 {
                ("Inputs", 0..n)
            } else {
                ("Outputs", n..total)
            };
            bar = bar.child(
                self.grid_scroll(i, tr(title), all, cols.clone())
                    .w(s.px(width)),
            );
            header = header.child(row().w(s.px(width)).children(cols.clone().map(|c| {
                label(if c < n {
                    format!("I{}", n - 1 - c)
                } else {
                    format!("Q{}", total - 1 - c)
                })
                .text_color(color(if c >= n && warnings.contains(&(0, c)) {
                    s.p.danger
                } else {
                    s.p.muted
                }))
                .w(s.px(36.))
                .text_center()
                .font_family(mono())
            })))
        }
        let owner = self.owner.clone();
        let list = gpui::uniform_list("pla-terms", t as usize, move |range, _, cx| {
            let Some(view) = owner.upgrade() else {
                return vec![];
            };
            let state = &view.read(cx).panels;
            let grid = &state.grid;
            let p = state.pla.draft();
            range
                .map(|r| {
                    let mut line = row().h(s.height()).child(
                        label((r + 1).to_string())
                            .w(s.px(62.))
                            .font_family(mono())
                            .text_color(color(if warnings.contains(&(r, 0)) {
                                s.p.danger
                            } else {
                                s.p.muted
                            })),
                    );
                    for (i, cols) in planes.iter().enumerate() {
                        let pane = row()
                            .w(s.px(width))
                            .h_full()
                            .children(cols.clone().map(|c| {
                                let (glyph, tone) = if c < n {
                                    match p.input(r as u8, c as u8) {
                                        PlaInput::Direct => ("1", s.a.selected_fg),
                                        PlaInput::Inverted => ("0", s.p.danger),
                                        PlaInput::Disconnected => ("—", s.p.muted),
                                    }
                                } else if p.output(r as u8, (c - n) as u8) {
                                    ("●", s.a.selected_fg)
                                } else {
                                    ("·", s.p.muted)
                                };
                                let click = owner.clone();
                                let cell = row()
                                    .id(("pla-cell", r * total + c))
                                    .w(s.px(36.))
                                    .h_full()
                                    .font_family(mono())
                                    .justify_center()
                                    .text_color(color(tone))
                                    .border_1()
                                    .border_color(color(if (grid.row, grid.col) == (r, c) {
                                        s.a.focus_ring
                                    } else {
                                        s.p.hairline
                                    }))
                                    .bg(color(if grid.cross(r, c) {
                                        s.a.soft
                                    } else if r % 2 == 0 {
                                        s.p.surface
                                    } else {
                                        s.p.sunken
                                    }))
                                    .cursor_pointer()
                                    .child(glyph)
                                    .on_click(move |e, w, cx| {
                                        let _ = click.update(cx, |v, cx| {
                                            v.pla_action(
                                                Op::Cycle(r, c, e.modifiers().shift),
                                                w,
                                                cx,
                                            )
                                        });
                                        cx.stop_propagation()
                                    });
                                let tip = if c < n {
                                    tf!("Term {} · input bit {}", r + 1, n - 1 - c)
                                } else {
                                    tf!("Term {} · output bit {}", r + 1, total - 1 - c)
                                };
                                hint(grid::hover(cell, owner.clone(), r, c), s, tip)
                            }));
                        line = line.child(grid::plane(pane, owner.clone(), i))
                    }
                    line
                })
                .collect()
        })
        .track_scroll(&state.grid_list)
        .h(s.px((self.panel_height() - 290.)
            .clamp(84., 400.)
            .min(t as f32 * s.m.control)))
        .w_full()
        .flex_shrink_0();
        let mut body=self.stack()
            .child(tf!("{} inputs · {} AND terms · {} outputs",a,t,b))
            .child(self.note(tr("Input: — disconnected, 1 direct, 0 inverted. Click to cycle. Output: ● connected.")))
            .child(self.line().child(self.note(tr("Columns run from high bit to low bit. Empty terms or outputs evaluate to E.")))
            .child(self.button(tf!("Next empty ({})",count),Button::Secondary,count>0,Action::Panel(Event::Pla(Op::Next)))))
            .child(bar).child(header).child(list);
        if state.pla_failed {
            body = body.child(self.warning(tr(
                "Cannot apply this table. The PLA target changed or is invalid.",
            )))
        }
        self.frame(
            tr("PLA programming table"),
            body,
            self.line()
                .child(self.btn("Clear contents", true, Event::Pla(Op::Clear)))
                .child(self.btn(
                    "Undo clear",
                    state.pla.can_undo_clear(),
                    Event::Pla(Op::Undo),
                ))
                .child(div().flex_1())
                .child(self.btn("Cancel", true, Event::Close))
                .child(self.apply_hint())
                .child(self.primary("Apply", true, Event::Pla(Op::Apply))),
        )
    }
}
