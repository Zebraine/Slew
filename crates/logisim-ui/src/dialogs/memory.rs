use super::*;
use logisim_core::MemoryContents;
use logisim_editor::{
    SignalTone,
    memory::{Edit as Write, MemoryImportTarget},
};

// Reserve one sentinel character beyond the eight meaningful hex digits.
// Never turn an overlong paste into a valid destination by truncating it.
fn parse_word(text: &str, bits: u8) -> Option<u32> {
    if text.len() > 8 {
        return None;
    }
    logisim_editor::memory::parse_word(text, bits)
}
#[derive(Clone, Copy)]
pub(crate) enum Op {
    Page(u32),
    Select(u32),
    Write(Write),
    Clear,
    Cancel,
}
#[derive(Default)]
pub(super) struct Drafts {
    pub address: String,
    pub through: String,
    pub word: String,
    pub confirm: Option<MemoryImportTarget>,
    pub failed: bool,
}
impl Drafts {
    pub fn reset(&mut self, m: &crate::CanvasModel, c: &logisim_core::Component) {
        let d = &m.memory;
        let digits = c.memory.address_bits.div_ceil(4) as usize;
        self.address = format!("{:0digits$X}", d.address);
        self.through = format!("{:0digits$X}", d.last);
        self.word = if c.kind == Kind::Ram && !m.editor.simulation.view.memories.contains_key(&c.id)
        {
            String::new()
        } else {
            d.value.clone()
        };
        self.failed = false;
        self.confirm = None;
    }
    fn validate(&self, c: &logisim_core::Component) -> Result<(u32, u32, u32), String> {
        let bits = c.memory.address_bits;
        let a = parse_word(&self.address, bits)
            .ok_or_else(|| tf!("Address must be hexadecimal within {} bits.", bits))?;
        let z = parse_word(&self.through, bits)
            .ok_or_else(|| tf!("Through must be hexadecimal within {} bits.", bits))?;
        if z < a {
            return Err(tr("Through must be at least Address.").into());
        }
        let v = parse_word(&self.word, c.bits)
            .ok_or_else(|| tf!("Enter a hexadecimal value within {} bits.", c.bits))?;
        Ok((a, z, v))
    }
    fn write(&mut self, m: &mut crate::CanvasModel, op: Write) -> bool {
        let Some(target) = m.editor.memory_import_target() else {
            return false;
        };
        let d = &mut m.memory;
        if matches!(op, Write::Clear) {
            if self.confirm.take().as_ref() != Some(&target) {
                return false;
            }
        } else {
            let Ok((start, end, value)) = self.validate(target.component()) else {
                return false;
            };
            d.address = start;
            d.last = end;
            d.set_page(
                start / logisim_editor::memory::PAGE_SIZE,
                target.component().memory_capacity(),
            );
            d.value = format!("{value:X}");
        }
        if !d.apply(&mut m.editor, op) {
            return false;
        }
        if matches!(op, Write::Clear) {
            d.value = "0".into();
            self.word = "0".into()
        }
        m.editor.sync_after_frame();
        true
    }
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
                if let Some((c, _)) = m.memory.prepare(&mut m.editor) {
                    self.panels.hex.reset(m, &c);
                }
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
        let m = self.model.read(cx);
        let Some(t) = m.editor.memory_import_target() else {
            return false;
        };
        let c = t.component();
        let h = &self.panels.hex;
        if h.confirm.is_some() {
            if k == "escape" {
                self.memory_action(Op::Cancel, cx)
            }
            return true;
        }
        if let Some((f, _)) = &self.edit {
            if k == "enter" && matches!(f, Field::Panel(Input::Word | Input::Address)) {
                let word = matches!(f, Field::Panel(Input::Word));
                let a = parse_word(&h.address, c.memory.address_bits);
                if word && h.validate(c).is_ok() {
                    self.panel_event(Event::Memory(Op::Write(Write::Word)), w, cx);
                } else if !word && let Some(a) = a {
                    self.panel_event(Event::Memory(Op::Select(a)), w, cx)
                }
                return true;
            }
            return false;
        }
        let a = m.memory.address;
        let delta = match k {
            "left" => -1,
            "right" => 1,
            "up" => -4,
            "down" => 4,
            "tab" | "iso_left_tab" => {
                if back {
                    -1
                } else {
                    1
                }
            }
            "pageup" | "page_up" => -32,
            "pagedown" | "page_down" => 32,
            "f2" | "enter" => {
                self.start_text(Field::Panel(Input::Word), h.word.clone(), 9, false, w, cx);
                return true;
            }
            _ => return false,
        };
        let addr = a.saturating_add_signed(delta);
        if addr < c.memory_capacity() {
            self.memory_action(Op::Select(addr), cx)
        }
        true
    }
    pub(super) fn memory_action(&mut self, op: Op, cx: &mut Context<Self>) {
        if matches!(op, Op::Clear) {
            self.panels.ring.active = Some(host_controls::Stop::Keep)
        }
        let h = &mut self.panels.hex;
        self.model.update(cx, |m, cx| match op {
            Op::Cancel => h.confirm = None,
            Op::Clear => h.confirm = m.editor.memory_import_target(),
            Op::Write(write) => {
                h.failed = !h.write(m, write);
                cx.notify()
            }
            Op::Page(_) | Op::Select(_) => {
                if let Some((c, data)) = m.memory.prepare(&mut m.editor) {
                    let addr = match op {
                        Op::Page(n) => n * 32 + m.memory.address % 32,
                        Op::Select(addr) => addr,
                        _ => unreachable!(),
                    };
                    if addr < c.memory_capacity() {
                        m.memory.select_address(addr, &data);
                        h.reset(m, &c)
                    }
                }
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
        let settings = self.model.settings;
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_destination_cannot_reuse_previous_word_or_dispatch_clear() {
        for kind in [Kind::Rom, Kind::Ram] {
            let mut m = crate::CanvasModel::default();
            let mut c = logisim_core::Component::new(kind, logisim_core::Point::ZERO);
            c.memory.address_bits = 8;
            c.bits = 8;
            let id = m.editor.session.circuit.add_component(c);
            m.editor.sync_project();
            m.editor.memory_target = Some((false, id));
            let (_, data) = m.memory.prepare(&mut m.editor).unwrap();
            m.memory.select_address(2, &data);
            let mut drafts = Drafts {
                address: "100".into(),
                through: "03".into(),
                word: "A5".into(),
                ..Default::default()
            };
            for op in [Write::Word, Write::Range, Write::Clear] {
                assert!(!drafts.write(&mut m, op))
            }
            drafts.address = "02".into();
            for through in ["01", "zz", "100"] {
                drafts.through = through.into();
                assert!(!drafts.write(&mut m, Write::Range));
                assert!(!drafts.write(&mut m, Write::Word));
            }
            assert!(m.editor.simulation.actions.is_empty());
            assert_eq!(
                m.editor
                    .session
                    .circuit
                    .component(id)
                    .unwrap()
                    .memory
                    .contents
                    .get(2),
                0
            );
        }
    }
}
