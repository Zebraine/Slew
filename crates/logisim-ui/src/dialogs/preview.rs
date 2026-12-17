//! Framing is local to the dialog. Only Choose Path records a CPU scene.
use super::*;
use crate::{
    export,
    input::{self, logical},
};
use gpui::{CursorStyle, MouseButton, MouseMoveEvent, MouseUpEvent, canvas, px};
use logisim_editor::{
    Camera, RectF, Vec2F,
    drawing::Viewport,
    geometry::{MAX_ZOOM, MIN_ZOOM, ZoomEvent},
};
use std::cell::Cell;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Op {
    Out,
    In,
    Fit,
    Actual,
    Match,
    Grid,
    Scale(u8),
    ChoosePath,
}

/// The picker retains just these settings for Back, never the live canvas caches.
#[derive(Clone)]
pub struct ExportPreview {
    camera: Camera,
    rect: Cell<RectF>,
    grid: bool,
    zoom: String,
    scale: String,
}

fn decimal(text: &str) -> Option<f32> {
    let text = text.trim();
    if !text.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    text.parse().ok()
}

impl ExportPreview {
    pub fn viewport(&self) -> Viewport {
        Viewport {
            camera: self.camera,
            rect: self.rect.get(),
        }
    }

    fn update_zoom(&mut self) {
        self.zoom = format!("{:.2}", self.camera.zoom * 100.)
            .trim_end_matches('0')
            .trim_end_matches('.')
            .into();
    }

    fn zoom_factor(&self) -> Option<f32> {
        let text = self.zoom.trim();
        let factor = decimal(text.strip_suffix('%').unwrap_or(text))? / 100.;
        (MIN_ZOOM..=MAX_ZOOM).contains(&factor).then_some(factor)
    }

    fn factor(&self) -> Option<f32> {
        decimal(&self.scale).filter(|s| (0.25..=8.).contains(s))
    }

    pub(super) fn edit(&mut self, field: Input, text: &str) {
        if field == Input::ExportScale {
            self.scale = text.into();
        } else if text != self.zoom {
            self.zoom = text.into();
            if let Some(zoom) = self.zoom_factor() {
                self.camera.set_zoom(zoom, self.rect.get().size());
            }
        }
    }

    fn validate(&self) -> Result<f32, &'static str> {
        if self.zoom_factor().is_none() {
            return Err("Enter a view zoom from 20% to 400%.");
        }
        let scale = self
            .factor()
            .ok_or("Enter an export scale from 0.25 to 8.")?;
        let (w, h) = export::dimensions(self.rect.get(), scale);
        if !export::supported(w, h) {
            return Err(
                "Reduce the scale. Limit of 32,768 px per side and 33,554,432 pixels total.",
            );
        }
        Ok(scale)
    }
}

impl GpuiWorkspace {
    pub fn export_preview(&self, cx: &App) -> ExportPreview {
        let mut preview = ExportPreview {
            camera: self.viewport(cx).camera,
            rect: Cell::default(),
            grid: self.settings(cx).show_grid,
            zoom: String::new(),
            scale: "1".into(),
        };
        preview.update_zoom();
        preview
    }

    pub(super) fn preview_action(&mut self, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        let main_camera = self.viewport(cx).camera;
        let Some(HostDialog::ExportPreview(p)) = &mut self.panels.host else {
            return;
        };
        let size = p.rect.get().size();
        match op {
            Op::ChoosePath => {
                let Ok(scale) = p.validate() else { return };
                let (viewport, grid) = (p.viewport(), p.grid);
                let png = self
                    .render_frame(viewport, grid, scale, cx)
                    .and_then(|map| map.encode_png().map_err(|e| e.to_string()));
                self.respond(Response::Captured(png), w, cx);
                return;
            }
            Op::Scale(scale) => {
                p.scale = scale.to_string();
                return;
            }
            Op::Grid => {
                p.grid = !p.grid;
                return;
            }
            Op::Match => p.camera = main_camera,
            Op::Out => p.camera.set_zoom(p.camera.zoom / 1.1, size),
            Op::In => p.camera.set_zoom(p.camera.zoom * 1.1, size),
            Op::Actual => p.camera.set_zoom(1., size),
            Op::Fit => self.model.read(cx).editor.fit(&mut p.camera, size),
        }
        p.update_zoom();
    }

    fn preview_motion(&mut self, cx: &mut Context<Self>) {
        if let Some(canvas) = &mut self.panels.preview {
            canvas.motion(&self.model, cx, |v| v.panels.preview.as_deref_mut());
        }
    }

    fn preview_zoom(
        &mut self,
        position: gpui::Point<gpui::Pixels>,
        event: ZoomEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_text(Edit::Commit, w, cx);
        if let Some(HostDialog::ExportPreview(p)) = &mut self.panels.host {
            let at = logical(position);
            self.panels.pan.at = Some(at);
            p.camera.scroll(
                event,
                at - p.rect.get().min,
                self.model.read(cx).settings.invert_wheel_zoom,
            );
            p.update_zoom();
            self.preview_motion(cx);
            cx.stop_propagation();
        }
    }

    pub(crate) fn move_preview_pan(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if let Some(HostDialog::ExportPreview(p)) = &mut self.panels.host {
            self.panels
                .pan
                .motion(logical(e.position), &mut p.camera, p.rect.get());
            self.preview_motion(cx);
        }
    }

    pub(crate) fn release_preview_pan(&mut self, e: &MouseUpEvent, cx: &mut Context<Self>) {
        if let Some(HostDialog::ExportPreview(p)) = &mut self.panels.host
            && self
                .panels
                .pan
                .release(
                    e.button,
                    e.click_count,
                    logical(e.position),
                    &mut p.camera,
                    p.rect.get(),
                )
                .is_some()
        {
            cx.notify();
        }
    }
}

