use super::*;
use logisim_core::MemoryContents;
use logisim_editor::{
    SignalTone,
    memory::{Edit as Write, MemoryImportTarget, parse_word},
};

#[derive(Clone, Copy)]
pub(crate) enum Op {
    Page(u32),
    Select(u32),
    Write(Write),
}

impl GpuiWorkspace {
    pub fn complete_memory_import(
        &mut self,
        target: &MemoryImportTarget,
        contents: MemoryContents,
        cx: &mut Context<Self>,
    ) -> bool {
        self.model.update(cx, |m, cx| {
            let ok = m
                .memory
                .complete_memory_import(&mut m.editor, target, contents);
            if ok {
                m.memory.prepare(&mut m.editor);
                cx.notify()
            }
            ok
        })
    }
    pub(super) fn set_address(&mut self, key: Input, text: &str, cx: &mut Context<Self>) {
        let Some(target) = self.model.read(cx).editor.memory_import_target() else {
            return;
        };
        let Some(address) = parse_word(text, target.component().memory.address_bits) else {
            return;
        };
        if key == Input::Address {
            self.memory_action(Op::Select(address), cx)
        } else {
            self.model
                .update(cx, |m, _| m.memory.last = address.max(m.memory.address))
        }
    }
    pub(super) fn memory_action(&mut self, op: Op, cx: &mut Context<Self>) {
        self.model.update(cx, |m, cx| {
            let d = &mut m.memory;
            let e = &mut m.editor;
            if let Op::Write(write) = op {
                if d.apply(e, write) {
                    if matches!(write, Write::Clear) {
                        d.value = "0".into()
                    }
                    e.sync_after_frame();
                    cx.notify()
                }
                return;
            }
            if let Some((c, data)) = d.prepare(e) {
                match op {
                    Op::Page(n) => d.set_page(n, c.memory_capacity()),
                    Op::Select(addr) if addr < c.memory_capacity() => d.select_address(addr, &data),
                    _ => {}
                }
            }
        });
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
        let valid = parse_word(&d.value, c.bits).is_some();
        let write = |key, op| self.btn(key, valid, Event::Memory(Op::Write(op)));
        b = b
            .child(
                self.line()
                    .child(tr("Address (hex)"))
                    .child(self.field(Input::Address, format!("{:0digits$X}", d.address), 8))
                    .child(tr("Value (hex)"))
                    .child(self.field(Input::Word, &d.value, 8))
                    .child(write("Write word", Write::Word)),
            )
            .child(
                self.line()
                    .child(tr("Through address (hex)"))
                    .child(self.field(Input::Last, format!("{:0digits$X}", d.last), 8))
                    .child(write("Fill range", Write::Range))
                    .child(self.btn(
                        "Clear contents",
                        true,
                        Event::Memory(Op::Write(Write::Clear)),
                    )),
            );
        if !valid {
            b = b.child(self.warning(tf!("Enter a hexadecimal value within {} bits.", c.bits)))
        }
        let settings = self.model.settings;
        for start in d.addresses(capacity).step_by(4) {
            let mut cells = row()
                .flex_shrink_0()
                .gap(self.skin.gap())
                .child(label(format!("{start:0digits$X}")).w(self.skin.px(78.)));
            for addr in start..(start + 4).min(capacity) {
                let value = data.map_or(0, |m| m.get(addr));
                let mut cell = self
                    .toggle(
                        format!("{value:0words$X}"),
                        addr == d.address,
                        Action::Panel(Event::Memory(Op::Select(addr))),
                    )
                    .flex_1();
                if ram {
                    cell = cell.text_color(color(
                        settings
                            .signal_palette
                            .text_ink(settings.theme, SignalTone::word(c.bits, value)),
                    ))
                }
                cells = cells.child(cell)
            }
            b = b.child(cells)
        }
        let page = d.page();
        let pages = logisim_editor::memory::MemoryEditor::pages(capacity);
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
