use super::host_dialogs::{HostDialog, Response};
use super::*;

#[derive(Default)]
pub(super) struct Ring {
    pub stops: std::cell::RefCell<Vec<Stop>>,
    pub active: Option<Stop>,
    issue: Option<usize>,
}
#[derive(Clone, PartialEq)]
pub(super) enum Stop {
    Respond(Response),
    Field(Input),
    Preview(preview::Op),
    NextError,
    Keep,
    Discard,
    Clear,
    Copy(usize, String),
    Picker(picker::Op),
}
impl Ring {
    pub fn new(dialog: &HostDialog) -> Self {
        use logisim_editor::SnapshotState;
        let active = match dialog {
            HostDialog::Recovery(r) if matches!(r.state, SnapshotState::Available { .. }) => {
                Some(Stop::Respond(Response::Recover))
            }
            HostDialog::Recovery(r) => Some(Stop::Copy(
                0,
                r.error
                    .clone()
                    .unwrap_or_else(|| tr("Damaged recovery snapshot").into()),
            )),
            d if d.picker().is_some() => None,
            _ => Some(Stop::Respond(Response::Cancel)),
        };
        Self {
            active,
            ..Default::default()
        }
    }
}
impl State {
    fn trap_buttons(&self) -> bool {
        self.host.is_some() || self.discard || self.hex.confirm.is_some()
    }
}
impl Ui<'_> {
    pub(crate) fn host_button(&self, a: &Action) -> bool {
        if !self.ws.panels.trap_buttons() {
            return false;
        }
        let Action::Panel(event) = a else {
            return false;
        };
        let stop = match event {
            Event::Respond(r) => Stop::Respond(r.clone()),
            Event::Settings(settings::Op::Copy(path)) => {
                Stop::Copy(self.ws.panels.ring.stops.borrow().len(), path.clone())
            }
            Event::Preview(z) => Stop::Preview(*z),
            Event::NextError => Stop::NextError,
            Event::Memory(memory::Op::Cancel) | Event::Close => Stop::Keep,
            Event::Memory(memory::Op::Write(logisim_editor::memory::Edit::Clear)) => Stop::Clear,
            Event::Pla(pla::Op::Discard) => Stop::Discard,
            Event::Picker(op) => Stop::Picker(op.clone()),
            _ => return false,
        };
        let ring = &self.ws.panels.ring;
        let active = self.ws.edit.is_none() && ring.active.as_ref() == Some(&stop);
        ring.stops.borrow_mut().push(stop);
        active
    }
}
impl GpuiWorkspace {
    pub(super) fn host_key(
        &mut self,
        k: &str,
        shift: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.panels.trap_buttons() {
            return false;
        }
        let tab = matches!(k, "tab" | "iso_left_tab");
        if !tab && self.edit.is_some() {
            return false;
        }
        let ring = &self.panels.ring;
        let current = if let Some((Field::Panel(field), _)) = &self.edit {
            Some(Stop::Field(*field))
        } else {
            ring.active.clone()
        };
        let stops = ring.stops.borrow();
        let n = stops.len();
        if n == 0 {
            return tab;
        }
        let pos = stops.iter().position(|v| Some(v) == current.as_ref());
        if tab || matches!(k, "left" | "right") {
            let prev = k == "left" || k == "iso_left_tab" || tab && shift;
            let index = if prev {
                (pos.unwrap_or_default() + n - 1) % n
            } else {
                pos.map_or(0, |i| (i + 1) % n)
            };
            let next = stops[index].clone();
            drop(stops);
            self.finish_text(Edit::Commit, w, cx);
            self.panels.ring.active = Some(next.clone());
            match next {
                Stop::Field(key) => {
                    let field = self
                        .panels
                        .fields
                        .borrow()
                        .iter()
                        .find(|f| f.0 == key)
                        .cloned();
                    if let Some((_, value, limit)) = field {
                        if let Input::Location(i) = key {
                            self.panels.page_scroll.scroll_to_item(i + 1)
                        }
                        self.start_text(Field::Panel(key), value, limit, false, w, cx)
                    }
                }
                Stop::Picker(picker::Op::Visit(path)) => {
                    if let Some(p) = self.panels.picker()
                        && let Some(i) = p
                            .directory
                            .ancestors()
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .position(|v| v == path)
                    {
                        self.panels.crumbs.scroll_to_item(2 * i)
                    }
                }
                Stop::NextError | Stop::Respond(Response::CheckAll) => {
                    self.panels.page_scroll.scroll_to_item(0)
                }
                Stop::Copy(index, _)
                    if matches!(self.panels.host, Some(HostDialog::Plugins(_))) =>
                {
                    let stops = self.panels.ring.stops.borrow();
                    if let Some(i) = stops[index..].iter().find_map(|s| {
                        if let Stop::Field(Input::Location(i)) = s {
                            Some(*i)
                        } else {
                            None
                        }
                    }) {
                        self.panels.page_scroll.scroll_to_item(i + 1)
                    }
                }
                Stop::Respond(Response::CheckPlugin(i) | Response::BrowsePlugin(i)) => {
                    self.panels.page_scroll.scroll_to_item(i + 1)
                }
                _ => {}
            }
            cx.notify();
            return true;
        }
        if !matches!(k, "enter" | "space") || pos.is_none() {
            return false;
        }
        drop(stops);
        let event = match current {
            Some(Stop::Respond(r)) => Event::Respond(r),
            Some(Stop::Copy(_, path)) => Event::Settings(settings::Op::Copy(path)),
            Some(Stop::NextError) => Event::NextError,
            Some(Stop::Keep) => Event::Close,
            Some(Stop::Clear) => {
                Event::Memory(memory::Op::Write(logisim_editor::memory::Edit::Clear))
            }
            Some(Stop::Discard) => Event::Pla(pla::Op::Discard),
            Some(Stop::Preview(z)) => Event::Preview(z),
            Some(Stop::Picker(op)) => Event::Picker(op),
            _ => return false,
        };
        self.panel_event(event, w, cx);
        true
    }
    pub(super) fn next_error(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let s = &mut self.panels;
        let Some(HostDialog::Plugins(rows)) = &s.host else {
            return;
        };
        let start = s.ring.issue.map_or(0, |i| i + 1);
        let Some(i) = (0..rows.len())
            .map(|i| (i + start) % rows.len())
            .find(|&i| rows[i].error.is_some())
        else {
            return;
        };
        s.ring.issue = Some(i);
        s.page_scroll.scroll_to_item(i + 1);
        let value = rows[i].location.clone();
        s.ring.active = None;
        self.start_text(Field::Panel(Input::Location(i)), value, 4096, false, w, cx)
    }
}