impl Ui<'_> {
    fn preview_canvas(&self, size: Vec2F) -> Div {
        let down = self.owner.clone();
        let scroll = down.clone();
        let pinch = down.clone();
        let prepare = down.clone();
        let paint = down.clone();
        div()
            .debug_selector(|| "export-frame".into())
            .flex_shrink_0()
            .w(px(size.x))
            .h(px(size.y))
            .overflow_hidden()
            .shadow(vec![
                gpui::BoxShadow::new(px(0.), px(0.), color(self.skin.p.outline).into())
                    .spread_radius(px(1.)),
            ])
            .cursor(if self.ws.panels.pan.captured() {
                CursorStyle::ClosedHand
            } else {
                CursorStyle::OpenHand
            })
            .on_any_mouse_down(move |e, w, cx| {
                if !matches!(e.button, MouseButton::Left | MouseButton::Middle) {
                    return;
                }
                let _ = down.update(cx, |v, cx| {
                    v.finish_text(Edit::Commit, w, cx);
                    if let Some(HostDialog::ExportPreview(p)) = &v.panels.host
                        && !v.panels.pan.captured()
                    {
                        // Use the workbench's pan gesture for either button.
                        v.panels.pan.space = true;
                        v.panels
                            .pan
                            .press(e.button, logical(e.position), p.camera, p.rect.get());
                        cx.notify();
                    }
                });
                cx.stop_propagation();
            })
            .on_scroll(move |e, w, cx| {
                let _ = scroll.update(cx, |v, cx| {
                    v.preview_zoom(e.position, input::scroll(e.delta), w, cx)
                });
            })
            .on_pinch(move |e, w, cx| {
                let _ = pinch.update(cx, |v, cx| {
                    v.preview_zoom(e.position, ZoomEvent::Pinch(1. + e.delta), w, cx)
                });
            })
            .child(
                canvas(
                    move |bounds, w, cx| {
                        let owner = prepare.upgrade()?;
                        let v = owner.read(cx);
                        let HostDialog::ExportPreview(p) = v.host_dialog()? else {
                            return None;
                        };
                        let live = v.panels.preview.as_ref()?;
                        p.rect
                            .set(RectF::from_min_size(logical(bounds.origin), size));
                        live.begin(w, !v.model.read(cx).editor.session.context.appearance_mode);
                        v.draw_frame(&live.sink, p.viewport(), p.grid, cx);
                        Some((p.rect.get(), live.sink.take()))
                    },
                    move |_, scene, w, cx| {
                        if let Some((rect, ops)) = scene
                            && let Some(owner) = paint.upgrade()
                            && let Some(live) = owner.read(cx).panels.preview.as_ref()
                        {
                            if let Err(e) = live.sink.paint(w, rect, &ops) {
                                eprintln!("Export preview paint failed: {e}");
                            }
                            live.sink.recycle(ops);
                        }
                    },
                )
                .size_full(),
            )
    }

    pub(super) fn preview_view(&self, p: &ExportPreview) -> Div {
        let s = self.skin;
        // Integral logical frame size keeps the displayed dimensions independent
        // of the device pixel ratio. Prepaint supplies the actual window origin.
        let size = Vec2F::new(
            f32::from(s.px((self.panel_width() - 40.).max(1.))).floor(),
            f32::from(s.px((self.panel_height() - 210.).max(64.))).floor(),
        );
        p.rect.set(RectF::from_min_size(p.rect.get().min, size));
        let number = |field, value: &str, id: &'static str| {
            row()
                .w(s.px(72.))
                .flex_shrink_0()
                .debug_selector(|| id.into())
                .child(self.field(field, value, 12))
        };
        let tools = self
            .line()
            .child(label(tr("View zoom")))
            .child(self.btn("−", p.camera.zoom > MIN_ZOOM, Event::Preview(Op::Out)))
            .child(number(Input::ViewZoom, &p.zoom, "export-zoom"))
            .child("%")
            .child(self.btn("+", p.camera.zoom < MAX_ZOOM, Event::Preview(Op::In)))
            .child(self.btn("Fit", true, Event::Preview(Op::Fit)))
            .child(self.btn("100%", true, Event::Preview(Op::Actual)))
            .child(self.btn("Match view", true, Event::Preview(Op::Match)))
            .child(div().flex_1())
            .child(self.toggle(
                tr("Show grid"),
                p.grid,
                Action::Panel(Event::Preview(Op::Grid)),
            ));
        let mut scale = self
            .line()
            .child(label(tr("Export scale")))
            .children([1, 2, 3, 4].map(|n| {
                self.button(
                    format!("{n}×"),
                    if p.factor() == Some(f32::from(n)) {
                        Button::Selected
                    } else {
                        Button::Secondary
                    },
                    true,
                    Action::Panel(Event::Preview(Op::Scale(n))),
                )
            }))
            .child(number(Input::ExportScale, &p.scale, "export-scale"))
            .child("×")
            .child(div().flex_1());
        if let Some(k) = p.factor() {
            let (width, height) = export::dimensions(p.rect.get(), k);
            scale = scale.child(label(format!("{width} × {height} px")).font_family(mono()));
        }
        let body = column()
            .gap(s.gap())
            .child(tools)
            .child(self.preview_canvas(size))
            .child(scale);
        let valid = p.validate();
        let footer = self
            .line()
            .when_some(valid.err(), |r, reason| r.child(self.warning(tr(reason))))
            .child(div().flex_1())
            .child(self.btn("Cancel", true, Event::Respond(Response::Cancel)))
            .child(self.primary(
                "Choose Path…",
                valid.is_ok(),
                Event::Preview(Op::ChoosePath),
            ));
        self.frame(tr("Export Image"), body, footer)
    }
}
