//! Modal pages owned by the workbench. The host owns file transactions,
//! analysis against the simulator, and image writes.
mod bindings;
pub(crate) mod frequency;
mod generation;
mod grid;
mod host_controls;
mod host_dialogs;
mod memory;
mod picker;
mod pla;
mod preview;
mod project_options;
pub(crate) mod settings;
pub use slew_app::dialogs::AnalysisRequest;
pub use slew_app::dialogs::{
    ExportPreview, Format, HostDialog, HostInfo, Mode, Picker, PluginRow, PreferenceRequest,
    Response,
};

use crate::{
    Dialog, FileAction, GpuiWorkspace,
    widgets::*,
    workspace::{Action, Field, Ui, Zoom},
};
use gpui::{App, Context, Div, KeyDownEvent, Window, div, prelude::*};
use slew_core::{Id, Kind};
use slew_editor::{
    analysis::AnalysisController,
    generation::{Generator, Memory},
    i18n::tr,
    pla::PlaEditor,
    tf,
};

#[derive(Default)]
pub(crate) struct State {
    pub page: Option<Dialog>,
    pub host: Option<HostDialog>,
    pub responses: Vec<(HostDialog, Response)>,
    pub preferences: Vec<PreferenceRequest>,
    pub analysis: AnalysisController,
    analysis_snapshot: Option<generation::AnalysisSnapshot>,
    // Rebuilt from visible controls, in the same order used for keyboard traversal.
    fields: std::cell::RefCell<Vec<(Input, String, usize)>>,
    pub generator: Generator,
    expressions: Memory,
    computation: Option<generation::Job>,
    pla: PlaEditor,
    discard: bool,
    pla_failed: bool,
    grid: grid::Grid,
    rename: bool,
    hex: memory::Drafts,
    settings: settings::Page,
    scan: u64,
    picker_list: gpui::UniformListScrollHandle,
    ring: host_controls::Ring,
    preview: Option<Box<crate::view::LiveCanvas>>,
    pub(crate) pan: crate::input::Pointer,
    page_scroll: gpui::ScrollHandle,
    crumbs: gpui::ScrollHandle,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Input {
    Query,
    ViewZoom,
    ExportScale,
    ThemeColor(slew_editor::theme::ColorSlot),
    Number(usize),
    Variable(bool),
    Name,
    Expression,
    Address,
    Last,
    Word,
    Location(usize),
    Path,
    Directory,
}
#[derive(Clone)]
pub(crate) enum Event {
    Close,
    Shift(usize, bool),
    File(FileAction),
    Generation(generation::Op),
    Memory(memory::Op),
    Pla(pla::Op),
    Settings(settings::Op),
    Project(Id, bool),
    Respond(Response),
    Preview(preview::Op),
    NextError,
    JumpIssues,
    Picker(picker::Op),
}
impl State {
    pub(crate) fn clear_preview(&mut self, w: &mut Window) {
        if let Some(preview) = self.preview.take() {
            preview.sink.clear_project_caches(w);
        }
    }

