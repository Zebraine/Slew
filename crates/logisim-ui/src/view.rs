//! Mount the view for the active editor mode. The two surfaces share the
//! model, actions and undo history, but retain separate cameras and caches.
use crate::{
    CanvasModel, GpuiCanvasSink,
    input::{self, Pointer, logical},
};
use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, DispatchPhase, ElementInputHandler, Entity,
    FocusHandle, Focusable, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Window, canvas, div, prelude::*,
};
use logisim_editor::{
    Camera, DefaultZoom, PointF, RectF, Vec2F,
    drawing::{CanvasCursor, Viewport},
    geometry::ZoomEvent,
    input::CanvasInput,
};
use std::cell::Cell;

mod hover;
mod ime;
use hover::Hover;
use ime::Composition;

pub(crate) struct SecondaryClick(pub gpui::Point<Pixels>);
impl<const ART: bool> gpui::EventEmitter<SecondaryClick> for CanvasView<ART> {}
pub type CircuitCanvasView = CanvasView<false>;
pub type AppearanceCanvasView = CanvasView<true>;

pub struct CanvasView<const ART: bool> {
    pub model: Entity<CanvasModel>,
    focus: FocusHandle,
    live: LiveCanvas,
    pointer: Pointer,
    hover: Hover,
    viewport: Cell<Viewport>,
    fit: Cell<bool>,
    ime: Composition,
    paints: Cell<u64>,
}

/// Camera pacing and cache refinement shared by the workbench and export frame.
pub(crate) struct LiveCanvas {
    pub sink: GpuiCanvasSink,
    // Only grid, circle and wire coverage depends on motion.
    settle_coverage: Option<gpui::Task<()>>,
    motion_frame: Option<gpui::Task<()>>,
    motion_pending: Cell<bool>,
    motion_deadline: Option<std::time::Instant>,
}

impl LiveCanvas {
    pub fn new(sink: GpuiCanvasSink) -> Self {
        Self {
            sink,
            settle_coverage: None,
            motion_frame: None,
            motion_pending: Cell::new(false),
            motion_deadline: None,
        }
    }

    pub fn begin(&self, w: &Window, retain: bool) {
        self.motion_pending.set(false);
        self.sink.set_scale(w.scale_factor());
        self.sink.enable_retention(retain);
    }

    pub fn motion<T: 'static>(
        &mut self,
        model: &Entity<CanvasModel>,
        cx: &mut Context<T>,
        canvas: fn(&mut T) -> Option<&mut Self>,
    ) {
        use std::time::{Duration, Instant};
        self.sink.moving(true);
        self.settle_coverage = Some(cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(95))
                .await;
            let _ = weak.update(cx, |v, cx| {
                let Some(v) = canvas(v) else { return };
                v.sink.moving(false);
                v.motion_frame = None;
                v.motion_pending.set(false);
                v.motion_deadline = None;
                cx.notify()
            });
        }));
        let m = model.read(cx);
        // With no reported period GPUI coalesces input invalidations until
        // its next native frame opportunity (e.g. the X11 platform timer).
        if m.settings.max_frame_rate == logisim_editor::MaxFrameRate::Vsync
            && m.display_interval.is_none()
        {
            self.motion_frame = None;
            self.motion_deadline = None;
            cx.notify();
            return;
        }
        let cadence =
            logisim_editor::pacing::Cadence::new(m.settings.max_frame_rate, m.display_interval);
        let now = Instant::now();
        let origin = m.presentation_origin.unwrap_or(now);
        self.motion_pending.set(true);
        let due = self.motion_deadline.unwrap_or(now);
        if now + Duration::from_micros(350) >= due {
            self.motion_frame = None;
            self.motion_deadline = Some(cadence.next(origin, now.max(due)));
            cx.notify();
        } else if self.motion_frame.is_none() {
            self.motion_frame = Some(cx.spawn(async move |weak, cx| {
                cx.background_executor()
                    .timer(due.saturating_duration_since(Instant::now()))
                    .await;
                let _ = weak.update(cx, |v, cx| {
                    let Some(v) = canvas(v) else { return };
                    v.motion_frame = None;
                    v.motion_deadline = Some(cadence.next(origin, Instant::now().max(due)));
                    // A live snapshot may have already painted this exact camera.
                    if v.motion_pending.get() {
                        cx.notify()
                    }
                });
            }));
        }
    }
}
impl<const ART: bool> Focusable for CanvasView<ART> {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl<const ART: bool> CanvasView<ART> {
    #[cfg(test)]
    pub(crate) fn sink(&self) -> &GpuiCanvasSink {
        &self.live.sink
    }

