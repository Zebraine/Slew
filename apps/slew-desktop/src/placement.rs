//! Catalogue pointer capture is local to the shell. Only a valid drop
//! enters the shared editor's placement transaction.
use crate::{State, symbols::Symbol};
use rune::{Cursor, El, Phase};
use slew_app::workspace::{Action, WorkspaceExt};
use slew_core::{Kind, Point};
use slew_editor::{PointF, editor::Tool};

const SLOP: f32 = 4.;
#[derive(Clone, Copy)]
pub struct Placement {
    pub symbol: Symbol,
    pub revision: u64,
    pub at: Option<[f32; 2]>,
}
impl Placement {
    pub fn snapped(s: &State, [x, y]: [f32; 2]) -> Option<Point> {
        let pos = PointF::new(x - s.slot[0], y - s.slot[1]);
        s.view
            .rect
            .contains(pos)
            .then(|| s.m.editor.snap(s.view.world(pos), 7. / s.view.camera.zoom))
    }
    fn commit(self, s: &mut State) {
        if self.revision != s.m.document_revision() || s.blocked() || s.art() || s.popup.is_some() {
            return;
        }
        let Some(at) = self.at.and_then(|pos| Self::snapped(s, pos)) else {
            return;
        };
        let tool = match self.symbol {
            Symbol::Builtin(k) => Action::Tool(Tool::Place(k)),
            Symbol::Circuit(id) if s.m.project().can_instantiate(s.m.active_circuit(), id) => {
                Action::Tool(Tool::Place(Kind::Subcircuit(id)))
            }
            Symbol::Plugin(i, j)
                if s.m
                    .libraries
                    .get(i)
                    .and_then(|l| l.manifest.tools.get(j))
                    .is_some() =>
            {
                Action::Plugin(i, j)
            }
            _ => return,
        };
        s.shell.nav.focused = None;
        s.m.apply_action(tool);
        s.m.editor.place(at);
        s.m.editor.sync_after_frame();
        s.m.refresh_focus();
        s.collect_effects();
        s.sync(slew_app::Trigger::Workspace);
        s.update_hover();
    }
}

pub fn source(s: &State, b: El, symbol: Symbol) -> El {
    if s.art()
        || matches!(symbol,Symbol::Circuit(id) if !s.m.project().can_instantiate(s.m.active_circuit(),id))
    {
        return b;
    }
    let held = s
        .placement
        .is_some_and(|d| d.symbol == symbol && d.at.is_some());
    b.cursor(if held { Cursor::Grabbing } else { Cursor::Grab })
        .click_slop(SLOP)
        .on_drag(move |s: &mut State, d, tx| {
            tx.instant();
            if d.phase == Phase::Down {
                s.placement = Some(Placement {
                    symbol,
                    at: None,
                    revision: s.m.document_revision(),
                });
                return;
            }
            if d.cancelled() {
                s.placement = None;
                return;
            }
            let Some(drag) = &mut s.placement else { return };
            // Match Rune's per-axis click slop so a drag cannot also click.
            if drag.at.is_some() || d.dx.abs().max(d.dy.abs()) > SLOP {
                drag.at = Some(d.window_point());
            }
            if d.phase == Phase::Up
                && let Some(done) = s.placement.take()
            {
                done.commit(s)
            }
        })
}
