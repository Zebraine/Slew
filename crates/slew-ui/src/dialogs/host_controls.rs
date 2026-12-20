use super::*;
use slew_app::dialogs::host_controls::Step;
pub(super) use slew_app::dialogs::host_controls::Stop;
impl Ui<'_> {
    pub(crate) fn host_button(&self, a: &Action) -> bool {
        if !self.ws.panels.trap_buttons() {
            return false;
        }
        let Action::Panel(event) = a else {
            return false;
        };
        self.ws.panels.ring.register(event, self.ws.edit.is_some())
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
        let field = match &self.edit {
            Some((Field::Panel(field), _)) => Some(*field),
            Some(_) => return false,
            None => None,
        };
        let next = match self.panels.ring.step(k, shift, field) {
            Step::Ignore => return false,
            Step::Handled => return true,
            Step::Dispatch(event) => {
                self.panel_event(event, w, cx);
                return true;
            }
            Step::Focus(next) => next,
        };
        self.finish_text(Edit::Commit, w, cx);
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
            Stop::Copy(index, _) if matches!(self.panels.host, Some(HostDialog::Plugins(_))) => {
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
        true
    }
    pub(super) fn next_error(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((i, value)) = self.panels.next_error() else {
            return;
        };
        self.panels.page_scroll.scroll_to_item(i + 1);
        self.start_text(Field::Panel(Input::Location(i)), value, 4096, false, w, cx)
    }
}