    pub(crate) fn clear_circuit_caches(&mut self, w: &mut Window) {
        self.hover = Hover::default();
        self.live.sink.clear_circuit_caches(w);
    }

    pub(crate) fn clear_project_caches(&mut self, w: &mut Window) {
        self.hover = Hover::default();
        self.pointer = Pointer::default();
        self.ime = Composition::default();
        self.live.sink.clear_project_caches(w);
    }

    pub fn new(model: Entity<CanvasModel>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_fonts(model, window, cx, Default::default())
    }
    pub(crate) fn with_fonts(
        model: Entity<CanvasModel>,
        window: &mut Window,
        cx: &mut Context<Self>,
        fonts: crate::text::Fonts,
    ) -> Self {
        let focus = cx.focus_handle();
        cx.on_blur(&focus, window, |v, _, cx| v.blur(cx)).detach();
        cx.observe_window_activation(window, |v, w, cx| {
            if !w.is_window_active() && v.focus.is_focused(w) {
                v.blur(cx)
            }
        })
        .detach();
        cx.observe(&model, |v, model, cx| {
            v.live.sink.hover.borrow_mut().invalidate();
            let m = model.read(cx);
            if m.disabled() || m.editor.session.context.appearance_mode != ART {
                v.pointer = Pointer::default();
            }
            if m.editor.simulation.text_target().is_none() {
                v.ime = Composition::default()
            }
            if ART && m.appearance.fit_requested {
                v.fit.set(true);
                model.update(cx, |m, _| m.appearance.fit_requested = false);
            }
            cx.notify();
        })
        .detach();
        let fit = ART || model.read(cx).settings.default_zoom == DefaultZoom::Fit;
        Self {
            model,
            focus,
            live: LiveCanvas::new(GpuiCanvasSink::with_fonts(window.scale_factor(), fonts)),
            pointer: Pointer::default(),
            hover: Hover::default(),
            viewport: Cell::default(),
            fit: Cell::new(fit),
            ime: Composition::default(),
            paints: Cell::new(0),
        }
    }

    pub fn viewport(&self) -> Viewport {
        self.viewport.get()
    }
    pub fn painted_frames(&self) -> u64 {
        self.paints.get()
    }

    pub fn set_camera(&self, camera: Camera, cx: &mut Context<Self>) {
        self.fit.set(false);
        self.viewport.set(Viewport {
            camera,
            ..self.viewport()
        });
        cx.notify();
    }

    pub fn fit(&self, cx: &mut Context<Self>) {
        self.fit.set(true);
        cx.notify()
    }

    pub(crate) fn fit_pending(&self) -> bool {
        self.fit.get()
    }

    fn blur(&mut self, cx: &mut Context<Self>) {
        self.pointer = Pointer::default();
        self.ime = Composition::default();
        self.model.update(cx, |m, cx| {
            m.blur();
            cx.notify()
        });
    }

    fn send(&self, sample: CanvasInput, cx: &mut Context<Self>) {
        self.model.update(cx, |m, cx| {
            if m.editor.session.context.appearance_mode == ART {
                m.interact(&sample);
                cx.notify();
            }
        });
    }

    fn press(&mut self, e: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.pointer.captured()
            || self.model.read(cx).disabled()
            || matches!(e.button, MouseButton::Navigate(_))
        {
            return;
        }
        w.focus(&self.focus, cx);
        self.ime = Composition::default();
        self.pointer.mods = input::modifiers(e.modifiers, cx.platform_info().is_mac());
        let v = self.viewport();
        let sample = self
            .pointer
            .press(e.button, logical(e.position), v.camera, v.rect);
        self.send(sample, cx);
        cx.stop_propagation();
    }

    fn motion(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let mut v = self.viewport();
        self.pointer.mods = input::modifiers(e.modifiers, cx.platform_info().is_mac());
        let sample = self
            .pointer
            .motion(logical(e.position), &mut v.camera, v.rect);
        self.viewport.set(v);
        if self.pointer.captured() && sample.panning {
            self.live.motion(&self.model, cx, |v| Some(&mut v.live))
        } else if self.pointer.captured() {
            self.send(sample, cx)
        } else {
            self.update_hover(cx)
        }
    }

    fn update_hover(&mut self, cx: &mut Context<Self>) {
        let next = self.hover_state(cx);
        if self.hover != next {
            self.hover = next;
            cx.notify()
        }
    }

