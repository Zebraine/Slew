use super::*;
use logisim_core::PlaInput;

#[derive(Clone, Copy)]
pub(crate) enum Op {
    Input(u8, u8),
    Output(u8, u8),
    Clear,
    Apply,
}

impl GpuiWorkspace {
    pub(super) fn pla_action(&mut self, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        let p = &mut self.panels.pla;
        match op {
            Op::Input(r, c) => {
                p.cycle_input(r, c);
            }
            Op::Output(r, c) => {
                p.toggle_output(r, c);
            }
            Op::Clear => p.clear(),
            Op::Apply => {
                self.model.update(cx, |m, cx| {
                    p.apply(&mut m.editor);
                    m.editor.sync_after_frame();
                    cx.notify()
                });
                self.close_page(w, cx)
            }
        }
        cx.notify()
    }
}
impl Ui<'_> {
    pub(super) fn pla_view(&self) -> Div {
        let p = self.ws.panels.pla.draft();
        let (inputs, terms, outputs) = p.dimensions();
        let e = &self.model.editor;
        let label_text = e
            .pla_target
            .and_then(|(placing, id)| {
                if placing {
                    Some(&e.template)
                } else {
                    e.session.circuit.component(id)
                }
            })
            .map(|c| c.label.clone())
            .unwrap_or_default();
        let mut b = column()
            .gap(self.skin.gap())
            .child(label_text)
            .child(tf!(
                "{} inputs · {} AND terms · {} outputs",
                inputs,
                terms,
                outputs
            ))
            .child(self.note(tr(
                "Input: — disconnected, 1 direct, 0 inverted. Click to cycle. Output: ● connected.",
            )));
        let total = inputs + outputs;
        let capacity = ((self.panel_width() - 105.) / 36.).clamp(1., total as f32) as u8;
        let bands = if total <= capacity {
            [0..total, total..total]
        } else {
            [0..inputs, inputs..total]
        };
        let empty_term = |r| (0..inputs).all(|c| p.input(r, c) == PlaInput::Disconnected);
        let empty_output = |c| (0..terms).all(|r| !p.output(r, c));
        let warn = (0..terms).any(empty_term) || (0..outputs).any(empty_output);
        let s = self.skin;
        let status = |empty| color(if empty { s.p.danger } else { s.p.muted });
        b = b.child(div().text_color(status(warn)).child(tr(
            "Columns run from high bit to low bit. Empty terms or outputs evaluate to E.",
        )));
        for plane in bands {
            let end = plane.end;
            for start in plane.step_by(capacity as usize) {
                let band = start..end.min(start + capacity);
                let line = || row().flex_shrink_0().gap(s.px(3.));
                let mut header = line().child(label(tr("Term")).w(s.px(54.)));
                for c in band.clone() {
                    let name = if c < inputs {
                        format!("I{}", inputs - c - 1)
                    } else {
                        format!("Q{}", total - c - 1)
                    };
                    header = header.child(
                        label(name)
                            .w(s.px(32.))
                            .text_center()
                            .text_color(status(c >= inputs && empty_output(c - inputs))),
                    )
                }
                b = b.child(header);
                for r in 0..terms {
                    let mut cells = line().child(
                        label((r + 1).to_string())
                            .text_color(status(empty_term(r)))
                            .w(s.px(54.)),
                    );
                    for c in band.clone() {
                        let (value, on, op, tip) = if c < inputs {
                            let v = p.input(r, c);
                            (
                                match v {
                                    PlaInput::Disconnected => "—",
                                    PlaInput::Direct => "1",
                                    PlaInput::Inverted => "0",
                                },
                                v != PlaInput::Disconnected,
                                Op::Input(r, c),
                                tf!("Term {} · input bit {}", r + 1, inputs - 1 - c),
                            )
                        } else {
                            let v = p.output(r, c - inputs);
                            (
                                if v { "●" } else { "·" },
                                v,
                                Op::Output(r, c - inputs),
                                tf!("Term {} · output bit {}", r + 1, total - 1 - c),
                            )
                        };
                        cells = cells.child(hint(
                            self.toggle(value, on, Action::Panel(Event::Pla(op)))
                                .w(s.px(32.)),
                            s,
                            tip,
                        ))
                    }
                    b = b.child(cells)
                }
            }
        }
        self.frame(
            tr("PLA programming table"),
            b,
            self.line()
                .child(self.btn("Clear contents", true, Event::Pla(Op::Clear)))
                .child(self.btn("Cancel", true, Event::Close))
                .child(self.primary("Apply", true, Event::Pla(Op::Apply))),
        )
    }
}
