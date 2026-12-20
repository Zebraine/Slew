use super::{DialogState, Input, host_controls::Stop};
use crate::WorkspaceState;
use slew_core::Kind;
use slew_core::MemoryContents;
use slew_editor::{
    i18n::tr,
    memory::{Edit as Write, MemoryImportTarget},
    tf,
};

// Reserve one sentinel character beyond the eight meaningful hex digits.
// Never turn an overlong paste into a valid destination by truncating it.
pub fn parse_word(text: &str, bits: u8) -> Option<u32> {
    if text.len() > 8 {
        return None;
    }
    slew_editor::memory::parse_word(text, bits)
}
#[derive(Clone, Copy)]
pub enum Op {
    Page(u32),
    Select(u32),
    Write(Write),
    Clear,
    Cancel,
}
#[derive(Default)]
pub struct Drafts {
    pub address: String,
    pub through: String,
    pub word: String,
    pub confirm: Option<MemoryImportTarget>,
    pub failed: bool,
}
impl Drafts {
    pub fn reset(&mut self, m: &WorkspaceState, c: &slew_core::Component) {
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
    pub fn validate(&self, c: &slew_core::Component) -> Result<(u32, u32, u32), String> {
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
    pub fn write(&mut self, m: &mut WorkspaceState, op: Write) -> bool {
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
                start / slew_editor::memory::PAGE_SIZE,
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

pub enum Key {
    Ignore,
    Handled,
    EditWord,
    Apply(Op),
}
impl Drafts {
    pub fn complete_import(
        &mut self,
        m: &mut WorkspaceState,
        target: &MemoryImportTarget,
        contents: MemoryContents,
    ) -> bool {
        let ok = m
            .memory
            .complete_memory_import(&mut m.editor, target, contents);
        if ok && let Some((c, _)) = m.memory.prepare(&mut m.editor) {
            self.reset(m, &c)
        }
        ok
    }
    pub fn key(&self, m: &WorkspaceState, k: &str, back: bool, editing: Option<Input>) -> Key {
        let Some(t) = m.editor.memory_import_target() else {
            return Key::Ignore;
        };
        let c = t.component();
        if self.confirm.is_some() {
            return if k == "escape" {
                Key::Apply(Op::Cancel)
            } else {
                Key::Handled
            };
        }
        if let Some(field) = editing {
            return match (k, field) {
                ("enter", Input::Word) if self.validate(c).is_ok() => {
                    Key::Apply(Op::Write(Write::Word))
                }
                ("enter", Input::Address) => parse_word(&self.address, c.memory.address_bits)
                    .map_or(Key::Handled, |a| Key::Apply(Op::Select(a))),
                ("enter", Input::Word) => Key::Handled,
                _ => Key::Ignore,
            };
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
            "f2" | "enter" => return Key::EditWord,
            _ => return Key::Ignore,
        };
        let addr = a.saturating_add_signed(delta);
        if addr < c.memory_capacity() {
            Key::Apply(Op::Select(addr))
        } else {
            Key::Handled
        }
    }
}
impl DialogState {
    pub fn memory_action(&mut self, m: &mut WorkspaceState, op: Op) {
        if matches!(op, Op::Clear) {
            self.ring.active = Some(Stop::Keep)
        }
        let h = &mut self.hex;
        match op {
            Op::Cancel => h.confirm = None,
            Op::Clear => h.confirm = m.editor.memory_import_target(),
            Op::Write(write) => {
                h.failed = !h.write(m, write);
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
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_destination_cannot_reuse_previous_word_or_dispatch_clear() {
        for kind in [Kind::Rom, Kind::Ram] {
            let mut m = WorkspaceState::default();
            let mut c = slew_core::Component::new(kind, slew_core::Point::ZERO);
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

    #[test]
    fn overlong_pastes_are_rejected_and_clear_requires_confirmation() {
        let mut s = DialogState::default();
        let mut m = WorkspaceState::default();
        let mut c = slew_core::Component::new(Kind::Rom, slew_core::Point::ZERO);
        c.bits = 8;
        c.memory.address_bits = 8;
        let id = m.editor.session.circuit.add_component(c);
        m.editor.sync_project();
        assert!(s.open_page(
            &mut m,
            crate::workspace::Dialog::Memory { placing: false, id },
            false
        ));
        for field in [Input::Address, Input::Last, Input::Word] {
            s.typing(&mut m, field, "000000001");
            assert!(!s.hex.write(&mut m, Write::Word));
            s.typing(&mut m, field, "01");
        }
        s.typing(&mut m, Input::Word, "A5");
        s.memory_action(&mut m, Op::Write(Write::Word));
        assert!(!s.hex.failed);
        let value = |m: &WorkspaceState| {
            m.editor
                .session
                .circuit
                .component(id)
                .unwrap()
                .memory
                .contents
                .get(1)
        };
        assert_eq!(value(&m), 0xA5);
        s.memory_action(&mut m, Op::Clear);
        assert!(s.trap_buttons());
        s.memory_action(&mut m, Op::Cancel);
        assert!(!s.hex.write(&mut m, Write::Clear));
        assert_eq!(value(&m), 0xA5);
        s.memory_action(&mut m, Op::Clear);
        s.memory_action(&mut m, Op::Write(Write::Clear));
        assert_eq!(value(&m), 0);
        assert!(!s.hex.failed && !s.trap_buttons());
    }
}