    fn release(&mut self, e: &MouseUpEvent, cx: &mut Context<Self>) {
        self.pointer.mods = input::modifiers(e.modifiers, cx.platform_info().is_mac());
        let mut v = self.viewport();
        if let Some(sample) = self.pointer.release(
            e.button,
            e.click_count,
            logical(e.position),
            &mut v.camera,
            v.rect,
        ) {
            self.viewport.set(v);
            let secondary = sample.secondary_clicked;
            self.send(sample, cx);
            if secondary {
                cx.emit(SecondaryClick(e.position))
            }
        }
    }

    fn zoom(&mut self, at: PointF, event: ZoomEvent, cx: &mut Context<Self>) {
        let m = self.model.read(cx);
        if m.disabled() {
            return;
        }
        let mut v = self.viewport();
        self.pointer.at = Some(at);
        v.camera
            .scroll(event, at - v.rect.min, m.settings.invert_wheel_zoom);
        self.fit.set(false);
        self.viewport.set(v);
        self.live.motion(&self.model, cx, |v| Some(&mut v.live));
        cx.stop_propagation();
    }

    fn captures_plugin_text(&self, cx: &App) -> bool {
        self.model
            .read(cx)
            .editor
            .simulation
            .plugin_keyboard
            .as_ref()
            .is_some_and(|f| f.target.binding.text)
    }

    fn key(
        &mut self,
        k: &gpui::Keystroke,
        down: bool,
        repeat: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mac = cx.platform_info().is_mac();
        let Some(event) = input::key_event(k, mac, down, repeat) else {
            return;
        };
        let m = self.model.read(cx);
        if m.disabled()
            || !self.focus.is_focused(w)
            || m.editor.session.context.appearance_mode != ART
        {
            return;
        }
        let typing = m.editor.simulation.typing();
        let plugin_text = self.captures_plugin_text(cx);
        self.pointer.mods = event.modifiers;
        if !typing
            && event.key.name() == "Space"
            && (!down || event.modifiers == Default::default())
        {
            self.pointer.space = down;
            let v = self.viewport();
            self.send(self.pointer.sample(v.camera, v.rect), cx);
            cx.stop_propagation();
            return;
        }
        if !typing
            && down
            && event.modifiers.command
            && !event.modifiers.shift
            && !event.modifiers.alt
            && event.key.name() == "0"
        {
            self.set_camera(Camera::default(), cx);
            cx.stop_propagation();
            return;
        }
        if m.editor.simulation.keyboard_focus.is_some()
            && down
            && event.modifiers.command
            && !event.modifiers.alt
            && !event.modifiers.shift
            && event.key.name() == "V"
            && let Some(text) = cx.read_from_clipboard().and_then(|item| item.text())
        {
            self.model.update(cx, |m, cx| {
                m.text(&text);
                cx.notify();
            });
            cx.stop_propagation();
            return;
        }
        let consumed = self.model.update(cx, |m, cx| {
            let used = m.key(event, mac);
            if let Some(marker) = m
                .editor
                .take_clipboard()
                .or_else(|| m.appearance.take_clipboard())
            {
                cx.write_to_clipboard(ClipboardItem::new_string(marker.into()));
            }
            cx.notify();
            used
        });
        if consumed {
            if plugin_text {
                w.prevent_default();
            }
            cx.stop_propagation()
        }
    }

    fn hover_state(&self, cx: &App) -> Hover {
        let m = self.model.read(cx);
        if self.pointer.captured() || m.disabled() {
            return Hover::default();
        }
        let v = self.viewport();
        let sample = self.pointer.sample(v.camera, v.rect);
        logisim_editor::i18n::with_language(m.settings.language, || {
            Hover::at::<ART>(m, &mut self.live.sink.hover.borrow_mut(), &sample)
        })
    }

