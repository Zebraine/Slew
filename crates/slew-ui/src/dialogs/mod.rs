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
pub use slew_app::dialogs::{AnalysisRequest, Event, Input};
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
use slew_core::Kind;
use slew_editor::{generation::Generator, i18n::tr, tf};

#[derive(Default)]
pub(crate) struct State {
    core: slew_app::dialogs::DialogState,
    rows: Vec<gpui::FocusHandle>,
    scrolls: [gpui::ScrollHandle; 10],
    nav: gpui::ScrollHandle,
    grid_list: gpui::UniformListScrollHandle,
    // Rebuilt from visible controls, in the same order used for keyboard traversal.
    fields: std::cell::RefCell<Vec<(Input, String, usize)>>,
    picker_list: gpui::UniformListScrollHandle,
    preview: Option<Box<crate::view::LiveCanvas>>,
    page_scroll: gpui::ScrollHandle,
    crumbs: gpui::ScrollHandle,
}
impl std::ops::Deref for State {
    type Target = slew_app::dialogs::DialogState;
    fn deref(&self) -> &Self::Target {
        &self.core
    }
}
impl std::ops::DerefMut for State {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.core
    }
}
impl State {
    pub fn reset(&mut self) {
        self.core.reset();
        *self = Self {
            core: std::mem::take(&mut self.core),
            ..Default::default()
        };
    }
    fn reveal_grid(&self) {
        if let Some(row) = self.grid.reveal.take() {
            self.grid_list
                .scroll_to_item(row, gpui::ScrollStrategy::Center)
        }
    }
    fn settings_scroll(&self) -> &gpui::ScrollHandle {
        &self.scrolls[self.settings.scroll_index()]
    }
    pub(crate) fn clear_preview(&mut self, w: &mut Window) {
        if let Some(preview) = self.preview.take() {
            preview.sink.clear_project_caches(w);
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
        if d == Dialog::Settings && state.rows.is_empty() {
            state.rows = slew_editor::settings::registry::REGISTRY
                .iter()
                .map(|_| cx.focus_handle())
                .collect();
        }
        if !self
            .model
            .update(cx, |m, _| state.open_page(m, d, self.document.partial))
        {
            return;
        }
        state.grid_list = Default::default();
        state.page_scroll = gpui::ScrollHandle::new();
        self.begin_panel(d);
        self.update_block(cx);
        w.focus(&self.focus, cx);
        self.run_generation(w, cx);
        cx.notify()
    }
    fn request_close(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.panels.request_close() {
            self.close_page(w, cx)
        } else {
            cx.notify()
        }
    }
    fn close_page(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.edit = None;
        self.model.update(cx, |m, _| self.panels.close_page(m));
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
                self.select_settings_category(self.panels.settings.adjacent(k == "up"), cx);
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
                if self.panels.cancel_rename(*field) {
                    self.edit = None;
                    cx.notify()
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
                if self.panels.generation_action(op) {
                    self.panels.grid_list = Default::default()
                }
                self.panels.reveal_grid();
                self.run_generation(w, cx)
            }
            Event::Pla(op) => self.pla_action(op, w, cx),
            Event::Memory(op) => self.memory_action(op, cx),
            Event::Settings(op) => self.setting(op, w, cx),
            Event::File(f) => {
                if self.model.update(cx, |m, _| self.panels.request_file(m, f)) {
                    self.close_page(w, cx)
                }
            }
            Event::Project(id, main) => {
                self.model.update(cx, |m, cx| {
                    slew_app::dialogs::project_options::select(m, id, main);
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
