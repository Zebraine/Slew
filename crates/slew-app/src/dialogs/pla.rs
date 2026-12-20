use super::DialogState;
use crate::WorkspaceState;
use slew_core::{Pla, PlaInput};

#[derive(Clone, Copy)]
pub enum Op {
    Cycle(usize, usize, bool),
    Clear,
    Undo,
    Next,
    Apply,
    Discard,
}
pub fn issues(p: &Pla) -> Vec<(usize, usize)> {
    let (a, t, b) = p.dimensions();
    (0..t)
        .filter(|&r| (0..a).all(|c| p.input(r, c) == PlaInput::Disconnected))
        .map(|r| (r as usize, 0))
        .chain(
            (0..b)
                .filter(|&c| (0..t).all(|r| !p.output(r, c)))
                .map(|c| (0, (a + c) as usize)),
        )
        .collect()
}
impl DialogState {
    pub fn pla_key(&mut self, k: &str, cmd: bool, back: bool) -> Option<Op> {
        if self.discard {
            return None;
        }
        let p = &mut self.pla;
        let (a, t, b) = p.draft().dimensions();
        let grid = &mut self.grid;
        let (r, c) = (grid.row as u8, grid.col as u8);
        let op = match k {
            "enter" if cmd => Op::Apply,
            "z" if cmd => Op::Undo,
            "space" => Op::Cycle(grid.row, grid.col, back),
            "1" | "0" | "-" | "minus" => {
                if c < a {
                    p.set_input(
                        r,
                        c,
                        match k {
                            "1" => PlaInput::Direct,
                            "0" => PlaInput::Inverted,
                            _ => PlaInput::Disconnected,
                        },
                    )
                } else {
                    p.set_output(r, c - a, k == "1")
                }
                return None;
            }
            _ => {
                grid.navigate(k, t as usize, 0..(a + b) as usize);
                return None;
            }
        };
        Some(op)
    }
    /// Return true when the caller should close the editor.
    pub fn pla_action(&mut self, m: &mut WorkspaceState, op: Op) -> bool {
        let s = self;
        let p = &mut s.pla;
        match op {
            Op::Cycle(r, c, reverse) => {
                s.grid.select(r, c);
                let a = p.draft().dimensions().0 as usize;
                if c < a {
                    p.cycle_input(r as u8, c as u8);
                    if reverse {
                        p.cycle_input(r as u8, c as u8);
                    }
                } else {
                    p.toggle_output(r as u8, (c - a) as u8);
                }
            }
            Op::Clear => p.clear(),
            Op::Undo => p.undo_clear(),
            Op::Next => {
                let list = issues(p.draft());
                let next = list
                    .iter()
                    .position(|v| *v == (s.grid.row, s.grid.col))
                    .map_or(0, |i| i + 1);
                if let Some(&(r, c)) = list.get(next).or_else(|| list.first()) {
                    s.grid.select(r, c)
                }
            }
            Op::Discard => return s.discard,
            Op::Apply => {
                if p.apply(&mut m.editor) {
                    m.editor.sync_after_frame();
                    return true;
                }
                s.pla_failed = true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_and_grid_edits_update_issues_and_guard_discard() {
        let mut m = WorkspaceState::default();
        let mut s = DialogState::default();
        let id = m
            .editor
            .session
            .circuit
            .add_component(slew_core::Component::new(
                slew_core::Kind::PlaRom,
                slew_core::Point::ZERO,
            ));
        m.editor.sync_project();
        assert!(s.open_page(
            &mut m,
            crate::workspace::Dialog::Pla { placing: false, id },
            false
        ));
        s.pla_action(&mut m, Op::Clear);
        let (a, t, b) = s.pla.draft().dimensions();
        assert_eq!(issues(s.pla.draft()).len(), usize::from(t) + usize::from(b));
        s.pla_key("1", false, false);
        assert_eq!(s.pla.draft().input(0, 0), PlaInput::Direct);
        s.pla_action(&mut m, Op::Cycle(0, usize::from(a), false));
        assert_eq!(
            issues(s.pla.draft()).len(),
            usize::from(t) + usize::from(b) - 2
        );
        s.pla_action(&mut m, Op::Clear);
        s.pla_action(&mut m, Op::Undo);
        assert!(s.pla.draft().output(0, 0));
        assert!(!s.pla_action(&mut m, Op::Discard));
        assert!(!s.request_close());
        assert!(s.discard && s.trap_buttons());
        assert!(s.pla_action(&mut m, Op::Discard));
        assert!(!s.request_close());
        let op = s.pla_key("enter", true, false).unwrap();
        assert!(s.pla_action(&mut m, op));
        assert!(
            m.editor
                .session
                .circuit
                .component(id)
                .unwrap()
                .pla
                .output(0, 0)
        );
    }
}