    fn scene(
        &self,
        bounds: Bounds<Pixels>,
        w: &Window,
        cx: &App,
    ) -> (Vec<logisim_editor::scene::DrawOp>, Option<CursorStyle>) {
        let m = self.model.read(cx);
        let mut v = self.viewport();
        v.rect = RectF::from_min_size(
            logical(bounds.origin),
            Vec2F::new(bounds.size.width.into(), bounds.size.height.into()),
        );
        if v.rect.width() > 0. && v.rect.height() > 0. && self.fit.replace(false) {
            m.editor.fit(&mut v.camera, v.rect.size());
        }
        self.viewport.set(v);
        let mut sample = self.pointer.sample(v.camera, v.rect);
        sample.blocked = m.disabled();
        self.live.begin(w, !ART);
        let cursor = logisim_editor::i18n::with_language(m.settings.language, || {
            if ART {
                self.live
                    .sink
                    .appearance(&m.editor, &m.appearance, &m.display_settings(), &sample);
                None
            } else {
                self.live
                    .sink
                    .circuit(&m.editor, &m.display_settings(), v, Some(&sample))
            }
        });
        let style = if sample.panning && self.pointer.captured() {
            Some(CursorStyle::ClosedHand)
        } else if sample.panning && sample.hovered {
            Some(CursorStyle::OpenHand)
        } else {
            self.hover.cursor.or_else(|| {
                cursor.map(|c| match c {
                    CanvasCursor::Crosshair => CursorStyle::Crosshair,
                    CanvasCursor::PointingHand => CursorStyle::PointingHand,
                    CanvasCursor::Grab => CursorStyle::OpenHand,
                })
            })
        };
        (self.live.sink.take(), style)
    }
}

impl<const ART: bool> Render for CanvasView<ART> {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.hover = self.hover_state(cx);
        let prepare = cx.entity();
        let entity = cx.entity();
        let skin = crate::widgets::Skin::new(&self.model.read(cx).display_settings());
        div()
            .id(if ART {
                "appearance-canvas"
            } else {
                "circuit-canvas"
            })
            .size_full()
            .overflow_hidden()
            .track_focus(&self.focus)
            .when_some(self.hover.tooltip.clone(), |d, h| {
                crate::widgets::value_hint(d, skin, h)
            })
            .on_any_mouse_down(cx.listener(Self::press))
            .on_mouse_down_out(cx.listener(|v, _, _, cx| {
                // The sidebar and toolbar can handle a click without taking focus.
                if v.captures_plugin_text(cx) {
                    v.blur(cx);
                }
            }))
            .on_mouse_move(cx.listener(|v, e, _, cx| {
                if !v.pointer.captured() {
                    v.motion(e, cx)
                }
            }))
            .on_hover(cx.listener(|v, hover: &bool, _, cx| {
                if !*hover && !v.pointer.captured() {
                    v.pointer.at = None;
                    v.update_hover(cx)
                }
            }))
            .on_scroll(cx.listener(|v, e: &gpui::ScrollEvent, _, cx| {
                v.zoom(logical(e.position), input::scroll(e.delta), cx)
            }))
            .on_pinch(cx.listener(|v, e: &gpui::PinchEvent, _, cx| {
                v.zoom(logical(e.position), ZoomEvent::Pinch(1. + e.delta), cx)
            }))
            .on_modifiers_changed(cx.listener(|v, e: &gpui::ModifiersChangedEvent, _, cx| {
                v.pointer.mods = input::modifiers(e.modifiers, cx.platform_info().is_mac());
                if v.pointer.captured() {
                    cx.notify();
                } else {
                    v.update_hover(cx);
                }
            }))
            .on_key_down(cx.listener(|v, e: &KeyDownEvent, w, cx| {
                let plugin_text = v.captures_plugin_text(cx);
                let release = plugin_text
                    && e.keystroke.modifiers.shift
                    && input::control_key(&e.keystroke.key) == "escape";
                if release || ((!e.prefer_character_input || plugin_text) && v.ime.text.is_empty())
                {
                    v.key(&e.keystroke, true, e.is_held, w, cx)
                }
            }))
            .on_key_up(
                cx.listener(|v, e: &KeyUpEvent, w, cx| v.key(&e.keystroke, false, false, w, cx)),
            )
            .child(
                canvas(
                    move |bounds, w, cx| prepare.read(cx).scene(bounds, w, cx),
                    move |bounds, (ops, cursor), w, cx| {
                        let v = entity.read(cx);
                        if let Err(e) = v.live.sink.paint(w, v.viewport().rect, &ops) {
                            eprintln!("Canvas paint failed: {e}")
                        } else {
                            v.paints.set(v.paints.get() + 1)
                        }
                        v.live.sink.recycle(ops);
                        if let Some(style) = cursor {
                            w.set_window_cursor_style(style)
                        }
                        // Capture an active drag and its release outside the hitbox too.
                        let moving = entity.downgrade();
                        w.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture
                                && let Some(view) = moving.upgrade()
                                && view.read(cx).pointer.captured()
                            {
                                view.update(cx, |v, cx| v.motion(e, cx));
                            }
                        });
                        let up = entity.downgrade();
                        w.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture
                                && let Some(view) = up.upgrade()
                                && view.read(cx).pointer.captured()
                            {
                                view.update(cx, |v, cx| v.release(e, cx));
                            }
                        });
                        if !ART && v.model.read(cx).editor.simulation.text_target().is_some() {
                            let handle = v.focus.clone();
                            w.handle_input(&handle, ElementInputHandler::new(bounds, entity), cx);
                        }
                    },
                )
                .size_full(),
            )
    }
}