    pub fn open(&self) -> bool {
        self.page.is_some() || self.host.is_some()
    }
    pub fn reset(&mut self) {
        // Keep serials monotonic across document replacements.
        self.analysis.cancel();
        self.generator.cancel_computation();
        let serial = self.generator.serial;
        *self = Self {
            analysis: std::mem::take(&mut self.analysis),
            scan: self.scan.wrapping_add(1),
            settings: settings::Page::at(self.settings.category),
            ..Default::default()
        };
        self.generator.serial = serial;
    }
    pub(crate) fn record_modifiers(&mut self, m: gpui::Modifiers) -> bool {
        let b = &mut self.settings.bindings;
        if b.capture.is_some() && b.modifiers != m {
            b.modifiers = m;
            true
        } else {
            false
        }
    }
    pub fn stop_capture(&mut self) {
        self.settings.bindings = Default::default()
    }
    pub fn typing(&mut self, model: &mut crate::CanvasModel, field: Input, text: &str) {
        match field {
            Input::Query => self.settings.search(text),
            Input::ViewZoom | Input::ExportScale => {
                if let Some(HostDialog::ExportPreview(p)) = &mut self.host {
                    if field == Input::ExportScale {
                        p.scale = text.into();
                    } else {
                        p.edit_zoom(text)
                    }
                }
            }
            Input::Variable(input) => {
                generation::variable(&mut self.generator, input).name = text.into()
            }
            Input::Name => self.generator.name = text.into(),
            Input::Expression => {
                self.generator.draft = text.into();
                self.generator.error = None;
            }
            Input::Address => self.hex.address = text.into(),
            Input::Last => self.hex.through = text.into(),
            Input::Word => {
                self.hex.word = text.into();
                model.memory.value = text.into()
            }
            Input::Path => {
                if let Some(p) = self.picker_mut() {
                    if p.filename != text {
                        p.clear_selection()
                    }
                    p.filename = text.into();
                    p.error = None
                }
            }
            Input::Directory => {
                if let Some(p) = self.picker_mut() {
                    p.path = text.into()
                }
            }
            Input::Location(i) => {
                if let Some(HostDialog::Plugins(rows)) = &mut self.host
                    && let Some(row) = rows.get_mut(i)
                {
                    row.edit(text)
                }
            }
            _ => {}
        }
    }
}

impl GpuiWorkspace {
    pub fn current_dialog(&self) -> Option<Dialog> {
        self.panels.page
    }
    pub fn host_dialog(&self) -> Option<&HostDialog> {
        self.panels.host.as_ref()
    }
    pub fn open_dialog(&mut self, d: Dialog, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.finish_edit(w, cx);
        let state = &mut self.panels;
        if d == Dialog::Settings && state.settings.rows.is_empty() {
            state.settings.rows = slew_editor::settings::registry::REGISTRY
                .iter()
                .map(|_| cx.focus_handle())
                .collect();
        }
        let ready = self.model.update(cx, |m, _| {
            let m = &mut m.state;
            let e = &mut m.editor;
            match d {
                Dialog::Memory { placing, id } => {
                    e.memory_target = Some((placing, id));
                    m.memory.prepare(e).is_some_and(|(c, _)| {
                        state.hex.reset(m, &c);
                        true
                    })
                }
                Dialog::Pla { placing, id } => {
                    e.pla_target = Some((placing, id));
                    state.pla.prepare(e).is_some()
                }
                Dialog::Analysis(id) => {
                    if state.analysis.request(
                        &e.session.project,
                        id,
                        self.document.partial,
                        &state.expressions,
                        &mut state.generator,
                    ) {
                        state
                            .generator
                            .open_for_project(&e.session.project, m.settings.truth_table);
                    } else if state.analysis.error().is_none() {
                        state.analysis_snapshot =
                            Some(generation::AnalysisSnapshot::new(&e.session.project))
                    }
                    true
                }
                Dialog::Generator => {
                    state
                        .generator
                        .open_for_project(&e.session.project, m.settings.truth_table);
                    true
                }
                _ => true,
            }
        });
        if !ready {
            return;
        }
        state.discard = false;
        state.pla_failed = false;
        state.grid = Default::default();
        state.rename = false;
        state.page_scroll = gpui::ScrollHandle::new();
        self.begin_panel(d);
        self.update_block(cx);
        w.focus(&self.focus, cx);
        self.run_generation(w, cx);
        cx.notify()
    }
    fn request_close(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.panels.page, Some(Dialog::Pla { .. })) && self.panels.pla.dirty() {
            self.panels.discard = !self.panels.discard;
            self.panels.ring.active = Some(host_controls::Stop::Keep);
            cx.notify()
        } else if self.panels.hex.confirm.take().is_some() {
            cx.notify()
        } else {
            self.close_page(w, cx)
        }
    }
    fn close_page(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.edit = None;
        let state = &mut self.panels;
        state.discard = false;
        state.hex.confirm = None;
        self.model.update(cx, |m, _| match state.page.take() {
            Some(Dialog::Memory { .. }) => m.state.memory.close(&mut m.state.editor),
            Some(Dialog::Pla { .. }) => state.pla.close(&mut m.editor),
            Some(Dialog::Analysis(_) | Dialog::Generator) => {
                state.analysis.cancel();
                state.analysis_snapshot = None;
                state.computation = None;
                state.generator.cancel_computation();
                state.generator.open = false;
            }
            Some(Dialog::Settings) => state.settings.search(""),
            _ => {}
        });
        self.restore_focus(w, cx)
    }
    fn restore_focus(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.update_block(cx);
        if self.busy() {
            w.focus(&self.focus, cx)
        } else {
            self.focus_canvas(w, cx)
        }
        cx.notify()
    }
    pub(crate) fn finish_panel_field(
        &mut self,
        input: Input,
        value: String,
        cx: &mut Context<Self>,
    ) {
        match input {
            Input::Number(i) => self.set_number(i, &value, cx),

            _ => self
                .model
                .update(cx, |m, _| self.panels.typing(m, input, &value)),
        }
    }
    pub(crate) fn panel_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some((_, draft)) = &self.edit
            && (draft.composing() || e.prefer_character_input)
        {
            return false;
        }
        let k = crate::input::control_key(&e.keystroke.key);
        let cmd =
            crate::input::modifiers(e.keystroke.modifiers, cx.platform_info().is_mac()).command;
        if e.is_held && matches!(k, "escape" | "enter" | "space") {
            return true;
        }
        if self.host_key(k, e.keystroke.modifiers.shift, w, cx) {
            return true;
        }
        if self.picker_key(k, cmd, e.keystroke.modifiers.alt, w, cx) {
            return true;
        }
        let back = e.keystroke.modifiers.shift || k == "iso_left_tab";
        if self.panels.host.is_none() {
            let page = self.panels.page;
            match page {
                Some(Dialog::Generator | Dialog::Analysis(_))
                    if self.generation_key(k, cmd, w, cx) =>
                {
                    return true;
                }
                Some(Dialog::Memory { .. }) if self.memory_key(k, back, w, cx) => return true,
                Some(Dialog::Pla { .. }) if k != "escape" => {
                    self.pla_key(k, cmd, back, w, cx);
                    return true;
                }
                _ => {}
            }
        }
        if self.panels.host.is_none() && self.panels.page == Some(Dialog::Settings) {
            if self.capture_binding(e, cx) {
                return true;
            }
            if self.edit.is_none() && self.focus.is_focused(w) && matches!(k, "up" | "down") {
                let all = slew_editor::settings::registry::Category::ALL;
                let idx = self.panels.settings.category as usize;
                self.select_settings_category(
                    all[(idx + if k == "up" { all.len() - 1 } else { 1 }) % all.len()],
                    cx,
                );
                return true;
            }
            if cmd && k.eq_ignore_ascii_case("f") && !e.prefer_character_input {
                self.finish_text(Edit::Commit, w, cx);
                if self.edit.is_some() {
                    return true;
                }
                self.start_text(
                    Field::Panel(Input::Query),
                    self.panels.settings.query.clone(),
                    256,
                    false,
                    w,
                    cx,
                );
                return true;
            }
        }
        if k == "tab" || k == "iso_left_tab" {
            if self.edit.as_ref().is_some_and(|(_, d)| d.invalid()) {
                return true;
            }
            let backwards = e.keystroke.modifiers.shift || k == "iso_left_tab";
            if self.edit.is_none() && !self.focus.is_focused(w) {
                if backwards {
                    w.focus_prev(cx)
                } else {
                    w.focus_next(cx)
                }
                self.focus_setting(w, cx);
                return true;
            }
            let current = self.edit.as_ref().map(|(f, _)| f.clone());
            self.finish_text(Edit::Commit, w, cx);
            let fields = self.panels.fields.borrow();
            if !fields.is_empty() {
                let n = fields.len();
                let index = fields
                    .iter()
                    .position(|(key, ..)| Some(Field::Panel(*key)) == current);
                if self.panels.page == Some(Dialog::Settings)
                    && self.panels.host.is_none()
                    && index.is_some_and(|i| if backwards { i == 0 } else { i + 1 == n })
                {
                    drop(fields);
                    if backwards {
                        w.focus_prev(cx)
                    } else {
                        w.focus_next(cx)
                    }
                    self.focus_setting(w, cx);
                    return true;
                }
                let next = if backwards {
                    (index.unwrap_or_default() + n - 1) % n
                } else {
                    index.map_or(0, |i| (i + 1) % n)
                };
                let (key, value, limit) = fields[next].clone();
                self.panels.settings.reveal_input(key);
                drop(fields);
                self.start_text(
                    Field::Panel(key),
                    value,
                    limit,
                    key == Input::Expression,
                    w,
                    cx,
                );
            }
            return true;
        }
        if k == "escape" {
            if let Some((Field::Panel(field), _)) = &self.edit
                && *field != Input::Query
                && self.panels.host.is_none()
            {
                if self.panels.rename
                    && let Input::Variable(input) = *field
                {
                    self.edit = None;
                    generation::variable(&mut self.panels.generator, input)
                        .name
                        .clear();
                    cx.notify();
                    self.panels.rename = false;
                }
                self.finish_text(Edit::Cancel, w, cx);
                return true;
            }
            self.edit = None;
            if let Some(host) = &self.panels.host {
                if let Some(r) = host.escape() {
                    self.respond(r, w, cx)
                }
            } else if self.panels.page == Some(Dialog::Settings) && self.panels.settings.escape() {
                // Clearing a search or inline picker may remove the focused control.
                w.focus(&self.focus, cx);
                cx.notify()
            } else {
                self.request_close(w, cx)
            }
            return true;
        }
        self.edit.is_none()
            && (self.focus.is_focused(w)
                || !matches!(k, "space" | "left" | "right" | "up" | "down" | "enter"))
    }
    pub(crate) fn panel_event(&mut self, event: Event, w: &mut Window, cx: &mut Context<Self>) {
        self.finish_text(Edit::Commit, w, cx);
        match event {
            Event::Close => self.request_close(w, cx),
            Event::Shift(i, right) => self.panels.grid.shift(i, right),
            Event::Preview(op) => self.preview_action(op, w, cx),
            Event::NextError => self.next_error(w, cx),
            Event::JumpIssues => self.panels.page_scroll.scroll_to_top_of_item(1),
            Event::Respond(r) => self.respond(r, w, cx),
            Event::Picker(op) => self.picker_action(op, w, cx),
            Event::Generation(op) => {
                use generation::Op;
                let s = &mut self.panels;
                if s.rename && matches!(op, Op::Variable(_)) {
                    return;
                }
                if let Op::Cell(c, r) | Op::Set(c, r, _) = op {
                    s.grid.select(r, c + s.generator.analysis.inputs().len())
                }
                if matches!(op, Op::Tab(_) | Op::Remove | Op::Mode(_)) {
                    s.grid = Default::default();
                    s.rename = false
                }
                generation::apply(&mut s.generator, op);
                if matches!(op, Op::Rename) && s.generator.error.is_none() {
                    s.rename = false
                }
                self.run_generation(w, cx)
            }
            Event::Pla(op) => self.pla_action(op, w, cx),
            Event::Memory(op) => self.memory_action(op, cx),
            Event::Settings(op) => self.setting(op, w, cx),
            Event::File(f) => {
                if matches!(self.panels.page, Some(Dialog::ProjectOptions))
                    || matches!(f, FileAction::OpenRecent(_))
                {
                    self.close_page(w, cx)
                }
                self.model.update(cx, |m, _| m.file_actions.push(f))
            }
            Event::Project(id, main) => {
                self.model.update(cx, |m, cx| {
                    if main {
                        m.editor.set_main_circuit(id)
                    } else {
                        m.editor.switch_circuit(id)
                    }
                    m.editor.sync_after_frame();
                    cx.notify()
                });
                if !main {
                    self.close_page(w, cx)
                }
            }
        }
        cx.notify()
    }
}
impl Ui<'_> {
    pub(crate) fn panel(&self) -> Option<Div> {
        self.ws.panels.fields.borrow_mut().clear();
        self.ws.panels.ring.stops.borrow_mut().clear();
        if let Some(host) = &self.ws.panels.host {
            return Some(self.host_view(host));
        }
        Some(match self.ws.panels.page? {
            Dialog::Generator | Dialog::Analysis(_) => self.generation_view(),
            Dialog::Memory { .. } => self.memory_view(),
            Dialog::Pla { .. } => self.pla_view(),
            Dialog::ProjectOptions => self.project_options(),
            Dialog::Settings => self.settings_view(),
        })
    }
    fn line(&self) -> Div {
        row().flex_wrap().gap(self.skin.gap()).flex_shrink_0()
    }
    fn stack(&self) -> Div {
        column().gap(self.skin.gap()).flex_shrink_0()
    }
    fn note(&self, t: impl Into<String>) -> Div {
        let t = t.into();
        div()
            .debug_selector(|| t.clone())
            .text_color(color(self.skin.p.muted))
            .child(t)
    }
    fn warning(&self, t: impl Into<String>) -> Div {
        let t = t.into();
        div()
            .debug_selector(|| t.clone())
            .text_color(color(self.skin.p.danger))
            .child(t)
    }
    fn section(&self, t: impl Into<String>) -> Div {
        self.stack()
            .bg(color(self.skin.p.sunken))
            .p(self.skin.gap())
            .rounded(self.skin.medium())
            .child(label(t).font_weight(gpui::FontWeight::SEMIBOLD))
    }
    fn field(&self, key: Input, value: impl Into<String>, limit: usize) -> Div {
        if self.ws.panels.host.is_none()
            && self.ws.panels.generator.building
            && matches!(key, Input::Name | Input::Variable(_) | Input::Expression)
        {
            return label(value);
        }
        let placeholder = match key {
            Input::Query => "Search settings",
            Input::Location(_) => "Actual plugin location",
            _ => "",
        };
        let value = value.into();
        if self.ws.panels.host.is_some() {
            self.ws
                .panels
                .ring
                .stops
                .borrow_mut()
                .push(host_controls::Stop::Field(key))
        }
        self.ws
            .panels
            .fields
            .borrow_mut()
            .push((key, value.clone(), limit));
        self.text_field(
            Field::Panel(key),
            value,
            limit,
            key == Input::Expression,
            tr(placeholder),
        )
    }
    fn btn(&self, key: &str, enabled: bool, e: Event) -> ControlDiv {
        self.button(tr(key), Button::Secondary, enabled, Action::Panel(e))
    }
    fn primary(&self, key: &str, enabled: bool, e: Event) -> ControlDiv {
        self.button(tr(key), Button::Primary, enabled, Action::Panel(e))
    }
    fn panel_width(&self) -> f32 {
        (self.width * 0.94).min(940.)
    }
    fn panel_height(&self) -> f32 {
        (self.height * 0.92).min(740.)
    }
    fn frame(&self, title: &str, body: Div, footer: Div) -> Div {
        let s = self.skin;
        let owner = self.owner.clone();
        let host = self.ws.panels.host.as_ref();
        let settings = host.is_none() && self.ws.panels.page == Some(Dialog::Settings);
        let width = if host.is_some_and(|h| {
            h.picker().is_none()
                && !matches!(h, HostDialog::ExportPreview(_) | HostDialog::Plugins(_))
        }) {
            self.panel_width().min(480.)
        } else {
            self.panel_width()
        };
        row()
            .absolute()
            .inset_0()
            .justify_center()
            .occlude()
            .bg(color(s.p.scrim))
            .child(div().absolute().inset_0().on_mouse_down(
                gpui::MouseButton::Left,
                move |_, w, cx| {
                    let _ = owner.update(cx, |v, cx| {
                        if let Some(h) = v.host_dialog() {
                            if let Some(response) = h.escape() {
                                v.respond(response, w, cx)
                            }
                        } else {
                            v.request_close(w, cx)
                        }
                    });
                    cx.stop_propagation();
                },
            ))
            .child(
                column()
                    .occlude()
                    .debug_selector(|| "dialog".into())
                    .w(s.px(width))
                    .max_h(s.px(self.panel_height()))
                    .when(settings, |v| v.h(s.px(self.panel_height())))
                    .p(s.px(16.))
                    .gap(s.px(12.))
                    .rounded(s.dialog_radius())
                    .shadow_lg()
                    .bg(color(s.p.elevated))
                    .border_1()
                    .border_color(color(s.p.hairline))
                    .child(
                        label(title)
                            .flex_shrink_0()
                            .text_size(s.px(16.))
                            .font_weight(gpui::FontWeight::BOLD),
                    )
                    .child(body.min_h_0().id("page-body").when(!settings, |b| {
                        b.track_scroll(&self.ws.panels.page_scroll)
                            .overflow_y_scroll()
                    }))
                    .child(footer.justify_end().flex_shrink_0()),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slew_core::{Component, PlaInput, Point};
    use slew_editor::{Editor, SimulationAction, memory::Edit as Write};
    fn fixture(kind: Kind) -> (Editor, Id) {
        let mut e: Editor = Default::default();
        let mut c = Component::new(kind, Point::ZERO);
        c.memory.address_bits = 8;
        c.bits = 6;
        let id = e.session.circuit.add_component(c);
        e.sync_project();
        (e, id)
    }
    #[test]
    fn memory_draft_paging_and_ram_writes_stay_out_of_history() {
        for kind in [Kind::Rom, Kind::Ram] {
            let (mut e, id) = fixture(kind);
            let before = e.session.project.clone();
            e.memory_target = Some((false, id));
            let mut m = crate::CanvasModel::default();
            let mut s = State::default();
            let (c, data) = m.memory.prepare(&mut e).unwrap();
            let capacity = c.memory_capacity();
            m.memory.set_page(2, capacity);
            assert_eq!(m.memory.addresses(capacity), 64..96);
            m.memory.select_address(126, &data);
            assert_eq!(m.memory.page(), 3);
            s.typing(&mut m, Input::Word, "40");
            assert!(!m.memory.apply(&mut e, Write::Word));
            s.typing(&mut m, Input::Word, "2F");
            m.memory.last = 130;
            assert!(m.memory.apply(&mut e, Write::Range));
            if kind == Kind::Ram {
                assert_eq!(
                    e.simulation.actions,
                    [SimulationAction::FillMemory {
                        id,
                        start: 126,
                        end: 131,
                        value: 47
                    }]
                );
                assert!(!e.can_undo())
            } else {
                let target = e.memory_import_target().unwrap();
                assert_eq!(target.component().memory.contents.get(130), 47);
                assert!(e.simulation.actions.is_empty());
                e.undo();
            }
            assert_eq!(e.session.project, before);
        }
    }
    #[test]
    fn pla_plane_edits_are_one_transaction_and_cancel_drops_the_draft() {
        let (mut e, id) = fixture(Kind::PlaRom);
        let mut s = State::default();
        let before = e.session.project.clone();
        e.pla_target = Some((false, id));
        let p = &mut s.pla;
        p.prepare(&mut e).unwrap();
        p.cycle_input(0, 0);
        p.toggle_output(0, 0);
        p.close(&mut e);
        assert_eq!(e.session.project, before);
        e.pla_target = Some((false, id));
        p.prepare(&mut e).unwrap();
        p.clear();
        p.cycle_input(0, 0);
        p.cycle_input(0, 0);
        p.toggle_output(0, 0);
        assert!(p.apply(&mut e));
        let pla = &e.session.circuit.component(id).unwrap().pla;
        assert_eq!(pla.input(0, 0), PlaInput::Inverted);
        assert!(pla.output(0, 0));
        e.undo();
        assert_eq!(e.session.project, before)
    }
    #[test]
    fn document_replacement_rejects_late_analysis_with_reused_ids() {
        let (e, _) = fixture(Kind::Rom);
        let p = &e.session.project;
        let mut s = State::default();
        for _ in 0..2 {
            assert!(
                !s.analysis
                    .request(p, p.main, false, &s.expressions, &mut s.generator)
            );
            s.analysis_snapshot = Some(generation::AnalysisSnapshot::new(p));
            let request = s.take_analysis().unwrap();
            let serial = request.serial;
            assert_eq!(request.project.as_ref(), p);
            assert!(!request.cancelled());
            assert!(s.analysis.analysis_pending(serial));
            s.reset();
            assert!(request.cancelled());
            assert!(!s.analysis.analysis_pending(serial))
        }
    }
}
