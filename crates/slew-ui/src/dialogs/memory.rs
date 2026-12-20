use super::*;
pub(super) use slew_app::dialogs::memory::Op;
use slew_app::dialogs::memory::{Key, parse_word};
use slew_core::MemoryContents;
use slew_editor::{
    SignalTone,
    memory::{Edit as Write, MemoryImportTarget},
};
impl GpuiWorkspace {
    pub fn complete_memory_import(
        &mut self,
        target: &MemoryImportTarget,
        contents: MemoryContents,
        cx: &mut Context<Self>,
    ) -> bool {
        self.model.update(cx, |m, cx| {
            let ok = self.panels.hex.complete_import(m, target, contents);
            if ok {
                cx.notify()
            }
            ok
        })
    }
    pub(super) fn memory_key(
        &mut self,
        k: &str,
        back: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let editing = match &self.edit {
            Some((Field::Panel(input), _)) => Some(*input),
            Some(_) => return false,
            None => None,
        };
        match self.panels.hex.key(self.model.read(cx), k, back, editing) {
            Key::Ignore => return false,
            Key::Handled => {}
            Key::EditWord => self.start_text(
                Field::Panel(Input::Word),
                self.panels.hex.word.clone(),
                9,
                false,
                w,
                cx,
            ),
            Key::Apply(op) if editing.is_some() => self.panel_event(Event::Memory(op), w, cx),
            Key::Apply(op) => self.memory_action(op, cx),
        }
        true
    }
    pub(super) fn memory_action(&mut self, op: Op, cx: &mut Context<Self>) {
        self.model.update(cx, |m, cx| {
            self.panels.memory_action(m, op);
            if matches!(op, Op::Write(_)) {
                cx.notify()
            }
        });
        cx.notify()
    }
}
impl Ui<'_> {
    pub(super) fn memory_view(&self) -> Div {
        let d = &self.model.memory;
        let e = &self.model.editor;
        let Some(target) = e.memory_import_target() else {
            return self.frame(
                tr("Error"),
                self.warning(tr(
                    "The memory target changed. Open its contents editor and try again.",
                )),
                self.line().child(self.btn("Close", true, Event::Close)),
            );
        };
        let c = target.component();
        let ram = c.kind == Kind::Ram;
        let data = if ram {
            e.simulation.view.memories.get(&c.id)
        } else {
            Some(&c.memory.contents)
        };
        let capacity = c.memory_capacity();
        let digits = c.memory.address_bits.div_ceil(4) as usize;
        let words = c.bits.div_ceil(4) as usize;
        let help = if ram {
            "RAM contents belong to this simulation instance. Reset clears them; circuit files do not save them."
        } else {
            "ROM contents are saved with the circuit. Edits support Undo."
        };
        let h = &self.ws.panels.hex;
        if h.confirm.is_some() {
            return self.frame(
                tr("Clear contents"),
                self.stack()
                    .child(format!(
                        "{} #{} · {}",
                        if ram { "RAM" } else { "ROM" },
                        c.id,
                        c.label
                    ))
                    .child(tf!("{} words · {} bits per word", capacity, c.bits))
                    .child(self.warning(tr(if ram {
                        "Clear all live RAM words? This cannot be undone."
                    } else {
                        "Clear all ROM words in this document?"
                    })))
                    .child(self.note(tr(help))),
                self.line()
                    .child(self.button(
                        tr("Clear contents"),
                        Button::Danger,
                        true,
                        Action::Panel(Event::Memory(Op::Write(Write::Clear))),
                    ))
                    .child(div().flex_1())
                    .child(self.btn("Cancel", true, Event::Memory(Op::Cancel))),
            );
        }
        let import = tr("Replaces all words; missing addresses become zero.");
        let mut b = column()
            .gap(self.skin.gap())
            .child(c.label.clone())
            .child(self.note(tr(help)))
            .child(tf!("{} words · {} bits per word", capacity, c.bits))
            .child(
                self.line()
                    .child(self.btn("Import .hex…", true, Event::File(FileAction::ImportMemory)))
                    .child(self.note(import)),
            );
        let resolved = h.validate(c);
        let valid = resolved.is_ok();
        let write = |key, op| self.btn(key, valid, Event::Memory(Op::Write(op)));
        b = b
            .child(
                self.line()
                    .child(tr("Address (hex)"))
                    .child(self.field(Input::Address, &h.address, 9))
                    .child(self.btn(
                        "Go",
                        parse_word(&h.address, c.memory.address_bits).is_some(),
                        Event::Memory(Op::Select(
                            parse_word(&h.address, c.memory.address_bits).unwrap_or_default(),
                        )),
                    ))
                    .child(tr("Value (hex)"))
                    .child(self.field(Input::Word, &h.word, 9))
                    .child(write("Write word", Write::Word)),
            )
            .child(
                self.line()
                    .child(tr("Through address (hex)"))
                    .child(self.field(Input::Last, &h.through, 9))
                    .child(write("Fill range", Write::Range))
                    .child(self.btn("Clear contents", true, Event::Memory(Op::Clear))),
            );
        let mut range = None;
        match resolved {
            Err(msg) => b = b.child(self.warning(msg)),
            Ok((a, z, v)) => {
                range = Some(a..=z);
                b = b.child(
                    label(tf!(
                        "Write {} at {} · Fill {}–{} ({} words)",
                        format!("{v:0words$X}"),
                        format!("{a:0digits$X}"),
                        format!("{a:0digits$X}"),
                        format!("{z:0digits$X}"),
                        z - a + 1
                    ))
                    .font_family(mono()),
                )
            }
        }
        if h.failed {
            b = b.child(self.warning(tr(
                "The memory target changed. Open its contents editor and try again.",
            )))
        }
        if data.is_none() {
            b = b.child(self.note(tr("RAM snapshot unavailable")))
        }
        let s = self.skin;
        b = b.child(
            row()
                .gap(s.gap())
                .child(div().w(s.px(78.)))
                .children((0..4).map(|i| {
                    label(format!("+{i}"))
                        .font_family(mono())
                        .flex_1()
                        .text_center()
                })),
        );
        for start in d.addresses(capacity).step_by(4) {
            let mut cells = row().flex_shrink_0().gap(self.skin.gap()).child(
                label(format!("{start:0digits$X}"))
                    .font_family(mono())
                    .w(self.skin.px(78.)),
            );
            for addr in start..(start + 4).min(capacity) {
                let value = data.map_or(0, |m| m.get(addr));
                let mut cell = self
                    .toggle(
                        if data.is_none() {
                            "—".into()
                        } else {
                            format!("{value:0words$X}")
                        },
                        range.as_ref().is_some_and(|r| r.contains(&addr)),
                        Action::Panel(Event::Memory(Op::Select(addr))),
                    )
                    .font_family(mono())
                    .when(addr == d.address, |v| v.shadow(s.ring()))
                    .flex_1();
                if ram && data.is_some() && !range.as_ref().is_some_and(|r| r.contains(&addr)) {
                    cell =
                        cell.text_color(color(s.signals.text_ink(SignalTone::word(c.bits, value))))
                }
                cells = cells.child(cell)
            }
            b = b.child(cells)
        }
        let page = d.page();
        let pages = slew_editor::memory::MemoryEditor::pages(capacity);
        self.frame(
            tr(if ram { "RAM contents" } else { "ROM contents" }),
            b,
            self.line()
                .child(self.btn(
                    "Previous page",
                    page > 0,
                    Event::Memory(Op::Page(page.saturating_sub(1))),
                ))
                .child(format!("{} / {}", page + 1, pages))
                .child(self.btn(
                    "Next page",
                    page + 1 < pages,
                    Event::Memory(Op::Page(page + 1)),
                ))
                .child(self.btn("Close", true, Event::Close)),
        )
    }
}
