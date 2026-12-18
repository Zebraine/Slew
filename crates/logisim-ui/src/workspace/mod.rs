//! Native shell for the shared editor. The host observes GpuiWorkspace,
//! drains requests, and publishes versioned snapshots through CanvasModel.
mod catalogue;
mod interaction;
mod menus;
mod sidebar;
mod toolbar;
use crate::{
    AppearanceCanvasView, CanvasModel, CircuitCanvasView, GpuiCanvasSink,
    dialogs::{self, HostDialog, State},
    export,
    inspector::{Control, Form, Number, Row, Value},
    widgets::*,
};
use gpui::{
    App, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, MouseButton,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, WeakEntity, Window, div, prelude::*, px,
};
use interaction::Modal;
use logisim_core::{Id, Kind, Project};
use logisim_editor::{
    Camera, DefaultZoom, Density, DocumentView, FileAction, Settings, SimulationAction, TickHz,
    appearance::{self, Target},
    drawing::Viewport,
    editor::{self, Tool},
    i18n::{self, tr},
    project::{CircuitCommand, NameDialog},
    shortcuts::Command,
    simulation::frequency,
    tf,
    workspace::shortcuts::Commands,
};
use logisim_plugin_api::presentation::Library;
pub use logisim_preferences::host::{LayoutTab, WorkspaceLayout};
use menus::Popup;
pub(crate) use menus::{Item, Trigger};
use std::{cell::Cell, collections::BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialog {
    Settings,
    Generator,
    ProjectOptions,
    Analysis(Id),
    Memory { placing: bool, id: Id },
    Pla { placing: bool, id: Id },
}
#[derive(Default)]
pub struct Requests {
    pub cancel_load: bool,
    pub files: Vec<FileAction>,
    pub simulation: Vec<SimulationAction>,
    /// Notifications of opened editor pages. The view handles their input.
    pub dialogs: Vec<Dialog>,
    pub analysis: Option<dialogs::AnalysisRequest>,
    pub responses: Vec<(HostDialog, dialogs::Response)>,
    pub preferences: Vec<dialogs::PreferenceRequest>,
}
#[derive(Clone, PartialEq)]
pub(crate) enum Field {
    Panel(dialogs::Input),
    Search(LayoutTab),
    Rename(Id),
    Property(usize),
    Number(usize, Number),
    Color(usize, usize),
    Argument(Id, String),
    Input(Id, u8),
    ColorHex(usize),
    Channel(usize),
    Ports,
    Name,
    Rate,
    Zoom,
}
#[derive(Clone, Copy)]
pub(crate) enum Drag {
    Panel {
        horizontal: bool,
        at: Point<Pixels>,
        initial: WorkspaceLayout,
    },
    Slider(Slider, Number, gpui::Bounds<Pixels>),
    Button,
}
#[derive(Clone, Copy)]
pub(crate) enum Slider {
    Property(usize),
    Channel(usize),
    ThemeColor(logisim_editor::theme::ColorSlot, usize),
}
#[derive(Clone, Copy)]
pub(crate) enum Zoom {
    Fit,
    Reset,
    Factor(f32),
    Set(f32),
}
#[derive(Clone)]
pub(crate) enum Action {
    CancelLoad,
    Panel(dialogs::Event),
    Command(Command),
    File(FileAction),
    Dialog(Dialog),
    Sim(SimulationAction),
    Popup(Vec<Item>),
    Menu(Trigger, Vec<Item>),
    MenuRow(usize, usize),
    Close,
    Accept,
    About,
    Minimize,
    Maximize,
    Rate(TickHz),
    CustomRate,
    Zoom(Zoom),
    Grid,
    Project(Id, CircuitCommand),
    Main(Id),
    Open(Id, bool),
    Instance(Id),
    Ancestor(usize),
    Mode(bool),
    Delete,
    Tool(Tool),
    Plugin(usize, usize),
    Invoke(Id, String),
    Artwork(appearance::Command),
    Draw(appearance::Tool),
    Target(Target),
    Vertex(Id, usize),
    Revert,
    Generate,
    Snap,
    Property(usize, Value),
    PickColor(usize, Vec<u8>),
    Issue(BTreeSet<Id>),
    Tab(LayoutTab),
    Clear,
    Section(usize),
    Issues,
    Group(String),
}
pub struct GpuiWorkspace {
    pub model: Entity<CanvasModel>,
    pub circuit: Entity<CircuitCanvasView>,
    sidebar_view: Entity<Chrome>,
    header_view: Entity<Chrome>,
    last_rates: Cell<Option<Rates>>,
    pub(crate) visible_draft: Cell<bool>,
    has_trigger: Cell<bool>,
    pub appearance: Entity<AppearanceCanvasView>,
    pub document: DocumentView,
    pub(crate) layout: WorkspaceLayout,
    pub(crate) focus: FocusHandle,
    cancel: FocusHandle,
    pub(crate) edit: Option<(Field, Draft)>,
    pub(crate) drag: Option<Drag>,
    pub(crate) preview: Option<(usize, i64)>,
    inspector_scroll: gpui::ScrollHandle,
    inspector_target: String,
    collapsed: BTreeSet<usize>,
    ports: String,
    reveal: Cell<bool>,
    reveal_issues: Cell<bool>,
    chrome: std::rc::Rc<GpuiCanvasSink>,
    fonts: crate::text::Fonts,
    context: editor::Context,
    popup: Option<Popup>,
    anchors: menus::Anchors,
    modal: Option<Modal>,
    dialogs: Vec<Dialog>,
    pub(crate) panels: State,
    pub(crate) host_generation: bool,
    host_busy: bool,
    loading: bool,
    cancel_load: bool,
    suspended: bool,
    navigation: catalogue::Navigation,
    catalogue_drag: Option<catalogue::Placement>,
}
impl GpuiWorkspace {
    pub fn new(model: Entity<CanvasModel>, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let fonts = crate::text::Fonts::default();
        let circuit =
            cx.new(|cx| CircuitCanvasView::with_fonts(model.clone(), w, cx, fonts.clone()));
        let appearance =
            cx.new(|cx| AppearanceCanvasView::with_fonts(model.clone(), w, cx, fonts.clone()));
        cx.subscribe_in(
            &circuit,
            w,
            |v, _, hit: &crate::view::SecondaryClick, w, cx| v.context_menu(hit.0, w, cx),
        )
        .detach();
        cx.subscribe_in(
            &appearance,
            w,
            |v, _, hit: &crate::view::SecondaryClick, w, cx| v.context_menu(hit.0, w, cx),
        )
        .detach();
        let focus = cx.focus_handle();
        let context = model.read(cx).editor.session.context.clone();
        model.update(cx, |m, cx| {
            m.display_interval = w.refresh_interval(cx);
            m.presentation_origin = Some(std::time::Instant::now());
        });
        cx.observe_window_display(w, |v, w, cx| {
            v.model
                .update(cx, |m, cx| m.display_interval = w.refresh_interval(cx));
        })
        .detach();
        let layout = model.read(cx).layout;
        cx.observe_in(&model, w, |v, _, w, cx| v.synchronize(w, cx))
            .detach();
        cx.on_blur(&focus, w, |v, _, _| {
            if let Some((_, d)) = &mut v.edit {
                d.wake()
            }
        })
        .detach();
        cx.observe_window_activation(w, |v, w, cx| {
            if let Some((_, d)) = &mut v.edit {
                d.wake();
                cx.notify()
            }
            if !w.is_window_active() {
                v.panels.stop_capture();
                v.end_drag(cx);
                v.finish_text(Edit::Commit, w, cx);
                v.dismiss_popup(w, cx);
                cx.notify()
            }
        })
        .detach();
        let owner = cx.entity();
        let sidebar_view = cx.new(|cx| {
            cx.observe(&owner, |_, _, cx| cx.notify()).detach();
            cx.observe(&circuit, |_, _, cx| cx.notify()).detach();
            Chrome {
                owner: owner.downgrade(),
                hovered: false,
                content: |ui| ui.sidebar(),
            }
        });
        let header_view = cx.new(|cx| {
            cx.observe(&owner, |_, _, cx| cx.notify()).detach();
            Chrome {
                owner: owner.downgrade(),
                hovered: false,
                content: |ui| {
                    column()
                        .w_full()
                        .flex_shrink_0()
                        .child(ui.menu_bar())
                        .child(ui.toolbar())
                },
            }
        });
        let view = Self {
            sidebar_view,
            header_view,
            last_rates: Cell::new(None),
            visible_draft: Cell::new(false),
            has_trigger: Cell::new(false),
            preview: None,
            inspector_scroll: gpui::ScrollHandle::new(),
            inspector_target: sidebar::target_id(model.read(cx)),
            collapsed: Default::default(),
            ports: String::new(),
            reveal: Cell::new(false),
            reveal_issues: Cell::new(false),
            chrome: std::rc::Rc::new(GpuiCanvasSink::with_fonts(w.scale_factor(), fonts.clone())),
            fonts,
            model: model.clone(),
            circuit,
            appearance,
            document: Default::default(),
            layout,
            focus,
            cancel: cx.focus_handle(),
            edit: None,
            drag: None,
            context,
            popup: None,
            anchors: Default::default(),
            modal: None,
            dialogs: vec![],
            panels: State::default(),
            host_generation: false,
            host_busy: false,
            loading: false,
            cancel_load: false,
            suspended: false,
            navigation: Default::default(),
            catalogue_drag: None,
        };
        view.focus_canvas(w, cx);
        view
    }
    pub(crate) fn preview_sink(&self, w: &Window) -> GpuiCanvasSink {
        GpuiCanvasSink::with_fonts(w.scale_factor(), self.fonts.clone())
    }
    pub fn painted_frames(&self, cx: &App) -> u64 {
        self.circuit.read(cx).painted_frames() + self.appearance.read(cx).painted_frames()
    }
    pub fn layout(&self) -> WorkspaceLayout {
        self.layout
    }
    pub fn set_layout(&mut self, layout: WorkspaceLayout, cx: &mut Context<Self>) {
        let layout = sidebar::bounded(layout);
        if self.layout != layout {
            self.layout = layout;
            cx.notify()
        }
    }
    pub fn settings(&self, cx: &App) -> Settings {
        self.model.read(cx).settings
    }
    pub fn set_document(&mut self, document: DocumentView, cx: &mut Context<Self>) {
        let old = &self.document;
        if old.title == document.title
            && old.path == document.path
            && old.untitled == document.untitled
            && old.circuit_name == document.circuit_name
            && old.dirty == document.dirty
            && old.partial == document.partial
        {
            return;
        }
        self.document = document;
        cx.notify();
    }

    /// Begin a fresh document lifetime even when IDs and the main circuit
    /// match. The previous producer and all UI state targeting old IDs expire.
    pub fn replace_project(
        &mut self,
        project: Project,
        document: DocumentView,
        libraries: Vec<Library>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> crate::SnapshotSender {
        let sender = self.model.update(cx, |m, cx| {
            m.replace_project(project);
            m.libraries = libraries;
            m.snapshots(cx)
        });
        self.document = document;
        self.document_replaced(w, cx);
        sender
    }
    /// Reset view-local state after a host transaction installed a document
    /// into the shared model, even when all component IDs were reused.
    pub fn document_replaced(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.circuit.update(cx, |v, _| v.clear_project_caches(w));
        self.appearance.update(cx, |v, _| v.clear_project_caches(w));
        self.chrome.clear_project_caches(w);
        self.navigation.clear_project_caches(w);
        self.panels.clear_preview(w);
        self.edit = None;
        self.drag = None;
        self.preview = None;
        self.ports.clear();
        self.collapsed.clear();
        self.modal = None;
        self.popup = None;
        self.dialogs.clear();
        self.panels.reset();
        self.catalogue_drag = None;
        self.model.update(cx, |m, cx| {
            m.set_blocked(self.host_busy);
            self.context = m.editor.session.context.clone();
            cx.notify()
        });
        self.zoom(
            if self.settings(cx).default_zoom == DefaultZoom::Fit {
                Zoom::Fit
            } else {
                Zoom::Reset
            },
            cx,
        );
        self.focus_canvas(w, cx);
    }

    /// Use at host boundaries such as a native close request. This resolves
    /// the in-progress field and cancels uncommitted canvas gestures.
    pub fn finish_edit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_popup(w, cx);
        self.finish_text(Edit::Commit, w, cx);
        self.end_drag(cx);
        self.model.update(cx, |m, cx| {
            m.commands().finish_edit();
            cx.notify()
        });
    }
    pub fn set_settings(&mut self, s: Settings, cx: &mut Context<Self>) {
        if self.settings(cx) == s {
            return;
        }
        // Refresh both cached chrome entities even when the live rates are unchanged.
        self.last_rates.set(None);
        cx.notify();
        self.model.update(cx, |m, cx| {
            if !s.truth_table {
                self.panels.generator.hide_truth_table()
            }
            m.apply_settings(s);
            cx.notify()
        })
    }
    pub fn take_requests(&mut self, cx: &mut Context<Self>) -> Requests {
        self.model.update(cx, |m, _| Requests {
            cancel_load: std::mem::take(&mut self.cancel_load),
            files: std::mem::take(&mut m.file_actions),
            simulation: std::mem::take(&mut m.editor.simulation.actions),
            dialogs: std::mem::take(&mut self.dialogs),
            analysis: self.panels.take_analysis(),
            responses: std::mem::take(&mut self.panels.responses),
            preferences: std::mem::take(&mut self.panels.preferences),
        })
    }
    /// Keep the current canvas (and its live simulation) visible, but do
    /// not begin a new edit while approved navigation is being prepared.
    pub fn set_loading(&mut self, loading: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.loading == loading {
            return;
        }
        self.loading = loading;
        self.dismiss_popup(w, cx);
        self.update_block(cx);
        if loading {
            w.focus(&self.focus, cx);
        } else if !self.busy() {
            self.focus_canvas(w, cx);
        }
        cx.notify();
    }
    pub fn set_host_state(&mut self, busy: bool, suspend_simulation: bool, cx: &mut Context<Self>) {
        if self.host_busy == busy && self.suspended == suspend_simulation {
            return;
        }
        if busy {
            self.popup = None;
            self.end_drag(cx)
        }
        self.host_busy = busy;
        self.suspended = suspend_simulation;
        self.update_block(cx);
        cx.notify()
    }
    pub(crate) fn host_blocked(&self) -> bool {
        self.host_busy && self.panels.host.is_none()
    }
    pub fn busy(&self) -> bool {
        self.loading || self.host_busy || self.modal.is_some() || self.panels.open()
    }
    pub fn suspends_simulation(&self) -> bool {
        self.suspended
            || self
                .panels
                .host
                .as_ref()
                .is_some_and(HostDialog::suspends_simulation)
    }
    pub fn viewport(&self, cx: &App) -> Viewport {
        if self.context.appearance_mode {
            self.appearance.read(cx).viewport()
        } else {
            self.circuit.read(cx).viewport()
        }
    }
    /// Capture the current logical viewport independently of the window caches.
    pub fn canvas_png(&self, scale: f32, cx: &App) -> Result<Vec<u8>, String> {
        self.canvas_pixmap(scale, cx)?
            .encode_png()
            .map_err(|e| e.to_string())
    }
    pub fn canvas_pixmap(&self, scale: f32, cx: &App) -> Result<tiny_skia::Pixmap, String> {
        self.render_frame(self.viewport(cx), self.settings(cx).show_grid, scale, cx)
    }

    pub(crate) fn render_frame(
        &self,
        viewport: Viewport,
        grid: bool,
        scale: f32,
        cx: &App,
    ) -> Result<tiny_skia::Pixmap, String> {
        if !scale.is_finite() || scale <= 0. {
            return Err("Invalid scale".into());
        }
        let sink = GpuiCanvasSink::new(scale);
        self.draw_frame(&sink, viewport, grid, cx);
        export::render(&sink, viewport.rect, &sink.take())
    }

    /// Record the same scene for live preview and CPU export without tool overlays.
    pub(crate) fn draw_frame(
        &self,
        sink: &GpuiCanvasSink,
        viewport: Viewport,
        grid: bool,
        cx: &App,
    ) {
        let m = self.model.read(cx);
        let mut settings = m.display_settings();
        settings.show_grid = grid;
        i18n::with_language(settings.language, || {
            if self.context.appearance_mode {
                sink.appearance(
                    &m.editor,
                    &m.appearance,
                    &settings,
                    &logisim_editor::input::CanvasInput {
                        camera: viewport.camera,
                        rect: viewport.rect,
                        blocked: true,
                        ..Default::default()
                    },
                );
            } else {
                sink.circuit(&m.editor, &settings, viewport, None);
            }
        })
    }
    pub(crate) fn update_block(&self, cx: &mut Context<Self>) {
        let blocked = self.busy();
        self.model.update(cx, |m, cx| {
            m.set_blocked(blocked);
            cx.notify()
        })
    }
    pub(crate) fn focus_canvas(&self, w: &mut Window, cx: &mut Context<Self>) {
        let handle = if self.context.appearance_mode {
            self.appearance.focus_handle(cx)
        } else {
            self.circuit.focus_handle(cx)
        };
        w.focus(&handle, cx)
    }
    pub(crate) fn zoom(&self, z: Zoom, cx: &mut Context<Self>) {
        let v = self.viewport(cx);
        let mut camera = v.camera;
        match z {
            Zoom::Reset => camera = Camera::default(),
            Zoom::Factor(n) => camera.set_zoom(camera.zoom * n, v.rect.size()),
            Zoom::Set(n) => camera.set_zoom(n, v.rect.size()),
            Zoom::Fit => {}
        }
        if self.context.appearance_mode {
            self.appearance.update(cx, |a, cx| {
                if matches!(z, Zoom::Fit) {
                    a.fit(cx)
                } else {
                    a.set_camera(camera, cx)
                }
            })
        } else {
            self.circuit.update(cx, |a, cx| {
                if matches!(z, Zoom::Fit) {
                    a.fit(cx)
                } else {
                    a.set_camera(camera, cx)
                }
            })
        }
    }
    pub(crate) fn begin_panel(&mut self, dialog: Dialog) {
        self.popup = None;
        self.dialogs.push(dialog);
        self.panels.page = Some(dialog)
    }
    fn synchronize(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let mut requested = None;
        let (context, field, name, error) = self.model.update(cx, |m, cx| {
            if let Some(id) = m.editor.open_instance.take() {
                m.editor.enter_instance(id);
                cx.notify()
            }
            if let Some(id) = m.editor.analyze_circuit.take() {
                requested = Some(Dialog::Analysis(id))
            }
            if !self.busy()
                && let Some((placing, id)) = m.editor.memory_target
            {
                requested = Some(Dialog::Memory { placing, id })
            }
            if !self.busy()
                && let Some((placing, id)) = m.editor.pla_target
            {
                requested = Some(Dialog::Pla { placing, id })
            }
            let context = m.editor.session.context.clone();
            if self.context != context {
                m.editor.simulation.release_momentary();
                m.editor.simulation.release_keyboard();
                m.appearance.reset_context()
            }
            let text = std::mem::take(&mut m.editor.focus_text)
                | std::mem::take(&mut m.appearance.focus_text);
            let input = std::mem::take(&mut m.editor.simulation.focus_value);
            let field = if text || input {
                Form::build(m).rows.into_iter().find_map(|r| match r {
                    Row::Field(i, _, Control::Text(s, n, multi)) if text => {
                        Some((Field::Property(i), s, n, multi))
                    }
                    Row::Input(id, bits, s) if input => {
                        Some((Field::Input(id, bits), s, 10, false))
                    }
                    _ => None,
                })
            } else {
                None
            };
            (
                context,
                field,
                m.name_dialog.take(),
                m.editor.project_error.take(),
            )
        });
        let target = sidebar::target_id(self.model.read(cx));
        if target != self.inspector_target || context != self.context {
            self.inspector_target = target;
            self.inspector_scroll.set_offset(Default::default());
            self.collapsed.clear();
            if self.edit.as_ref().is_some_and(|(key, _)| key.grid()) {
                self.edit = None;
            }
            if matches!(self.drag, Some(Drag::Slider(..))) {
                self.drag = None;
                self.preview = None
            }
            if matches!(self.modal, Some(Modal::Color(..) | Modal::Package(_))) {
                self.close(w, cx)
            }
        }
        if context != self.context {
            self.circuit.update(cx, |v, _| v.clear_circuit_caches(w));
            self.appearance.update(cx, |v, _| v.clear_circuit_caches(w));
            self.chrome.clear_circuit_caches(w);
            self.context = context;
            self.navigation.reveal(self.model.read(cx));
            self.catalogue_drag = None;
            self.preview = None;
            self.inspector_scroll.set_offset(Default::default());
            self.edit = None;
            self.popup = None;
            self.zoom(
                if self.context.appearance_mode
                    || self.settings(cx).default_zoom == DefaultZoom::Fit
                {
                    Zoom::Fit
                } else {
                    Zoom::Reset
                },
                cx,
            );
            self.focus_canvas(w, cx)
        }
        if let Some(dialog) = requested {
            self.open_dialog(dialog, w, cx);
        }
        if !self.busy()
            && let Some((key, value, limit, multi)) = field
        {
            self.start_text(key, value, limit, multi, w, cx)
        }
        if let Some(name) = name {
            self.show_modal(Modal::Name(name), w, cx)
        }
        if let Some(error) = error {
            self.show_modal(Modal::Error(error), w, cx)
        }
        cx.notify()
    }
}
pub(crate) struct Ui<'a> {
    pub(crate) ws: &'a GpuiWorkspace,
    pub(crate) model: &'a CanvasModel,
    pub(crate) owner: WeakEntity<GpuiWorkspace>,
    pub(crate) skin: Skin,
    pub(crate) ids: Cell<usize>,
    pub(crate) control_scope: Cell<bool>,
    pub(crate) width: f32,
    pub(crate) height: f32,
    zoom: f32,
    viewport: Viewport,
    pub(crate) mac: bool,
}
#[derive(PartialEq, Clone, Copy)]
struct Rates {
    target: u32,
    actual: f64,
    fps: Option<f64>,
}
struct Chrome {
    owner: WeakEntity<GpuiWorkspace>,
    hovered: bool,
    content: fn(&Ui<'_>) -> Div,
}
impl Render for Chrome {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(owner) = self.owner.upgrade() else {
            return div().id("chrome");
        };
        let ui = Ui::new(owner.read(cx), self.owner.clone(), cx, w.viewport_size());
        i18n::with_language(ui.model.settings.language, || (self.content)(&ui))
            .id("chrome")
            .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
                view.hovered = *hovered;
                cx.notify();
            }))
    }
}
impl<'a> Ui<'a> {
    fn new(
        ws: &'a GpuiWorkspace,
        owner: WeakEntity<GpuiWorkspace>,
        cx: &'a App,
        size: gpui::Size<Pixels>,
    ) -> Self {
        let skin = Skin::new(&ws.model.read(cx).display_settings());
        let viewport = ws.viewport(cx);
        Self {
            ws,
            owner,
            model: ws.model.read(cx),
            skin,
            ids: Cell::new(0),
            control_scope: Cell::new(!ws.busy()),
            width: f32::from(size.width) / skin.scale,
            height: f32::from(size.height) / skin.scale,
            viewport,
            zoom: viewport.camera.zoom,
            mac: cx.platform_info().is_mac(),
        }
    }
    fn stable_chrome(&self) -> bool {
        let e = &self.model.editor;
        !(self.ws.busy()
            || self.ws.context.appearance_mode
            || self.ws.drag.is_some()
            || self.ws.edit.is_some()
            || self.ws.popup.is_some()
            || self.ws.catalogue_drag.is_some()
            || !e.session.selection.is_empty()
            || !e.simulation.view.issues.is_empty()
            || e.tool != Tool::Select
            || !e.simulation.view.clock_running()
            || e.simulation.view.pending > 0
            || e.simulation.view.plugin_error_count > 0)
    }
    fn shell(&self, w: &Window, cx: &App) -> Div {
        let s = self.skin;
        let art = self.ws.context.appearance_mode;
        let stable = self.stable_chrome();
        let v = &self.model.editor.simulation.view;
        let rates = stable.then_some(Rates {
            target: v.tick_hz,
            actual: v.actual_tick_hz,
            fps: v.frames_per_second,
        });
        let rates_changed = self.ws.last_rates.replace(rates) != rates;
        let header_height = s.px(s.m.menu + toolbar::height(s, self.width, art));
        let sidebar_width = s.px(self.sidebar_width());
        // Cached prepaint replays the previous tooltip requests. Bypass it
        // for the hovered region, keeping the same view ID and hover state.
        // Desktop rate samples redraw the host without notifying the model.
        let header = self.ws.header_view.clone();
        let header = if stable && !rates_changed && !header.read(cx).hovered {
            header.cached(
                gpui::StyleRefinement::default()
                    .w_full()
                    .h(header_height)
                    .flex_shrink_0(),
            )
        } else {
            header.into_element()
        };
        let sidebar = self.ws.sidebar_view.clone();
        let sidebar = if stable && !sidebar.read(cx).hovered {
            sidebar.cached(
                gpui::StyleRefinement::default()
                    .w(sidebar_width)
                    .h_full()
                    .flex_shrink_0(),
            )
        } else {
            sidebar.into_element()
        };
        let center = if art {
            self.ws.appearance.clone().into_any_element()
        } else {
            self.ws.circuit.clone().into_any_element()
        };
        let host = div().flex_1().min_w_0().h_full().child(center);
        let mut base = column()
            .size_full()
            .overflow_hidden()
            .bg(color(s.p.chrome))
            .text_color(color(s.p.ink))
            .text_size(s.px(13.))
            .line_height(s.px(18.))
            .child(header)
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(sidebar)
                    .child(self.split_pane(
                        true,
                        WorkspaceLayout {
                            sidebar_width: s.m.sidebar.project(
                                self.sidebar_width(),
                                Density::Comfortable.metrics().sidebar,
                            ),
                            ..self.ws.layout
                        },
                    ))
                    .child(host),
            );
        if let Some(ghost) = self.catalogue_ghost() {
            base = base.child(ghost);
        }
        self.control_scope.set(self.ws.modal.is_none());
        if let Some(panel) = self.panel() {
            base = base.child(panel)
        }
        if let Some(modal) = &self.ws.modal {
            self.control_scope.set(true);
            base = base.child(self.modal(modal))
        }
        if self.ws.loading {
            let recent = self.recent_items();
            let banner = row()
                .debug_selector(|| "loading-project".into())
                .gap(s.gap())
                .px(s.px(12.))
                .py(s.px(6.))
                .bg(color(s.p.surface))
                .border_1()
                .border_color(color(s.p.outline))
                .rounded(s.small())
                .shadow_md()
                .child(label(tr("Loading project…")))
                .child(self.button(
                    tr("Open…"),
                    Button::Ghost,
                    true,
                    Action::File(FileAction::Open),
                ))
                .when(!self.model.recent.is_empty(), |d| {
                    d.child(self.button(
                        tr("Recent Projects"),
                        Button::Ghost,
                        true,
                        Action::Popup(recent),
                    ))
                })
                .child(self.button(tr("Cancel"), Button::Secondary, true, Action::CancelLoad));
            base = base.child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .flex()
                    .justify_center()
                    .items_start()
                    .pt(s.px(s.m.menu + 48.))
                    .child(banner),
            );
        }
        if let Some(p) = &self.ws.popup {
            base = base.child(self.popup_menu(p, w))
        }
        if self.ws.host_blocked() {
            base = base.child(div().absolute().inset_0().occlude())
        }
        base
    }
}
impl Render for GpuiWorkspace {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.visible_draft.set(false);
        self.has_trigger.set(false);
        let settings = self.settings(cx);
        let blink = w.is_window_active()
            && self.focus.is_focused(w)
            && !settings.reduce_motion
            && !self.host_blocked()
            && self.popup.is_none();
        let ui = Ui::new(self, cx.weak_entity(), cx, w.viewport_size());
        let root = i18n::with_language(ui.model.settings.language, || ui.shell(w, cx));
        // Fit is computed by the child during layout, after the sidebar has
        // already read its zoom. Invalidate once if that read went stale.
        let displayed = ui.zoom;
        // Header and sidebar register fields and menu triggers during child
        // layout. Check visibility only once both have rendered.
        if self.edit.is_some() || self.popup.is_some() {
            cx.defer_in(w, move |v, w, cx| {
                if let Some((_, d)) = &mut v.edit {
                    d.blink(v.visible_draft.get() && blink, cx)
                }
                if !v.has_trigger.get() && v.popup.as_ref().is_some_and(Popup::anchored) {
                    v.dismiss_popup(w, cx)
                }
            });
        }
        let active_fit = if self.context.appearance_mode {
            self.appearance.read(cx).fit_pending()
        } else {
            self.circuit.read(cx).fit_pending()
        };
        if active_fit {
            cx.on_next_frame(w, move |v, _, cx| {
                if v.viewport(cx).camera.zoom != displayed {
                    cx.notify()
                }
            })
        }
        let owner = cx.weak_entity();
        // A release can land outside the hitbox, even outside the window.
        // Capture at window scope, just as the canvas does for routed wires.
        let capture = gpui::canvas(
            |_, _, _| (),
            move |_, _, w, _| {
                let moving = owner.clone();
                w.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                    if phase == gpui::DispatchPhase::Capture
                        && let Some(view) = moving.upgrade()
                        && view.read(cx).capturing()
                    {
                        view.update(cx, |v, cx| v.motion(e, w, cx));
                    }
                });
                w.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                    if phase == gpui::DispatchPhase::Capture
                        && let Some(view) = owner.upgrade()
                        && view.read(cx).capturing()
                    {
                        view.update(cx, |v, cx| {
                            if v.panels.pan.captured() {
                                v.release_preview_pan(e, cx);
                            } else if e.button == MouseButton::Left {
                                v.drop_catalogue(e.position, w, cx);
                                v.end_drag(cx)
                            }
                        });
                    }
                });
            },
        )
        .absolute()
        .size_full();
        root.id("workspace")
            .child(capture)
            .track_focus(&self.focus)
            .on_modifiers_changed(cx.listener(|v, e: &gpui::ModifiersChangedEvent, _, cx| {
                if v.panels.record_modifiers(e.modifiers) {
                    cx.notify()
                }
            }))
            .capture_key_down(cx.listener(Self::key))
    }
}
